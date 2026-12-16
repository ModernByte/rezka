//! Фоновый загрузчик демона: планировщик, исполнитель задач и прогресс.
//!
//! Планировщик подхватывает задачи в статусах [`JobStatus::Pending`] и
//! [`JobStatus::Ready`], запускает их с учётом `max_concurrent_downloads` и
//! аккуратно останавливается по shutdown. Исполнитель разрешает ссылки,
//! создаёт артефакты и качает файлы через [`Downloader`].
//!
//! См. ADR-0015, SPEC 005 и SPEC 006.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use rezka_core::{
    ArtifactId, ArtifactKind, ArtifactStatus, Config, DomainEvent, DownloadJob, DownloadOrder,
    EpisodeFailAction, EpisodeRange, EpisodeRef, ErrorCategory, FailurePolicy, FileArtifact,
    JobError, JobId, JobStatus, MissingQualityAction, MissingSubsAction, NamingConfig, NamingError,
    Quality, RangeEnd, Store, StoreError, StreamProtocol, SubFailAction, TitleKind, download_root,
    plan_path, plan_subtitle_path,
};
use rezka_downloader::{DownloadOutcome, DownloadRequest, Downloader, ProgressSink};
use rezka_resolver::{
    ResolveError, ResolveOpts, ResolvedFile, ResolvedTitle, Resolver, Selection, SubtitleSelection,
};
use tokio::sync::{Notify, watch};
use tokio::task::JoinSet;

use crate::events::EventBus;

/// Настройки фонового загрузчика.
#[derive(Debug, Clone)]
pub struct RunnerConfig {
    /// Именование и корень загрузок.
    pub naming: NamingConfig,
    /// Максимум одновременно обрабатываемых задач (тайтлов).
    ///
    /// Это отдельный лимит от [`Self::max_concurrent_artifacts`]: глобальное
    /// число файлов ограничивает `download.max_concurrent_downloads`.
    pub max_concurrent_jobs: usize,
    /// Максимум одновременных файлов одной задачи (серий).
    pub max_concurrent_artifacts: usize,
    /// Как часто сохранять промежуточный прогресс.
    pub progress_interval: Duration,
    /// Как часто проверять очередь без уведомления.
    pub poll_interval: Duration,
    /// Какой протокол потока предпочитать (ADR-0022).
    pub protocol: StreamProtocol,
    /// Что качать первым внутри задачи: видео или субтитры (FR-021).
    pub download_order: DownloadOrder,
}

impl RunnerConfig {
    /// Собирает настройки из конфига и проверяет корень загрузок.
    pub fn from_config(config: &Config) -> Result<Self, NamingError> {
        download_root(&config.naming)?;
        Ok(Self {
            naming: config.naming.clone(),
            max_concurrent_jobs: config.download.max_concurrent_titles.max(1) as usize,
            max_concurrent_artifacts: config.download.max_concurrent_episodes_per_series.max(1)
                as usize,
            progress_interval: Duration::from_secs(1),
            poll_interval: Duration::from_secs(1),
            protocol: config.download.protocol,
            download_order: config.download.priority,
        })
    }
}

/// Решение по одной серии при resolve.
enum EpisodePlan {
    /// Файлы серии готовы к скачиванию (видео + субтитры).
    File {
        video: Box<ResolvedFile>,
        subtitles: Vec<ResolvedFile>,
        downgraded: Option<(Quality, Quality)>,
    },
    /// Серия пропущена по политике сбоев.
    Skipped { reason: String },
}

/// Разделяет результат resolve на видео и дорожки субтитров.
fn split_files(files: Vec<ResolvedFile>) -> (Option<ResolvedFile>, Vec<ResolvedFile>) {
    let mut video = None;
    let mut subtitles = Vec::new();
    for file in files {
        match file.kind {
            ArtifactKind::Video => {
                if video.is_none() {
                    video = Some(file);
                }
            }
            ArtifactKind::Subtitle => subtitles.push(file),
        }
    }
    (video, subtitles)
}

/// Канал управления активными задачами.
///
/// Демон держит один экземпляр и передаёт его и планировщику, и IPC-обработчику.
/// `pause`/`cancel` шлют сигнал в текущую задачу, чтобы она остановилась, не
/// дожидаясь конца файла; сам статус задачи уже сохранён обработчиком.
#[derive(Clone, Default)]
pub struct JobControl {
    senders: Arc<Mutex<HashMap<JobId, watch::Sender<bool>>>>,
}

impl JobControl {
    /// Создаёт пустой реестр активных задач.
    pub fn new() -> Self {
        Self::default()
    }

    fn register(&self, id: &JobId) -> watch::Receiver<bool> {
        let (tx, rx) = watch::channel(false);
        match self.senders.lock() {
            Ok(mut senders) => {
                senders.insert(id.clone(), tx);
            }
            Err(_) => tracing::warn!(job = %id, "реестр управления отравлен"),
        }
        rx
    }

    fn release(&self, id: &JobId) {
        if let Ok(mut senders) = self.senders.lock() {
            senders.remove(id);
        }
    }

    /// Просит активную задачу остановиться.
    ///
    /// Возвращает `true`, если задача сейчас выполняется.
    pub fn signal(&self, id: &JobId) -> bool {
        match self.senders.lock() {
            Ok(senders) => match senders.get(id) {
                Some(sender) => {
                    sender.send_replace(true);
                    true
                }
                None => false,
            },
            Err(_) => false,
        }
    }

    /// Выполняется ли задача прямо сейчас.
    pub fn is_active(&self, id: &JobId) -> bool {
        match self.senders.lock() {
            Ok(senders) => senders.contains_key(id),
            Err(_) => false,
        }
    }
}

/// Исполняет одну задачу: resolve → артефакты → скачивание.
pub struct JobExecutor {
    store: Arc<Mutex<Store>>,
    resolver: Arc<dyn Resolver>,
    downloader: Arc<dyn Downloader>,
    config: RunnerConfig,
    events: EventBus,
    /// Общий на задачу троттл записи прогресса: не больше одной записи в
    /// `progress_interval`, даже если файлов несколько (FR-215, P2-3).
    progress_throttles: Mutex<HashMap<JobId, Arc<Mutex<Instant>>>>,
}

impl JobExecutor {
    /// Создаёт исполнителя.
    pub fn new(
        store: Arc<Mutex<Store>>,
        resolver: Arc<dyn Resolver>,
        downloader: Arc<dyn Downloader>,
        config: RunnerConfig,
        events: EventBus,
    ) -> Self {
        Self {
            store,
            resolver,
            downloader,
            config,
            events,
            progress_throttles: Mutex::new(HashMap::new()),
        }
    }

    /// Выполняет задачу до терминального статуса.
    ///
    /// При ошибке задача переводится в [`JobStatus::Failed`], а ошибка
    /// возвращается для лога планировщика.
    pub async fn execute(&self, job: DownloadJob) -> Result<(), JobError> {
        self.execute_inner(job, None).await
    }

    /// Выполняет задачу с возможностью остановки по сигналу `pause`/`cancel`.
    pub async fn execute_controlled(
        &self,
        job: DownloadJob,
        cancel: watch::Receiver<bool>,
    ) -> Result<(), JobError> {
        self.execute_inner(job, Some(cancel)).await
    }

    async fn execute_inner(
        &self,
        job: DownloadJob,
        cancel: Option<watch::Receiver<bool>>,
    ) -> Result<(), JobError> {
        let id = job.id.clone();
        let job = Arc::new(Mutex::new(job));
        let result = match cancel {
            Some(mut cancel) => {
                tokio::select! {
                    biased;
                    _ = wait_cancel(&mut cancel) => None,
                    result = self.run(&job) => Some(result),
                }
            }
            None => Some(self.run(&job).await),
        };
        let Some(result) = result else {
            self.after_control(&job);
            return Ok(());
        };
        if self.controlled(&job)? {
            if let Err(error) = &result {
                tracing::info!(job = %id, code = %error.code, "задача остановлена извне");
            }
            self.after_control(&job);
            return Ok(());
        }
        match result {
            Ok(()) => self.transition(&job, JobStatus::Completed),
            Err(error) => {
                tracing::warn!(job = %id, code = %error.code, "загрузка не удалась");
                self.fail(&job, error.clone());
                Err(error)
            }
        }
    }

    async fn run(&self, job: &Arc<Mutex<DownloadJob>>) -> Result<(), JobError> {
        if self.controlled(job)? {
            return Ok(());
        }
        if lock_job(job)?.status == JobStatus::Pending {
            self.transition(job, JobStatus::Resolving)?;
        }
        let needs_resolve = {
            let job = lock_job(job)?;
            !job.resolved && job.artifacts.is_empty()
        };
        if needs_resolve {
            self.resolve_into(job).await?;
        }
        if lock_job(job)?.status == JobStatus::Resolving {
            self.transition(job, JobStatus::Ready)?;
        }
        if self.controlled(job)? || lock_job(job)?.artifacts.is_empty() {
            return Ok(());
        }
        self.transition(job, JobStatus::Downloading)?;
        self.download_all(job).await?;
        self.ensure_episodes_downloaded(job)
    }

    /// Проверяет, что все **видео**-артефакты скачаны.
    ///
    /// Иначе задача не имеет права называться `completed`: именно так
    /// «Большая медведица» получила «Завершено», не скачав ни одной серии —
    /// четыре `episode_skipped` и статус `completed`. Пропущенные субтитры
    /// (`on_subtitle_fail = skip_subs`) завершение не блокируют.
    fn ensure_episodes_downloaded(&self, job: &Arc<Mutex<DownloadJob>>) -> Result<(), JobError> {
        let job = lock_job(job)?;
        let missing: Vec<String> = job
            .artifacts
            .iter()
            .filter(|artifact| {
                artifact.kind == ArtifactKind::Video && artifact.status != ArtifactStatus::Completed
            })
            .map(|artifact| match (artifact.season, artifact.episode) {
                (Some(season), Some(episode)) => format!("S{season:02}E{episode:02}"),
                _ => artifact.filename.clone(),
            })
            .collect();
        if missing.is_empty() {
            return Ok(());
        }
        Err(job_error(
            "episodes_incomplete",
            format!(
                "не скачано серий: {} ({})",
                missing.len(),
                missing.join(", ")
            ),
            ErrorCategory::Permanent,
            false,
        ))
    }

    /// Статус задачи в хранилище (источник истины для `pause`/`cancel`).
    fn stored_status(&self, job: &Arc<Mutex<DownloadJob>>) -> Result<Option<JobStatus>, JobError> {
        let id = lock_job(job)?.id.clone();
        let store = self.store.lock().map_err(|_| store_lock_error())?;
        Ok(store.get_job(&id).map_err(map_store)?.map(|job| job.status))
    }

    /// Остановлена ли задача извне (`Paused`/`Cancelled`).
    /// Паузы между длинными повторами временных сбоев (сеть/CDN «отпускает»
    /// не сразу). В тестах — миллисекунды, чтобы не тормозить прогон.
    #[cfg(not(test))]
    const TRANSIENT_PAUSES: [Duration; 4] = [
        Duration::from_secs(15),
        Duration::from_secs(30),
        Duration::from_secs(60),
        Duration::from_secs(120),
    ];
    /// См. `TRANSIENT_PAUSES`.
    #[cfg(test)]
    const TRANSIENT_PAUSES: [Duration; 4] = [Duration::from_millis(1); 4];

    /// Скачивает артефакт, повторяя временные сбои с нарастающей паузой.
    ///
    /// Внутри `download_artifact` уже есть `max_attempts` подряд; здесь —
    /// более длинные паузы на случай, когда CDN «отпускает» не сразу
    /// (длинная загрузка переживает серию обрывов). Пауза не держит семафор
    /// загрузчика и прерывается pause/cancel: `Ok(None)` — задачу остановили.
    async fn download_with_backoff(
        &self,
        job: &Arc<Mutex<DownloadJob>>,
        index: usize,
    ) -> Result<Option<DownloadOutcome>, JobError> {
        let mut pause = 0usize;
        loop {
            match self.download_artifact(job, index).await {
                Err(error)
                    if error.category == ErrorCategory::Transient
                        && pause < Self::TRANSIENT_PAUSES.len() =>
                {
                    let delay = Self::TRANSIENT_PAUSES[pause];
                    pause += 1;
                    tracing::warn!(
                        job = %lock_job(job)?.id,
                        attempt = pause,
                        delay_secs = delay.as_secs_f32(),
                        code = %error.code,
                        error = %error.message,
                        "временный сбой загрузки, повтор"
                    );
                    if self.sleep_unless_controlled(job, delay).await? {
                        return Ok(None);
                    }
                }
                Ok(outcome) => return Ok(Some(outcome)),
                Err(error) => return Err(error),
            }
        }
    }

    /// Ждёт `delay`, прерываясь при pause/cancel. `true` — задачу остановили.
    async fn sleep_unless_controlled(
        &self,
        job: &Arc<Mutex<DownloadJob>>,
        delay: Duration,
    ) -> Result<bool, JobError> {
        let deadline = Instant::now() + delay;
        while Instant::now() < deadline {
            if self.controlled(job)? {
                return Ok(true);
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        self.controlled(job)
    }

    fn controlled(&self, job: &Arc<Mutex<DownloadJob>>) -> Result<bool, JobError> {
        Ok(matches!(
            self.stored_status(job)?,
            Some(JobStatus::Paused | JobStatus::Cancelled)
        ))
    }

    /// Фиксирует прерывание артефактов при отмене задачи.
    fn after_control(&self, job: &Arc<Mutex<DownloadJob>>) {
        if !matches!(self.stored_status(job), Ok(Some(JobStatus::Cancelled))) {
            return;
        }
        let snapshot = match job.lock() {
            Ok(mut job) => {
                for artifact in &mut job.artifacts {
                    if matches!(
                        artifact.status,
                        ArtifactStatus::ResolvingUrl
                            | ArtifactStatus::Queued
                            | ArtifactStatus::Downloading
                    ) {
                        let _ = artifact.transition(ArtifactStatus::Interrupted);
                    }
                }
                job.touch();
                job.clone()
            }
            Err(_) => return,
        };
        if let Err(err) = self.save(&snapshot) {
            tracing::warn!(job = %snapshot.id, error = %err.message, "не удалось сохранить отмену");
        }
    }

    /// Разрешает ссылки и создаёт артефакты (по одному на файл).
    ///
    /// Серии разрешаются по одной, чтобы `FailurePolicy` могла понизить
    /// качество или пропустить конкретную серию, не срывая всю задачу.
    async fn resolve_into(&self, job: &Arc<Mutex<DownloadJob>>) -> Result<(), JobError> {
        let (url, voice_id, quality, range, policy, subtitles) = {
            let job = lock_job(job)?;
            let subtitles = if job.download_subtitles {
                if job.subtitle_langs.is_empty() {
                    SubtitleSelection::All
                } else {
                    SubtitleSelection::Languages(job.subtitle_langs.clone())
                }
            } else {
                SubtitleSelection::None
            };
            (
                job.title.url.clone(),
                job.selected_voice.clone(),
                job.selected_quality.clone(),
                job.episode_range,
                job.failure_policy,
                subtitles,
            )
        };

        let opts = self.resolve_opts();
        let resolved = self
            .resolver
            .resolve(&url, &opts)
            .await
            .map_err(map_resolve)?;
        let voice_name = resolved
            .voice(&voice_id)
            .map(|voice| voice.name.clone())
            .ok_or_else(|| {
                job_error(
                    "voice_not_found",
                    format!("озвучка {} недоступна", voice_id.as_str()),
                    ErrorCategory::Permanent,
                    false,
                )
            })?;
        let mut plans = Vec::new();
        if resolved.kind == TitleKind::Series {
            let episodes = episodes_in(&resolved, range.as_ref());
            if episodes.is_empty() {
                return Err(job_error(
                    "not_found",
                    "в выбранном диапазоне нет серий",
                    ErrorCategory::Permanent,
                    false,
                ));
            }
            for episode in episodes {
                let plan = self
                    .resolve_episode(
                        &resolved,
                        &voice_id,
                        &quality,
                        Some(episode),
                        &policy,
                        &opts,
                        &subtitles,
                    )
                    .await?;
                plans.push((Some(episode), plan));
            }
        } else {
            let plan = self
                .resolve_episode(
                    &resolved, &voice_id, &quality, None, &policy, &opts, &subtitles,
                )
                .await?;
            plans.push((None, plan));
        }

        let snapshot = self.snapshot(job)?;
        let mut artifacts = Vec::with_capacity(plans.len());
        let mut events = Vec::new();
        let mut skipped = 0;
        for (episode, plan) in plans {
            match plan {
                EpisodePlan::Skipped { reason } => {
                    skipped += 1;
                    if let Some(episode) = episode {
                        events.push(DomainEvent::EpisodeSkipped {
                            job_id: snapshot.id.clone(),
                            season: episode.season,
                            episode: episode.episode,
                            reason,
                        });
                    }
                }
                EpisodePlan::File {
                    video,
                    subtitles,
                    downgraded,
                } => {
                    let artifact = self.build_artifact(&snapshot, &voice_name, *video)?;
                    if let Some((from, to)) = downgraded {
                        events.push(DomainEvent::QualityDowngraded {
                            job_id: snapshot.id.clone(),
                            artifact_id: artifact.id.clone(),
                            from,
                            to,
                        });
                    }
                    artifacts.push(artifact);
                    for subtitle in subtitles {
                        artifacts.push(self.build_artifact(&snapshot, &voice_name, subtitle)?);
                    }
                }
            }
        }

        let snapshot = {
            let mut job = lock_job(job)?;
            job.artifacts = artifacts;
            job.skipped_at_resolve = skipped;
            job.resolved = true;
            job.touch();
            recompute_progress(&mut job);
            job.clone()
        };
        self.persist(&snapshot, &events)
    }

    fn build_artifact(
        &self,
        job: &DownloadJob,
        voice: &str,
        file: ResolvedFile,
    ) -> Result<FileArtifact, JobError> {
        let quality = file
            .quality
            .clone()
            .unwrap_or_else(|| job.selected_quality.clone());
        let (planned, language) = if file.kind == ArtifactKind::Subtitle {
            let subtitle = file
                .subtitle
                .as_ref()
                .ok_or_else(|| internal_error("у артефакта субтитров нет языка"))?;
            let lang = if subtitle.code.is_empty() {
                subtitle.lang.clone()
            } else {
                subtitle.code.clone()
            };
            let planned = plan_subtitle_path(
                job,
                &self.config.naming,
                file.episode,
                voice,
                &quality,
                &file.url,
                &lang,
            )
            .map_err(map_naming)?;
            (planned, Some(lang))
        } else {
            let planned = plan_path(
                job,
                &self.config.naming,
                file.episode,
                voice,
                &quality,
                &file.url,
            )
            .map_err(map_naming)?;
            (planned, None)
        };
        let mut artifact = FileArtifact::new(
            ArtifactId::new(uuid::Uuid::new_v4().to_string()),
            job.id.clone(),
            file.kind,
        );
        artifact.season = file.episode.map(|episode| episode.season);
        artifact.episode = file.episode.map(|episode| episode.episode);
        artifact.filename = planned.filename;
        artifact.target_path = planned.path;
        artifact.source_url = Some(file.url);
        artifact.language = language;
        if file.kind == ArtifactKind::Video {
            artifact.declared_quality = Some(quality);
        }
        artifact.size_bytes = file.size_bytes;
        artifact
            .transition(ArtifactStatus::ResolvingUrl)
            .map_err(map_artifact_transition)?;
        artifact
            .transition(ArtifactStatus::Queued)
            .map_err(map_artifact_transition)?;
        Ok(artifact)
    }

    /// Опции resolve из конфига: протокол потока (ADR-0022).
    fn resolve_opts(&self) -> ResolveOpts {
        ResolveOpts {
            protocol: self.config.protocol,
            ..ResolveOpts::default()
        }
    }

    /// Разрешает одну серию (или фильм) с учётом `on_missing_quality`.
    #[allow(clippy::too_many_arguments)]
    async fn resolve_episode(
        &self,
        title: &ResolvedTitle,
        voice_id: &rezka_core::VoiceId,
        quality: &Quality,
        episode: Option<EpisodeRef>,
        policy: &FailurePolicy,
        opts: &ResolveOpts,
        subtitles: &SubtitleSelection,
    ) -> Result<EpisodePlan, JobError> {
        let range = match episode {
            Some(episode) => Some(
                EpisodeRange::new(episode, RangeEnd::Exact(episode))
                    .map_err(|err| internal_error(err.to_string()))?,
            ),
            None => None,
        };
        let selection = Selection {
            voice_id: Some(voice_id.clone()),
            quality: Some(quality.clone()),
            max_quality: None,
            range,
            subtitles: subtitles.clone(),
        };
        match self.resolver.resolve_files(title, &selection, opts).await {
            Ok(files) => self.episode_from_files(files, episode, policy, subtitles),
            Err(ResolveError::NoMatch(message)) => match policy.on_missing_quality {
                MissingQualityAction::Downgrade => {
                    let selection = Selection {
                        voice_id: Some(voice_id.clone()),
                        quality: None,
                        max_quality: None,
                        range,
                        subtitles: subtitles.clone(),
                    };
                    let files = self
                        .resolver
                        .resolve_files(title, &selection, opts)
                        .await
                        .map_err(map_resolve)?;
                    let (video, subtitles_found) = split_files(files);
                    let video = video.ok_or_else(|| no_match_error("нет доступного качества"))?;
                    let available = video
                        .quality
                        .as_ref()
                        .ok_or_else(|| no_match_error("resolver не вернул качество видео"))?;
                    if available.rank() > quality.rank() {
                        return Err(job_error(
                            "quality_missing",
                            format!(
                                "нет качества не выше {} (доступно {})",
                                quality.label(),
                                available.label()
                            ),
                            ErrorCategory::Permanent,
                            false,
                        ));
                    }
                    let downgraded = (available.rank() < quality.rank())
                        .then(|| (quality.clone(), available.clone()));
                    self.episode_with_subtitles(
                        video,
                        subtitles_found,
                        episode,
                        policy,
                        subtitles,
                        downgraded,
                    )
                }
                MissingQualityAction::SkipEpisode => {
                    if episode.is_none() {
                        return Err(job_error(
                            "quality_missing",
                            message,
                            ErrorCategory::Permanent,
                            false,
                        ));
                    }
                    Ok(EpisodePlan::Skipped { reason: message })
                }
                MissingQualityAction::FailJob => Err(job_error(
                    "quality_missing",
                    message,
                    ErrorCategory::Permanent,
                    false,
                )),
            },
            Err(error) => Err(map_resolve(error)),
        }
    }

    fn episode_from_files(
        &self,
        files: Vec<ResolvedFile>,
        episode: Option<EpisodeRef>,
        policy: &FailurePolicy,
        wanted: &SubtitleSelection,
    ) -> Result<EpisodePlan, JobError> {
        let (video, subtitles) = split_files(files);
        let video = video.ok_or_else(|| no_match_error("resolver не вернул файл"))?;
        self.episode_with_subtitles(video, subtitles, episode, policy, wanted, None)
    }

    /// Применяет `on_missing_subtitles` и собирает план серии.
    fn episode_with_subtitles(
        &self,
        video: ResolvedFile,
        subtitles: Vec<ResolvedFile>,
        episode: Option<EpisodeRef>,
        policy: &FailurePolicy,
        wanted: &SubtitleSelection,
        downgraded: Option<(Quality, Quality)>,
    ) -> Result<EpisodePlan, JobError> {
        let missing = *wanted != SubtitleSelection::None && subtitles.is_empty();
        if missing
            && policy.on_missing_subtitles == MissingSubsAction::SkipEpisode
            && episode.is_some()
        {
            return Ok(EpisodePlan::Skipped {
                reason: "нет выбранных субтитров".to_string(),
            });
        }
        Ok(EpisodePlan::File {
            video: Box::new(video),
            subtitles,
            downgraded,
        })
    }

    async fn download_all(&self, job: &Arc<Mutex<DownloadJob>>) -> Result<(), JobError> {
        let id = lock_job(job)?.id.clone();
        let result = self.download_all_inner(job).await;
        // Троттл прогресса больше не нужен: следующая задача заведёт свой.
        if let Ok(mut map) = self.progress_throttles.lock() {
            map.remove(&id);
        }
        result
    }

    async fn download_all_inner(&self, job: &Arc<Mutex<DownloadJob>>) -> Result<(), JobError> {
        let (kinds, kind, policy) = {
            let job = lock_job(job)?;
            (
                job.artifacts
                    .iter()
                    .map(|artifact| artifact.kind)
                    .collect::<Vec<_>>(),
                job.title.kind,
                job.failure_policy,
            )
        };
        let limit = self.config.max_concurrent_artifacts.max(1);
        let mut videos = Vec::new();
        let mut subtitles = Vec::new();
        for (index, artifact_kind) in kinds.into_iter().enumerate() {
            match artifact_kind {
                ArtifactKind::Video => videos.push(index),
                ArtifactKind::Subtitle => subtitles.push(index),
            }
        }
        let groups = match self.config.download_order {
            DownloadOrder::Video => [videos, subtitles],
            DownloadOrder::Subtitles => [subtitles, videos],
        };

        for group in groups {
            let mut stream = futures_util::stream::iter(group)
                .map(|index| async move { self.download_one(job, index, kind, policy).await })
                .buffer_unordered(limit);
            let mut first_error = None;
            while let Some(result) = stream.next().await {
                if let Err(error) = result
                    && first_error.is_none()
                {
                    first_error = Some(error);
                }
            }
            if let Some(error) = first_error {
                return Err(error);
            }
        }
        Ok(())
    }

    /// Скачивает один артефакт с учётом его текущего статуса и политики сбоев.
    async fn download_one(
        &self,
        job: &Arc<Mutex<DownloadJob>>,
        index: usize,
        kind: TitleKind,
        policy: FailurePolicy,
    ) -> Result<(), JobError> {
        if self.controlled(job)? {
            return Ok(());
        }
        let (status, artifact_kind) = {
            let job = lock_job(job)?;
            let artifact = job
                .artifacts
                .get(index)
                .ok_or_else(|| internal_error("артефакт исчез из задачи"))?;
            (artifact.status, artifact.kind)
        };
        match status {
            ArtifactStatus::Completed | ArtifactStatus::Skipped => return Ok(()),
            ArtifactStatus::Failed => {
                if artifact_kind == ArtifactKind::Subtitle
                    && policy.on_subtitle_fail == SubFailAction::SkipSubs
                {
                    self.skip_artifact(job, index, None)?;
                    return Ok(());
                }
                if artifact_kind == ArtifactKind::Video
                    && kind == TitleKind::Series
                    && policy.on_episode_fail == EpisodeFailAction::SkipEpisode
                {
                    self.skip_artifact(job, index, None)?;
                    return Ok(());
                }
                return Err(job_error(
                    "artifact_failed",
                    format!("файл {} уже завершился ошибкой", index + 1),
                    ErrorCategory::Permanent,
                    false,
                ));
            }
            _ => {}
        }
        if self.controlled(job)? {
            return Ok(());
        }
        self.prepare_artifact(job, index)?;

        match self.download_with_backoff(job, index).await {
            Ok(Some(outcome)) => self.complete_artifact(job, index, outcome),
            Ok(None) => Ok(()),
            Err(error) if error.category == ErrorCategory::Disk => {
                self.fail_artifact(job, index, error.clone())?;
                Err(error)
            }
            Err(error) if artifact_kind == ArtifactKind::Subtitle => {
                match policy.on_subtitle_fail {
                    SubFailAction::SkipSubs => {
                        self.skip_artifact(job, index, Some(error))?;
                        Ok(())
                    }
                    SubFailAction::Retry => match self.download_with_backoff(job, index).await {
                        Ok(Some(outcome)) => self.complete_artifact(job, index, outcome),
                        Ok(None) => Ok(()),
                        Err(second) => {
                            self.fail_artifact(job, index, second.clone())?;
                            Err(second)
                        }
                    },
                    SubFailAction::FailJob => {
                        self.fail_artifact(job, index, error.clone())?;
                        Err(error)
                    }
                }
            }
            // Временный сбой видео — это чаще всего истёкшая подписанная
            // ссылка или сменившийся узел CDN, а не отсутствие серии. Берём
            // свежий resolve и пробуем ещё раз; `skip_episode` для такого
            // случая молча терял серию.
            Err(error)
                if artifact_kind == ArtifactKind::Video
                    && error.category == ErrorCategory::Transient =>
            {
                match self.refresh_artifact(job, index).await {
                    Ok(()) => match self.download_with_backoff(job, index).await {
                        Ok(Some(outcome)) => self.complete_artifact(job, index, outcome),
                        Ok(None) => Ok(()),
                        Err(second) => self.apply_episode_policy(job, index, kind, policy, second),
                    },
                    Err(refresh_error) => {
                        self.apply_episode_policy(job, index, kind, policy, refresh_error)
                    }
                }
            }
            Err(error) => self.apply_episode_policy(job, index, kind, policy, error),
        }
    }

    /// Применяет политику [`EpisodeFailAction`] к упавшей серии.
    fn apply_episode_policy(
        &self,
        job: &Arc<Mutex<DownloadJob>>,
        index: usize,
        kind: TitleKind,
        policy: FailurePolicy,
        error: JobError,
    ) -> Result<(), JobError> {
        match policy.on_episode_fail {
            EpisodeFailAction::SkipEpisode if kind == TitleKind::Series => {
                self.skip_artifact(job, index, Some(error))?;
                Ok(())
            }
            _ => {
                self.fail_artifact(job, index, error.clone())?;
                Err(error)
            }
        }
    }

    /// Скачивает текущий артефакт, обновляя прогресс задачи.
    async fn download_artifact(
        &self,
        job: &Arc<Mutex<DownloadJob>>,
        index: usize,
    ) -> Result<DownloadOutcome, JobError> {
        let request = {
            let job = lock_job(job)?;
            let artifact = &job.artifacts[index];
            DownloadRequest {
                url: artifact.source_url.clone().ok_or_else(|| {
                    job_error(
                        "artifact_url_missing",
                        "у артефакта нет прямой ссылки",
                        ErrorCategory::Permanent,
                        false,
                    )
                })?,
                target_path: artifact.target_path.clone(),
                kind: artifact.kind,
                quality: artifact.declared_quality.clone(),
                expected_bytes: artifact.size_bytes,
            }
        };
        if let Some(parent) = request.target_path.parent()
            && let Err(err) = std::fs::create_dir_all(parent)
        {
            return Err(job_error(
                "disk",
                format!("не удалось создать каталог {}: {err}", parent.display()),
                ErrorCategory::Disk,
                false,
            ));
        }

        let throttle = {
            let id = lock_job(job)?.id.clone();
            let mut map = match self.progress_throttles.lock() {
                Ok(map) => map,
                Err(_) => return Err(internal_error("троттл прогресса отравлен")),
            };
            map.entry(id)
                .or_insert_with(|| {
                    Arc::new(Mutex::new(Instant::now() - self.config.progress_interval))
                })
                .clone()
        };
        let sink = JobProgressSink {
            job: job.clone(),
            store: self.store.clone(),
            index,
            interval: self.config.progress_interval,
            last: throttle,
            meter: Mutex::new(SpeedMeter::default()),
        };
        let outcome = self.downloader.download(&request, &sink).await;
        drop(sink);
        outcome.map_err(map_download)
    }

    /// Повторно разрешает серию перед повтором (`on_episode_fail = retry`).
    async fn refresh_artifact(
        &self,
        job: &Arc<Mutex<DownloadJob>>,
        index: usize,
    ) -> Result<(), JobError> {
        let (url, voice_id, quality, episode, policy) = {
            let job = lock_job(job)?;
            let artifact = job
                .artifacts
                .get(index)
                .ok_or_else(|| internal_error("артефакт исчез из задачи"))?;
            (
                job.title.url.clone(),
                job.selected_voice.clone(),
                artifact
                    .declared_quality
                    .clone()
                    .unwrap_or_else(|| job.selected_quality.clone()),
                artifact
                    .season
                    .zip(artifact.episode)
                    .map(|(season, episode)| EpisodeRef::new(season, episode)),
                job.failure_policy,
            )
        };
        let opts = self.resolve_opts();
        let resolved = self
            .resolver
            .resolve(&url, &opts)
            .await
            .map_err(map_resolve)?;
        let plan = self
            .resolve_episode(
                &resolved,
                &voice_id,
                &quality,
                episode,
                &policy,
                &opts,
                &SubtitleSelection::None,
            )
            .await?;
        let EpisodePlan::File {
            video, downgraded, ..
        } = plan
        else {
            return Err(job_error(
                "quality_missing",
                "серия больше недоступна в выбранном качестве",
                ErrorCategory::Permanent,
                false,
            ));
        };
        let (snapshot, event) = {
            let mut job = lock_job(job)?;
            let job_id = job.id.clone();
            let artifact = job
                .artifacts
                .get_mut(index)
                .ok_or_else(|| internal_error("артефакт исчез из задачи"))?;
            artifact.source_url = Some(video.url);
            artifact.declared_quality = video.quality.clone();
            if video.size_bytes.is_some() {
                artifact.size_bytes = video.size_bytes;
            }
            let event = downgraded.map(|(from, to)| DomainEvent::QualityDowngraded {
                job_id,
                artifact_id: artifact.id.clone(),
                from,
                to,
            });
            job.touch();
            (job.clone(), event)
        };
        match event {
            Some(event) => self.persist(&snapshot, &[event]),
            None => self.save(&snapshot),
        }
    }

    /// Помечает артефакт пропущенным и фиксирует событие.
    fn skip_artifact(
        &self,
        job: &Arc<Mutex<DownloadJob>>,
        index: usize,
        error: Option<JobError>,
    ) -> Result<(), JobError> {
        let (snapshot, events) = {
            let mut job = lock_job(job)?;
            let job_id = job.id.clone();
            let artifact = job
                .artifacts
                .get_mut(index)
                .ok_or_else(|| internal_error("артефакт исчез из задачи"))?;
            if artifact.status != ArtifactStatus::Skipped {
                artifact
                    .transition(ArtifactStatus::Skipped)
                    .map_err(map_artifact_transition)?;
            }
            // `.part` оставляем: пропуск — это «серия не удалась сейчас», а не
            // приговор. Иначе `retry` начинает с нуля и теряет гигабайты
            // прогресса (ровно это случилось с «Большой медведицей»).
            let mut events = Vec::new();
            let reason = error
                .as_ref()
                .map(|error| error.message.clone())
                .unwrap_or_else(|| "файл был пропущен ранее".to_string());
            match artifact.kind {
                ArtifactKind::Video => {
                    if let (Some(season), Some(episode)) = (artifact.season, artifact.episode) {
                        events.push(DomainEvent::EpisodeSkipped {
                            job_id,
                            season,
                            episode,
                            reason,
                        });
                    }
                }
                ArtifactKind::Subtitle => {
                    events.push(DomainEvent::SubtitleSkipped {
                        job_id,
                        artifact_id: artifact.id.clone(),
                        reason,
                    });
                }
            }
            recompute_progress(&mut job);
            (job.clone(), events)
        };
        self.persist(&snapshot, &events)
    }

    /// Приводит артефакт в [`ArtifactStatus::Queued`] перед скачиванием.
    fn prepare_artifact(
        &self,
        job: &Arc<Mutex<DownloadJob>>,
        index: usize,
    ) -> Result<(), JobError> {
        let mut job = lock_job(job)?;
        let artifact = job
            .artifacts
            .get_mut(index)
            .ok_or_else(|| internal_error("артефакт исчез из задачи"))?;
        match artifact.status {
            ArtifactStatus::Pending => {
                artifact
                    .transition(ArtifactStatus::ResolvingUrl)
                    .map_err(map_artifact_transition)?;
                artifact
                    .transition(ArtifactStatus::Queued)
                    .map_err(map_artifact_transition)?;
                artifact
                    .transition(ArtifactStatus::Downloading)
                    .map_err(map_artifact_transition)?;
            }
            ArtifactStatus::Interrupted => {
                artifact
                    .transition(ArtifactStatus::Queued)
                    .map_err(map_artifact_transition)?;
                artifact
                    .transition(ArtifactStatus::Downloading)
                    .map_err(map_artifact_transition)?;
            }
            ArtifactStatus::Queued => {
                artifact
                    .transition(ArtifactStatus::Downloading)
                    .map_err(map_artifact_transition)?;
            }
            ArtifactStatus::Downloading => {}
            other => {
                return Err(internal_error(format!(
                    "артефакт в неожиданном статусе: {}",
                    other.as_str()
                )));
            }
        }
        Ok(())
    }

    fn complete_artifact(
        &self,
        job: &Arc<Mutex<DownloadJob>>,
        index: usize,
        outcome: DownloadOutcome,
    ) -> Result<(), JobError> {
        let (snapshot, event) = {
            let mut job = lock_job(job)?;
            let job_id = job.id.clone();
            let artifact = job
                .artifacts
                .get_mut(index)
                .ok_or_else(|| internal_error("артефакт исчез из задачи"))?;
            artifact
                .transition(ArtifactStatus::Verifying)
                .map_err(map_artifact_transition)?;
            artifact
                .transition(ArtifactStatus::Completed)
                .map_err(map_artifact_transition)?;
            artifact.downloaded_bytes = outcome.bytes;
            artifact.size_bytes = Some(outcome.bytes);
            artifact.etag = outcome.etag;
            // HLS: движок мог выбрать `.mp4` вместо запланированного `.ts`.
            if let Some(path) = outcome.final_path {
                if let Some(name) = path.file_name().and_then(|name| name.to_str()) {
                    artifact.filename = name.to_string();
                }
                artifact.target_path = path;
            }
            artifact.attempts += 1;
            let artifact_id = artifact.id.clone();
            recompute_progress(&mut job);
            let event = DomainEvent::ArtifactCompleted {
                job_id,
                artifact_id,
            };
            (job.clone(), event)
        };
        self.persist(&snapshot, &[event])
    }

    fn fail_artifact(
        &self,
        job: &Arc<Mutex<DownloadJob>>,
        index: usize,
        error: JobError,
    ) -> Result<(), JobError> {
        let (snapshot, event) = {
            let mut job = lock_job(job)?;
            let job_id = job.id.clone();
            let artifact = job
                .artifacts
                .get_mut(index)
                .ok_or_else(|| internal_error("артефакт исчез из задачи"))?;
            if artifact.status != ArtifactStatus::Failed {
                artifact
                    .transition(ArtifactStatus::Failed)
                    .map_err(map_artifact_transition)?;
            }
            // Постоянная ошибка: частичный файл уже не пригодится для resume.
            if !error.retryable {
                remove_partial_files(&artifact.target_path);
            }
            artifact.attempts += 1;
            let event = DomainEvent::ArtifactFailed {
                job_id,
                artifact_id: artifact.id.clone(),
                error,
            };
            (job.clone(), event)
        };
        self.persist(&snapshot, &[event])
    }

    fn transition(&self, job: &Arc<Mutex<DownloadJob>>, next: JobStatus) -> Result<(), JobError> {
        let (snapshot, event) = {
            let mut job = lock_job(job)?;
            if job.status == next {
                return Ok(());
            }
            let from = job.status;
            job.transition(next)
                .map_err(|err| internal_error(err.to_string()))?;
            if matches!(
                next,
                JobStatus::Completed | JobStatus::Failed | JobStatus::Paused | JobStatus::Ready
            ) {
                job.progress.speed_bps = None;
                job.progress.eta_seconds = None;
            }
            let event = DomainEvent::JobStatusChanged {
                job_id: job.id.clone(),
                from,
                to: next,
            };
            (job.clone(), event)
        };
        self.persist(&snapshot, &[event])
    }

    fn fail(&self, job: &Arc<Mutex<DownloadJob>>, error: JobError) {
        let (snapshot, event) = match job.lock() {
            Ok(mut job) => {
                let from = job.status;
                let event = if job.status == JobStatus::Failed {
                    job.error = Some(error);
                    None
                } else if job.fail(error.clone()).is_ok() {
                    Some(DomainEvent::JobStatusChanged {
                        job_id: job.id.clone(),
                        from,
                        to: JobStatus::Failed,
                    })
                } else {
                    job.error = Some(error);
                    None
                };
                (job.clone(), event)
            }
            Err(_) => return,
        };
        let result = match event {
            Some(event) => self.persist(&snapshot, &[event]),
            None => self.save(&snapshot),
        };
        if let Err(err) = result {
            tracing::error!(job = %snapshot.id, error = %err.message, "не удалось сохранить ошибку задачи");
        }
    }

    fn snapshot(&self, job: &Arc<Mutex<DownloadJob>>) -> Result<DownloadJob, JobError> {
        Ok(lock_job(job)?.clone())
    }

    fn save(&self, job: &DownloadJob) -> Result<(), JobError> {
        let mut job = job.clone();
        self.apply_control(&mut job);
        let store = self.store.lock().map_err(|_| store_lock_error())?;
        store.save_job(&job).map_err(map_store)
    }

    fn persist(&self, job: &DownloadJob, events: &[DomainEvent]) -> Result<(), JobError> {
        let mut job = job.clone();
        self.apply_control(&mut job);
        let store = self.store.lock().map_err(|_| store_lock_error())?;
        store.persist(&job, events).map_err(map_store)?;
        drop(store);
        // Публикуем только после успешной записи в event log.
        self.events.publish_all(events);
        Ok(())
    }

    /// Не даёт исполнителю перезаписать `Paused`/`Cancelled`, выставленные
    /// обработчиком IPC, пока задача ещё выполняется.
    fn apply_control(&self, job: &mut DownloadJob) {
        if matches!(job.status, JobStatus::Paused | JobStatus::Cancelled) {
            return;
        }
        let Ok(store) = self.store.lock() else {
            return;
        };
        if let Ok(Some(current)) = store.get_job(&job.id)
            && matches!(current.status, JobStatus::Paused | JobStatus::Cancelled)
        {
            job.status = current.status;
        }
    }
}

/// Планировщик: выбирает задачи из очереди и запускает исполнителей.
pub struct DownloadRunner {
    executor: Arc<JobExecutor>,
    store: Arc<Mutex<Store>>,
    notify: Arc<Notify>,
    control: JobControl,
    max_concurrent: usize,
    poll_interval: Duration,
}

impl DownloadRunner {
    /// Создаёт планировщик.
    pub fn new(
        store: Arc<Mutex<Store>>,
        resolver: Arc<dyn Resolver>,
        downloader: Arc<dyn Downloader>,
        config: RunnerConfig,
        notify: Arc<Notify>,
        control: JobControl,
        events: EventBus,
    ) -> Self {
        let executor = Arc::new(JobExecutor::new(
            store.clone(),
            resolver,
            downloader,
            config.clone(),
            events,
        ));
        Self {
            executor,
            store,
            notify,
            control,
            max_concurrent: config.max_concurrent_jobs,
            poll_interval: config.poll_interval,
        }
    }

    /// Работает до shutdown, затем прерывает активные задачи.
    ///
    /// Незавершённые загрузки остаются в `.part`; при следующем запуске
    /// recovery переведёт задачи в `Ready` и они продолжат скачивание.
    pub async fn run(self, shutdown: watch::Receiver<bool>) {
        let mut tasks: JoinSet<(JobId, Result<(), JobError>)> = JoinSet::new();
        let mut active: HashSet<JobId> = HashSet::new();
        let mut ticker = tokio::time::interval(self.poll_interval);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

        loop {
            tokio::select! {
                biased;
                _ = wait_shutdown(shutdown.clone()) => break,
                joined = tasks.join_next(), if !tasks.is_empty() => {
                    if let Some(Ok((id, result))) = joined {
                        active.remove(&id);
                        if let Err(error) = result {
                            tracing::warn!(job = %id, code = %error.code, "задача завершилась с ошибкой");
                        }
                    }
                }
                _ = self.notify.notified() => {}
                _ = ticker.tick() => {}
            }
            self.fill(&mut tasks, &mut active);
        }

        tasks.abort_all();
        while tasks.join_next().await.is_some() {}
        tracing::info!("загрузчик остановлен");
    }

    fn fill(
        &self,
        tasks: &mut JoinSet<(JobId, Result<(), JobError>)>,
        active: &mut HashSet<JobId>,
    ) {
        let slots = self.max_concurrent.saturating_sub(active.len());
        if slots == 0 {
            return;
        }
        let jobs = match self.runnable_jobs() {
            Ok(jobs) => jobs,
            Err(err) => {
                tracing::error!(error = %err.message, "не удалось прочитать очередь");
                return;
            }
        };
        let jobs: Vec<DownloadJob> = jobs
            .into_iter()
            .filter(|job| !active.contains(&job.id))
            .take(slots)
            .collect();
        for job in jobs {
            active.insert(job.id.clone());
            let executor = self.executor.clone();
            let control = self.control.clone();
            let cancel = self.control.register(&job.id);
            tasks.spawn(async move {
                let id = job.id.clone();
                let result = executor.execute_controlled(job, cancel).await;
                control.release(&id);
                (id, result)
            });
        }
    }

    fn runnable_jobs(&self) -> Result<Vec<DownloadJob>, JobError> {
        let store = self.store.lock().map_err(|_| store_lock_error())?;
        let mut jobs = store.load_jobs().map_err(map_store)?;
        jobs.retain(|job| matches!(job.status, JobStatus::Pending | JobStatus::Ready));
        jobs.sort_by(|left, right| {
            right
                .priority
                .cmp(&left.priority)
                .then_with(|| left.created_at.cmp(&right.created_at))
        });
        Ok(jobs)
    }
}

/// Прогресс одного файла: обновляет задачу и периодически сохраняет её.
struct JobProgressSink {
    job: Arc<Mutex<DownloadJob>>,
    store: Arc<Mutex<Store>>,
    index: usize,
    interval: Duration,
    /// Общий на задачу троттл записи (P2-3): N файлов — одна запись в
    /// `interval`, а не N.
    last: Arc<Mutex<Instant>>,
    /// Сглаженная скорость и ETA по агрегированному прогрессу задачи.
    meter: Mutex<SpeedMeter>,
}

/// Измерение скорости по приросту байт между отчётами.
#[derive(Default)]
struct SpeedMeter {
    last_bytes: u64,
    last_at: Option<Instant>,
    ema: Option<f64>,
}

impl SpeedMeter {
    /// Обновляет скорость и ETA; `None`, пока не накоплено окно измерения.
    fn sample(&mut self, bytes: u64, total: Option<u64>) -> (Option<u64>, Option<u64>) {
        let now = Instant::now();
        let Some(last_at) = self.last_at else {
            self.last_at = Some(now);
            self.last_bytes = bytes;
            return (None, None);
        };
        let elapsed = now.duration_since(last_at).as_secs_f64();
        if elapsed < 0.2 {
            return (
                self.ema.map(|speed| speed.max(0.0) as u64),
                eta(self.ema, bytes, total),
            );
        }
        let delta = bytes.saturating_sub(self.last_bytes) as f64;
        let instant = (delta / elapsed).max(0.0);
        // EMA сглаживает всплески при завершении серии/смене файла.
        let ema = self.ema.map_or(instant, |prev| prev * 0.7 + instant * 0.3);
        self.ema = Some(ema);
        self.last_bytes = bytes;
        self.last_at = Some(now);
        let speed = (ema >= 1.0).then_some(ema as u64);
        (speed, eta(Some(ema), bytes, total))
    }
}

/// Оценка времени до завершения (секунды) по текущей скорости.
fn eta(speed: Option<f64>, bytes: u64, total: Option<u64>) -> Option<u64> {
    let speed = speed.filter(|speed| *speed > 1.0)?;
    let total = total?;
    let remaining = total.saturating_sub(bytes) as f64;
    Some((remaining / speed).ceil() as u64)
}

impl ProgressSink for JobProgressSink {
    fn report(&self, downloaded: u64, total: Option<u64>) {
        let snapshot = match self.job.lock() {
            Ok(mut job) => {
                if let Some(artifact) = job.artifacts.get_mut(self.index) {
                    artifact.downloaded_bytes = downloaded;
                    if total.is_some() {
                        artifact.size_bytes = total;
                    }
                }
                recompute_progress(&mut job);
                let aggregate = job.progress.downloaded_bytes;
                let total = job
                    .progress
                    .total_bytes
                    .or(job.progress.estimated_total_bytes);
                let (speed, eta) = match self.meter.lock() {
                    Ok(mut meter) => meter.sample(aggregate, total),
                    Err(_) => (None, None),
                };
                job.progress.speed_bps = speed;
                job.progress.eta_seconds = eta;
                job.clone()
            }
            Err(_) => return,
        };
        let should_save = match self.last.lock() {
            Ok(mut last) => {
                if last.elapsed() >= self.interval {
                    *last = Instant::now();
                    true
                } else {
                    false
                }
            }
            Err(_) => false,
        };
        if !should_save {
            return;
        }
        let event =
            snapshot
                .artifacts
                .get(self.index)
                .map(|artifact| DomainEvent::ArtifactProgress {
                    job_id: snapshot.id.clone(),
                    artifact_id: artifact.id.clone(),
                    downloaded_bytes: artifact.downloaded_bytes,
                    total_bytes: artifact.size_bytes,
                });
        let Ok(store) = self.store.lock() else {
            return;
        };
        let mut snapshot = snapshot;
        if let Ok(Some(current)) = store.get_job(&snapshot.id)
            && matches!(current.status, JobStatus::Paused | JobStatus::Cancelled)
        {
            snapshot.status = current.status;
        }
        let result = match event {
            Some(event) => store.persist(&snapshot, &[event]),
            None => store.save_job(&snapshot),
        };
        if let Err(err) = result {
            tracing::warn!(job = %snapshot.id, error = %err, "не удалось сохранить прогресс");
        }
    }
}

/// Удаляет незавершённые файлы артефакта (`.part`, resume-метаданные, HLS-состояние).
fn remove_partial_files(target: &Path) -> usize {
    let mut targets = vec![target.to_path_buf()];
    for extension in ["mp4", "ts"] {
        let candidate = target.with_extension(extension);
        if !targets.contains(&candidate) {
            targets.push(candidate);
        }
    }
    let mut removed = 0;
    for target in targets {
        for suffix in [".part", ".part.meta.json", ".part.hls.json"] {
            let mut os = target.as_os_str().to_os_string();
            os.push(suffix);
            if std::fs::remove_file(PathBuf::from(os)).is_ok() {
                removed += 1;
            }
        }
    }
    removed
}

fn recompute_progress(job: &mut DownloadJob) {
    let artifacts: Vec<&FileArtifact> = job
        .artifacts
        .iter()
        .filter(|artifact| artifact.status != ArtifactStatus::Skipped)
        .collect();
    let downloaded = artifacts
        .iter()
        .map(|artifact| artifact.downloaded_bytes)
        .sum();
    let sizes: Vec<Option<u64>> = artifacts
        .iter()
        .map(|artifact| artifact.size_bytes)
        .collect();
    let total = sizes
        .iter()
        .copied()
        .collect::<Option<Vec<_>>>()
        .map(|sizes| sizes.into_iter().sum());
    // Пока размеры известны не у всех серий, оцениваем общий размер по
    // среднему известному: это даёт ETA, не выдавая оценку за точный размер.
    let estimated = if total.is_some() {
        total
    } else {
        let known: Vec<u64> = sizes.iter().flatten().copied().collect();
        (!known.is_empty() && !artifacts.is_empty()).then(|| {
            let average = known.iter().sum::<u64>() / known.len() as u64;
            average.saturating_mul(artifacts.len() as u64)
        })
    };
    job.progress.downloaded_bytes = downloaded;
    job.progress.total_bytes = total;
    job.progress.estimated_total_bytes = estimated;
    job.progress.skipped_files = job.skipped_at_resolve
        + u32::try_from(
            job.artifacts
                .iter()
                .filter(|artifact| artifact.status == ArtifactStatus::Skipped)
                .count(),
        )
        .unwrap_or(u32::MAX);
}

/// Серии тайтла в выбранном диапазоне (все — если диапазона нет).
fn episodes_in(title: &ResolvedTitle, range: Option<&EpisodeRange>) -> Vec<EpisodeRef> {
    let mut episodes: Vec<EpisodeRef> = title
        .seasons
        .iter()
        .flat_map(|season| {
            season
                .episodes
                .iter()
                .map(move |episode| EpisodeRef::new(season.number, episode.number))
        })
        .collect();
    episodes.sort_unstable();
    if let Some(range) = range {
        episodes.retain(|episode| episode_in_range(range, *episode));
    }
    episodes
}

fn episode_in_range(range: &EpisodeRange, point: EpisodeRef) -> bool {
    if point < range.from {
        return false;
    }
    match range.to {
        RangeEnd::Exact(end) => point <= end,
        RangeEnd::EndOfSeason(season) => point.season <= season,
        RangeEnd::EndOfSeries => true,
    }
}

fn no_match_error(message: impl Into<String>) -> JobError {
    job_error("not_found", message, ErrorCategory::Permanent, false)
}

fn lock_job(job: &Arc<Mutex<DownloadJob>>) -> Result<MutexGuard<'_, DownloadJob>, JobError> {
    job.lock()
        .map_err(|_| internal_error("блокировка задачи отравлена"))
}

async fn wait_cancel(cancel: &mut watch::Receiver<bool>) {
    if *cancel.borrow() {
        return;
    }
    while cancel.changed().await.is_ok() {
        if *cancel.borrow() {
            return;
        }
    }
    std::future::pending::<()>().await;
}

pub(crate) async fn wait_shutdown(mut shutdown: watch::Receiver<bool>) {
    if *shutdown.borrow() {
        return;
    }
    while shutdown.changed().await.is_ok() {
        if *shutdown.borrow() {
            return;
        }
    }
}

fn job_error(
    code: &str,
    message: impl Into<String>,
    category: ErrorCategory,
    retryable: bool,
) -> JobError {
    JobError {
        code: code.to_string(),
        message: message.into(),
        category,
        retryable,
    }
}

fn internal_error(message: impl Into<String>) -> JobError {
    job_error("internal", message, ErrorCategory::Transient, true)
}

fn store_lock_error() -> JobError {
    internal_error("блокировка хранилища отравлена")
}

fn map_store(err: StoreError) -> JobError {
    internal_error(format!("хранилище: {err}"))
}

fn map_artifact_transition(err: rezka_core::ArtifactTransitionError) -> JobError {
    internal_error(err.to_string())
}

fn map_naming(err: NamingError) -> JobError {
    job_error("naming", err.to_string(), ErrorCategory::Permanent, false)
}

fn map_resolve(err: ResolveError) -> JobError {
    match err {
        ResolveError::NoMatch(message) | ResolveError::Unavailable(message) => {
            job_error("not_found", message, ErrorCategory::Permanent, false)
        }
        ResolveError::Permanent(message) | ResolveError::Parse(message) => job_error(
            "resolver_permanent",
            message,
            ErrorCategory::Permanent,
            false,
        ),
        ResolveError::Transient(message) => job_error(
            "resolver_transient",
            message,
            ErrorCategory::Transient,
            true,
        ),
        ResolveError::Challenge(message) => job_error(
            "resolver_challenge",
            message,
            ErrorCategory::AuthChallenge,
            false,
        ),
        ResolveError::Internal => job_error(
            "resolver_internal",
            "внутренняя ошибка resolver",
            ErrorCategory::Transient,
            true,
        ),
    }
}

fn map_download(err: rezka_downloader::DownloadError) -> JobError {
    use rezka_downloader::DownloadError;
    match err {
        DownloadError::Transient(message) => job_error(
            "download_transient",
            message,
            ErrorCategory::Transient,
            true,
        ),
        DownloadError::Permanent(message) => job_error(
            "download_permanent",
            message,
            ErrorCategory::Permanent,
            false,
        ),
        DownloadError::Challenge(message) => job_error(
            "download_challenge",
            message,
            ErrorCategory::AuthChallenge,
            false,
        ),
        DownloadError::Disk(message) => job_error("disk", message, ErrorCategory::Disk, false),
        DownloadError::Internal(message) => {
            job_error("download_internal", message, ErrorCategory::Transient, true)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use rezka_core::{
        DomainEvent, Episode, EpisodeFailAction, EpisodeRange, EpisodeRef, FailurePolicy,
        JobProgress, MissingQualityAction, MissingSubsAction, Quality, RangeEnd, Season, Source,
        SubFailAction, TitleKind,
    };
    use rezka_resolver::{
        ResolvedFile, ResolvedSubtitle, ResolvedTitle, ResolvedVoice, SubtitleSelection,
    };
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tempfile::TempDir;

    async fn resolve_files(
        title: &ResolvedTitle,
        selection: &Selection,
    ) -> Result<Vec<ResolvedFile>, ResolveError> {
        let voice = selection
            .voice_id
            .clone()
            .unwrap_or_else(|| title.default_voice().unwrap().id.clone());
        let quality = selection.quality.clone().unwrap_or(Quality::Q1080);
        if title.kind == TitleKind::Series {
            let episodes = match selection.range {
                Some(range) => {
                    let start = range.from;
                    let end = match range.to {
                        RangeEnd::Exact(end) => end,
                        _ => start,
                    };
                    let mut episodes = Vec::new();
                    for season in &title.seasons {
                        for episode in &season.episodes {
                            let point = EpisodeRef::new(season.number, episode.number);
                            if point >= start && point <= end {
                                episodes.push(point);
                            }
                        }
                    }
                    episodes
                }
                None => Vec::new(),
            };
            return Ok(episodes
                .into_iter()
                .map(|episode| ResolvedFile {
                    url: format!(
                        "https://cdn.example/s{:02}e{:02}.mp4",
                        episode.season, episode.episode
                    ),
                    quality: Some(quality.clone()),
                    voice_id: voice.clone(),
                    episode: Some(episode),
                    size_bytes: None,
                    kind: ArtifactKind::Video,
                    subtitle: None,
                })
                .collect());
        }
        Ok(vec![ResolvedFile {
            url: "https://cdn.example/movie.mp4".into(),
            quality: Some(quality),
            voice_id: voice,
            episode: None,
            size_bytes: None,
            kind: ArtifactKind::Video,
            subtitle: None,
        }])
    }

    struct MovieResolver {
        calls: AtomicUsize,
    }

    impl MovieResolver {
        fn new() -> Self {
            Self {
                calls: AtomicUsize::new(0),
            }
        }
    }

    #[async_trait]
    impl Resolver for MovieResolver {
        async fn resolve(
            &self,
            _url: &str,
            _opts: &ResolveOpts,
        ) -> Result<ResolvedTitle, ResolveError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Ok(movie_title())
        }

        async fn resolve_files(
            &self,
            title: &ResolvedTitle,
            selection: &Selection,
            _opts: &ResolveOpts,
        ) -> Result<Vec<ResolvedFile>, ResolveError> {
            resolve_files(title, selection).await
        }
    }

    struct SeriesResolver;

    #[async_trait]
    impl Resolver for SeriesResolver {
        async fn resolve(
            &self,
            _url: &str,
            _opts: &ResolveOpts,
        ) -> Result<ResolvedTitle, ResolveError> {
            Ok(series_title())
        }

        async fn resolve_files(
            &self,
            title: &ResolvedTitle,
            selection: &Selection,
            _opts: &ResolveOpts,
        ) -> Result<Vec<ResolvedFile>, ResolveError> {
            resolve_files(title, selection).await
        }
    }

    struct FailingResolver;

    #[async_trait]
    impl Resolver for FailingResolver {
        async fn resolve(
            &self,
            _url: &str,
            _opts: &ResolveOpts,
        ) -> Result<ResolvedTitle, ResolveError> {
            Err(ResolveError::Permanent("сайт изменился".into()))
        }

        async fn resolve_files(
            &self,
            _title: &ResolvedTitle,
            _selection: &Selection,
            _opts: &ResolveOpts,
        ) -> Result<Vec<ResolvedFile>, ResolveError> {
            unreachable!("resolve уже вернул ошибку")
        }
    }

    struct FakeDownloader {
        fail: bool,
    }

    impl FakeDownloader {
        fn ok() -> Self {
            Self { fail: false }
        }

        fn failing() -> Self {
            Self { fail: true }
        }
    }

    #[async_trait]
    impl Downloader for FakeDownloader {
        async fn download(
            &self,
            request: &DownloadRequest,
            progress: &dyn ProgressSink,
        ) -> Result<DownloadOutcome, rezka_downloader::DownloadError> {
            if self.fail {
                return Err(rezka_downloader::DownloadError::Transient(
                    "сеть недоступна".into(),
                ));
            }
            if let Some(parent) = request.target_path.parent() {
                std::fs::create_dir_all(parent).unwrap();
            }
            std::fs::write(&request.target_path, b"0123456789").unwrap();
            progress.report(10, Some(10));
            Ok(DownloadOutcome {
                bytes: 10,
                resumed_from: 0,
                restarted: false,
                etag: Some("etag".into()),
                final_path: None,
            })
        }
    }

    fn voice(id: &str, name: &str) -> ResolvedVoice {
        ResolvedVoice {
            id: rezka_core::VoiceId::new(id),
            name: name.into(),
            director: false,
            camrip: false,
            ads: false,
            is_default: true,
        }
    }

    fn movie_title() -> ResolvedTitle {
        ResolvedTitle {
            url: "https://rezka.ag/films/x".into(),
            item_id: "981".into(),
            kind: TitleKind::Movie,
            title: "Матрица".into(),
            original_title: Some("The Matrix".into()),
            year: Some(1999),
            rating: None,
            imdb_rating: None,
            genres: Vec::new(),
            country: None,
            age: None,
            qualities: Vec::new(),
            poster_url: None,
            description: None,
            voices: vec![voice("3", "Дубляж")],
            seasons: Vec::new(),
        }
    }

    fn series_title() -> ResolvedTitle {
        ResolvedTitle {
            url: "https://rezka.ag/series/x".into(),
            item_id: "28486".into(),
            kind: TitleKind::Series,
            title: "Луис Мигель".into(),
            original_title: None,
            year: Some(2018),
            rating: None,
            imdb_rating: None,
            genres: Vec::new(),
            country: None,
            age: None,
            qualities: Vec::new(),
            poster_url: None,
            description: None,
            voices: vec![voice("3", "LostFilm")],
            seasons: vec![Season {
                number: 1,
                episodes: (1..=2)
                    .map(|number| Episode {
                        season: 1,
                        number,
                        title: None,
                    })
                    .collect(),
            }],
        }
    }

    fn job(title: &ResolvedTitle) -> DownloadJob {
        DownloadJob::new(
            JobId::new(format!("job-{}", uuid::Uuid::new_v4())),
            title.to_title(Source::Rezka),
            rezka_core::VoiceId::new("3"),
            Quality::Q1080,
        )
    }

    fn config(dir: &TempDir) -> RunnerConfig {
        RunnerConfig {
            naming: NamingConfig {
                download_root: Some(dir.path().to_path_buf()),
                create_root_folder: false,
                ..NamingConfig::default()
            },
            max_concurrent_jobs: 2,
            max_concurrent_artifacts: 2,
            progress_interval: Duration::from_millis(50),
            poll_interval: Duration::from_millis(20),
            protocol: StreamProtocol::Auto,
            download_order: DownloadOrder::Video,
        }
    }

    fn store() -> Arc<Mutex<Store>> {
        Arc::new(Mutex::new(Store::open_in_memory().unwrap()))
    }

    fn stored(store: &Arc<Mutex<Store>>, job: &DownloadJob) -> DownloadJob {
        store.lock().unwrap().get_job(&job.id).unwrap().unwrap()
    }

    fn executor(
        store: Arc<Mutex<Store>>,
        resolver: Arc<dyn Resolver>,
        downloader: Arc<dyn Downloader>,
        dir: &TempDir,
    ) -> JobExecutor {
        JobExecutor::new(
            store,
            resolver,
            downloader,
            config(dir),
            EventBus::default(),
        )
    }

    #[tokio::test]
    async fn movie_job_completes_and_writes_file() {
        let dir = TempDir::new().unwrap();
        let store = store();
        let job = job(&movie_title());
        let executor = executor(
            store.clone(),
            Arc::new(MovieResolver::new()),
            Arc::new(FakeDownloader::ok()),
            &dir,
        );

        executor.execute(job.clone()).await.unwrap();

        let stored = stored(&store, &job);
        assert_eq!(stored.status, JobStatus::Completed);
        assert_eq!(stored.artifacts.len(), 1);
        assert_eq!(stored.artifacts[0].status, ArtifactStatus::Completed);
        assert_eq!(stored.artifacts[0].filename, "Матрица_(1999).mp4");
        assert!(stored.artifacts[0].target_path.exists());
        assert_eq!(stored.progress.downloaded_bytes, 10);
        assert_eq!(stored.progress.total_bytes, Some(10));
        assert_eq!(stored.progress.fraction(), Some(1.0));
    }

    /// HLS: ссылка ведёт на плейлист, а файл получает другое расширение.
    struct HlsResolver;

    #[async_trait]
    impl Resolver for HlsResolver {
        async fn resolve(
            &self,
            _url: &str,
            _opts: &ResolveOpts,
        ) -> Result<ResolvedTitle, ResolveError> {
            Ok(movie_title())
        }

        async fn resolve_files(
            &self,
            _title: &ResolvedTitle,
            selection: &Selection,
            _opts: &ResolveOpts,
        ) -> Result<Vec<ResolvedFile>, ResolveError> {
            Ok(vec![ResolvedFile {
                url: "https://cdn.example/movie.mp4:hls:manifest.m3u8".into(),
                quality: Some(selection.quality.clone().unwrap_or(Quality::Q1080)),
                voice_id: selection
                    .voice_id
                    .clone()
                    .unwrap_or_else(|| rezka_core::VoiceId::new("3")),
                episode: None,
                size_bytes: None,
                kind: ArtifactKind::Video,
                subtitle: None,
            }])
        }
    }

    struct RenamingDownloader;

    #[async_trait]
    impl Downloader for RenamingDownloader {
        async fn download(
            &self,
            request: &DownloadRequest,
            progress: &dyn ProgressSink,
        ) -> Result<DownloadOutcome, rezka_downloader::DownloadError> {
            if let Some(parent) = request.target_path.parent() {
                std::fs::create_dir_all(parent).unwrap();
            }
            // fMP4: движок пишет `.mp4` вместо запланированного `.ts`.
            let target = request.target_path.with_extension("mp4");
            std::fs::write(&target, b"0123456789abcdef").unwrap();
            progress.report(16, Some(16));
            Ok(DownloadOutcome {
                bytes: 16,
                resumed_from: 0,
                restarted: false,
                etag: None,
                final_path: Some(target),
            })
        }
    }

    /// Падает `left` раз временной ошибкой, потом скачивает файл.
    struct FlakyDownloader {
        left: AtomicUsize,
    }

    #[async_trait]
    impl Downloader for FlakyDownloader {
        async fn download(
            &self,
            request: &DownloadRequest,
            progress: &dyn ProgressSink,
        ) -> Result<DownloadOutcome, rezka_downloader::DownloadError> {
            if self.left.load(Ordering::SeqCst) > 0 {
                self.left.fetch_sub(1, Ordering::SeqCst);
                return Err(rezka_downloader::DownloadError::Transient(
                    "сеть отвалилась".into(),
                ));
            }
            std::fs::write(&request.target_path, b"0123456789").unwrap();
            progress.report(10, Some(10));
            Ok(DownloadOutcome {
                bytes: 10,
                resumed_from: 0,
                restarted: false,
                etag: None,
                final_path: None,
            })
        }
    }

    #[tokio::test]
    async fn transient_failures_are_retried_with_backoff() {
        let dir = TempDir::new().unwrap();
        let store = store();
        let job = job(&movie_title());
        let executor = executor(
            store.clone(),
            Arc::new(MovieResolver::new()),
            Arc::new(FlakyDownloader {
                left: AtomicUsize::new(3),
            }),
            &dir,
        );

        executor.execute(job.clone()).await.unwrap();

        let stored = stored(&store, &job);
        assert_eq!(
            stored.status,
            JobStatus::Completed,
            "серия временных сбоев не должна валить задачу"
        );
        assert_eq!(stored.artifacts[0].status, ArtifactStatus::Completed);
    }

    #[tokio::test]
    async fn hls_final_path_updates_artifact_name() {
        let dir = TempDir::new().unwrap();
        let store = store();
        let job = job(&movie_title());
        let executor = executor(
            store.clone(),
            Arc::new(HlsResolver),
            Arc::new(RenamingDownloader),
            &dir,
        );

        executor.execute(job.clone()).await.unwrap();

        let stored = stored(&store, &job);
        let artifact = &stored.artifacts[0];
        assert_eq!(
            artifact.filename, "Матрица_(1999).mp4",
            "имя должно следовать за final_path"
        );
        assert_eq!(
            artifact
                .target_path
                .extension()
                .and_then(|ext| ext.to_str()),
            Some("mp4")
        );
        assert!(artifact.target_path.exists(), "файл записан по новому пути");
        assert_eq!(artifact.size_bytes, Some(16));
    }

    #[tokio::test]
    async fn events_are_published_after_persist() {
        let dir = TempDir::new().unwrap();
        let store = store();
        let bus = EventBus::new();
        let mut rx = bus.sender().subscribe();
        let executor = JobExecutor::new(
            store.clone(),
            Arc::new(MovieResolver::new()),
            Arc::new(FakeDownloader::ok()),
            config(&dir),
            bus,
        );

        executor.execute(job(&movie_title())).await.unwrap();

        let mut events = Vec::new();
        while let Ok(event) = rx.try_recv() {
            events.push(event);
        }
        assert!(
            events
                .iter()
                .any(|event| event.event == "artifact.completed"),
            "нет artifact.completed: {events:?}"
        );
        let last_status = events
            .iter()
            .rfind(|event| event.event == "job.status")
            .expect("нет job.status");
        assert_eq!(last_status.data["to"], "completed");
    }

    #[tokio::test]
    async fn series_range_creates_one_artifact_per_episode() {
        let dir = TempDir::new().unwrap();
        let store = store();
        let mut job = job(&series_title());
        job.episode_range = Some(
            EpisodeRange::new(
                EpisodeRef::new(1, 1),
                RangeEnd::Exact(EpisodeRef::new(1, 2)),
            )
            .unwrap(),
        );
        let executor = executor(
            store.clone(),
            Arc::new(SeriesResolver),
            Arc::new(FakeDownloader::ok()),
            &dir,
        );

        executor.execute(job.clone()).await.unwrap();

        let stored = stored(&store, &job);
        assert_eq!(stored.status, JobStatus::Completed);
        assert_eq!(stored.artifacts.len(), 2);
        let names: Vec<_> = stored
            .artifacts
            .iter()
            .map(|artifact| artifact.filename.as_str())
            .collect();
        assert!(names.contains(&"Луис_Мигель_S01E01.mp4"));
        assert!(names.contains(&"Луис_Мигель_S01E02.mp4"));
        assert!(
            stored
                .artifacts
                .iter()
                .all(|artifact| artifact.status == ArtifactStatus::Completed
                    && artifact.target_path.exists())
        );
        assert_eq!(stored.progress.downloaded_bytes, 20);
        assert_eq!(stored.progress.total_bytes, Some(20));
    }

    #[tokio::test]
    async fn resolver_failure_marks_job_failed() {
        let dir = TempDir::new().unwrap();
        let store = store();
        let job = job(&movie_title());
        let executor = executor(
            store.clone(),
            Arc::new(FailingResolver),
            Arc::new(FakeDownloader::ok()),
            &dir,
        );

        let error = executor.execute(job.clone()).await.unwrap_err();
        assert_eq!(error.code, "resolver_permanent");
        assert!(!error.retryable);

        let stored = stored(&store, &job);
        assert_eq!(stored.status, JobStatus::Failed);
        let stored_error = stored.error.unwrap();
        assert_eq!(stored_error.code, "resolver_permanent");
        assert_eq!(stored_error.category, ErrorCategory::Permanent);
    }

    #[tokio::test]
    async fn download_failure_marks_artifact_and_job_failed() {
        let dir = TempDir::new().unwrap();
        let store = store();
        let job = job(&movie_title());
        let executor = executor(
            store.clone(),
            Arc::new(MovieResolver::new()),
            Arc::new(FakeDownloader::failing()),
            &dir,
        );

        let error = executor.execute(job.clone()).await.unwrap_err();
        assert_eq!(error.code, "download_transient");
        assert!(error.retryable);

        let stored = stored(&store, &job);
        assert_eq!(stored.status, JobStatus::Failed);
        assert_eq!(stored.artifacts[0].status, ArtifactStatus::Failed);
    }

    #[tokio::test]
    async fn ready_job_with_artifacts_skips_resolve() {
        let dir = TempDir::new().unwrap();
        let store = store();
        let mut job = job(&movie_title());
        let resolver = Arc::new(MovieResolver::new());
        let mut artifact =
            FileArtifact::new(ArtifactId::new("a1"), job.id.clone(), ArtifactKind::Video);
        artifact.filename = "movie.mp4".into();
        artifact.target_path = dir.path().join("movie.mp4");
        artifact.source_url = Some("https://cdn.example/movie.mp4".into());
        artifact.size_bytes = Some(10);
        artifact.transition(ArtifactStatus::ResolvingUrl).unwrap();
        artifact.transition(ArtifactStatus::Queued).unwrap();
        job.artifacts = vec![artifact];
        job.status = JobStatus::Ready;
        job.progress = JobProgress::default();

        let executor = executor(
            store.clone(),
            resolver.clone(),
            Arc::new(FakeDownloader::ok()),
            &dir,
        );
        executor.execute(job.clone()).await.unwrap();

        let stored = stored(&store, &job);
        assert_eq!(stored.status, JobStatus::Completed);
        assert_eq!(stored.artifacts[0].status, ArtifactStatus::Completed);
        assert_eq!(resolver.calls.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn runner_picks_pending_job_and_stops() {
        let dir = TempDir::new().unwrap();
        let store = store();
        let job = job(&movie_title());
        store.lock().unwrap().save_job(&job).unwrap();

        let notify = Arc::new(Notify::new());
        let runner = DownloadRunner::new(
            store.clone(),
            Arc::new(MovieResolver::new()),
            Arc::new(FakeDownloader::ok()),
            config(&dir),
            notify.clone(),
            JobControl::new(),
            EventBus::default(),
        );
        let (tx, rx) = watch::channel(false);
        let handle = tokio::spawn(runner.run(rx));

        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            let status = stored(&store, &job).status;
            if status == JobStatus::Completed {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "задача не завершилась вовремя: {status:?}"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }

        tx.send(true).unwrap();
        handle.await.unwrap();
        assert_eq!(stored(&store, &job).status, JobStatus::Completed);
    }

    #[tokio::test]
    async fn recovered_job_resumes_without_second_resolve() {
        let dir = TempDir::new().unwrap();
        let store = store();
        let mut job = job(&movie_title());
        let mut artifact =
            FileArtifact::new(ArtifactId::new("a1"), job.id.clone(), ArtifactKind::Video);
        artifact.filename = "movie.mp4".into();
        artifact.target_path = dir.path().join("movie.mp4");
        artifact.source_url = Some("https://cdn.example/movie.mp4".into());
        artifact.transition(ArtifactStatus::ResolvingUrl).unwrap();
        artifact.transition(ArtifactStatus::Queued).unwrap();
        artifact.transition(ArtifactStatus::Downloading).unwrap();
        job.artifacts = vec![artifact];
        job.status = JobStatus::Downloading;
        store.lock().unwrap().save_job(&job).unwrap();

        {
            let store = store.lock().unwrap();
            let report = store.recover(rezka_core::RecoveryPolicy::Resume).unwrap();
            assert_eq!(report.resumed, 1);
        }

        let resolver = Arc::new(MovieResolver::new());
        let executor = executor(
            store.clone(),
            resolver.clone(),
            Arc::new(FakeDownloader::ok()),
            &dir,
        );
        let recovered = stored(&store, &job);
        assert_eq!(recovered.status, JobStatus::Ready);
        assert_eq!(recovered.artifacts[0].status, ArtifactStatus::Queued);

        executor.execute(recovered).await.unwrap();

        let stored = stored(&store, &job);
        assert_eq!(stored.status, JobStatus::Completed);
        assert_eq!(stored.artifacts[0].status, ArtifactStatus::Completed);
        assert!(stored.artifacts[0].target_path.exists());
        assert_eq!(resolver.calls.load(Ordering::SeqCst), 0, "resolve не нужен");
    }

    #[tokio::test]
    async fn add_through_handler_wakes_runner() {
        use rezka_ipc::{Handler, Request};
        use serde_json::json;
        use tokio::sync::Notify;

        let dir = TempDir::new().unwrap();
        let store = store();
        let resolver = Arc::new(MovieResolver::new());
        let notify = Arc::new(Notify::new());
        let handler = super::super::handler::DaemonHandler::with_shared(
            store.clone(),
            resolver.clone(),
            notify.clone(),
        );
        let runner = DownloadRunner::new(
            store.clone(),
            resolver,
            Arc::new(FakeDownloader::ok()),
            config(&dir),
            notify,
            JobControl::new(),
            EventBus::default(),
        );
        let (tx, rx) = watch::channel(false);
        let handle = tokio::spawn(runner.run(rx));

        let response = handler
            .handle(Request::new(
                "r1",
                "add",
                json!({ "url": "https://rezka.ag/films/x" }),
            ))
            .await;
        assert!(response.ok, "add: {:?}", response.error);
        let id = JobId::new(response.result.unwrap()["job"]["id"].as_str().unwrap());

        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            let status = store.lock().unwrap().get_job(&id).unwrap().unwrap().status;
            if status == JobStatus::Completed {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "задача не завершилась вовремя: {status:?}"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }

        tx.send(true).unwrap();
        handle.await.unwrap();
    }

    struct QualityResolver {
        qualities: Vec<(EpisodeRef, Vec<Quality>)>,
    }

    impl QualityResolver {
        fn new(qualities: Vec<(EpisodeRef, Vec<Quality>)>) -> Self {
            Self { qualities }
        }
    }

    #[async_trait]
    impl Resolver for QualityResolver {
        async fn resolve(
            &self,
            _url: &str,
            _opts: &ResolveOpts,
        ) -> Result<ResolvedTitle, ResolveError> {
            Ok(series_title())
        }

        async fn resolve_files(
            &self,
            _title: &ResolvedTitle,
            selection: &Selection,
            _opts: &ResolveOpts,
        ) -> Result<Vec<ResolvedFile>, ResolveError> {
            let episode = selection
                .range
                .map(|range| range.from)
                .unwrap_or(EpisodeRef::new(1, 1));
            let available = self
                .qualities
                .iter()
                .find(|(candidate, _)| *candidate == episode)
                .map(|(_, qualities)| qualities.clone())
                .unwrap_or_default();
            let quality = match &selection.quality {
                Some(wanted) if available.contains(wanted) => wanted.clone(),
                Some(wanted) => {
                    return Err(ResolveError::NoMatch(format!(
                        "качество {} не найдено",
                        wanted.label()
                    )));
                }
                None => available
                    .iter()
                    .max_by_key(|quality| quality.rank())
                    .cloned()
                    .ok_or_else(|| ResolveError::NoMatch("нет качества".into()))?,
            };
            Ok(vec![ResolvedFile {
                url: format!(
                    "https://cdn.example/s{:02}e{:02}.mp4",
                    episode.season, episode.episode
                ),
                quality: Some(quality),
                voice_id: selection
                    .voice_id
                    .clone()
                    .unwrap_or_else(|| rezka_core::VoiceId::new("3")),
                episode: Some(episode),
                size_bytes: None,
                kind: ArtifactKind::Video,
                subtitle: None,
            }])
        }
    }

    struct SelectiveDownloader {
        fail_fragments: Vec<&'static str>,
    }

    #[async_trait]
    impl Downloader for SelectiveDownloader {
        async fn download(
            &self,
            request: &DownloadRequest,
            progress: &dyn ProgressSink,
        ) -> Result<DownloadOutcome, rezka_downloader::DownloadError> {
            if self
                .fail_fragments
                .iter()
                .any(|fragment| request.url.contains(fragment))
            {
                return Err(rezka_downloader::DownloadError::Transient(
                    "сеть недоступна".into(),
                ));
            }
            if let Some(parent) = request.target_path.parent() {
                std::fs::create_dir_all(parent).unwrap();
            }
            std::fs::write(&request.target_path, b"0123456789").unwrap();
            progress.report(10, Some(10));
            Ok(DownloadOutcome {
                bytes: 10,
                resumed_from: 0,
                restarted: false,
                etag: Some("etag".into()),
                final_path: None,
            })
        }
    }

    struct RetryResolver {
        calls: AtomicUsize,
    }

    #[async_trait]
    impl Resolver for RetryResolver {
        async fn resolve(
            &self,
            _url: &str,
            _opts: &ResolveOpts,
        ) -> Result<ResolvedTitle, ResolveError> {
            Ok(series_title())
        }

        async fn resolve_files(
            &self,
            _title: &ResolvedTitle,
            selection: &Selection,
            _opts: &ResolveOpts,
        ) -> Result<Vec<ResolvedFile>, ResolveError> {
            let call = self.calls.fetch_add(1, Ordering::SeqCst);
            let host = if call == 0 { "bad" } else { "good" };
            Ok(vec![ResolvedFile {
                url: format!("https://cdn.example/{host}.mp4"),
                quality: Some(Quality::Q1080),
                voice_id: rezka_core::VoiceId::new("3"),
                episode: selection.range.map(|range| range.from),
                size_bytes: None,
                kind: ArtifactKind::Video,
                subtitle: None,
            }])
        }
    }

    fn exact_range() -> EpisodeRange {
        EpisodeRange::new(
            EpisodeRef::new(1, 1),
            RangeEnd::Exact(EpisodeRef::new(1, 1)),
        )
        .unwrap()
    }

    fn two_episode_range() -> EpisodeRange {
        EpisodeRange::new(
            EpisodeRef::new(1, 1),
            RangeEnd::Exact(EpisodeRef::new(1, 2)),
        )
        .unwrap()
    }

    fn policy_series_job(range: EpisodeRange, policy: FailurePolicy) -> DownloadJob {
        let mut job = job(&series_title());
        job.episode_range = Some(range);
        job.failure_policy = policy;
        job.selected_quality = Quality::Q1080;
        job
    }

    fn stored_events(store: &Arc<Mutex<Store>>) -> Vec<DomainEvent> {
        store
            .lock()
            .unwrap()
            .load_events_after(0)
            .unwrap()
            .into_iter()
            .map(|stored| stored.event)
            .collect()
    }

    #[tokio::test]
    async fn missing_quality_downgrades_and_emits_event() {
        let dir = TempDir::new().unwrap();
        let store = store();
        let policy = FailurePolicy {
            on_missing_quality: MissingQualityAction::Downgrade,
            ..FailurePolicy::default()
        };
        let job = policy_series_job(exact_range(), policy);
        let resolver = Arc::new(QualityResolver::new(vec![(
            EpisodeRef::new(1, 1),
            vec![Quality::Q720],
        )]));
        let executor = executor(
            store.clone(),
            resolver,
            Arc::new(FakeDownloader::ok()),
            &dir,
        );

        executor.execute(job.clone()).await.unwrap();

        let stored = stored(&store, &job);
        assert_eq!(stored.status, JobStatus::Completed);
        assert_eq!(stored.artifacts.len(), 1);
        assert_eq!(stored.artifacts[0].declared_quality, Some(Quality::Q720));
        assert_eq!(stored.progress.skipped_files, 0);
        assert!(stored_events(&store).iter().any(|event| matches!(
            event,
            DomainEvent::QualityDowngraded { from, to, .. }
                if *from == Quality::Q1080 && *to == Quality::Q720
        )));
    }

    #[tokio::test]
    async fn missing_quality_skips_only_affected_episode() {
        let dir = TempDir::new().unwrap();
        let store = store();
        let policy = FailurePolicy {
            on_missing_quality: MissingQualityAction::SkipEpisode,
            ..FailurePolicy::default()
        };
        let job = policy_series_job(two_episode_range(), policy);
        let resolver = Arc::new(QualityResolver::new(vec![
            (EpisodeRef::new(1, 1), vec![Quality::Q1080]),
            (EpisodeRef::new(1, 2), vec![Quality::Q720]),
        ]));
        let executor = executor(
            store.clone(),
            resolver,
            Arc::new(FakeDownloader::ok()),
            &dir,
        );

        executor.execute(job.clone()).await.unwrap();

        let stored = stored(&store, &job);
        assert_eq!(stored.status, JobStatus::Completed);
        assert_eq!(stored.artifacts.len(), 1);
        assert_eq!(stored.artifacts[0].episode, Some(1));
        assert_eq!(stored.progress.skipped_files, 1);
        assert!(stored_events(&store).iter().any(|event| matches!(
            event,
            DomainEvent::EpisodeSkipped { season, episode, .. }
                if *season == 1 && *episode == 2
        )));
    }

    #[tokio::test]
    async fn all_episodes_skipped_completes_without_downloads() {
        let dir = TempDir::new().unwrap();
        let store = store();
        let policy = FailurePolicy {
            on_missing_quality: MissingQualityAction::SkipEpisode,
            ..FailurePolicy::default()
        };
        let job = policy_series_job(two_episode_range(), policy);
        let resolver = Arc::new(QualityResolver::new(vec![
            (EpisodeRef::new(1, 1), vec![Quality::Q720]),
            (EpisodeRef::new(1, 2), vec![Quality::Q720]),
        ]));
        let executor = executor(
            store.clone(),
            resolver,
            Arc::new(FakeDownloader::ok()),
            &dir,
        );

        executor.execute(job.clone()).await.unwrap();

        let stored = stored(&store, &job);
        assert_eq!(stored.status, JobStatus::Completed);
        assert!(stored.artifacts.is_empty());
        assert_eq!(stored.progress.skipped_files, 2);
        assert_eq!(stored.progress.fraction(), None);
    }

    #[tokio::test]
    async fn missing_quality_can_fail_job() {
        let dir = TempDir::new().unwrap();
        let store = store();
        let policy = FailurePolicy {
            on_missing_quality: MissingQualityAction::FailJob,
            ..FailurePolicy::default()
        };
        let job = policy_series_job(exact_range(), policy);
        let resolver = Arc::new(QualityResolver::new(vec![(
            EpisodeRef::new(1, 1),
            vec![Quality::Q720],
        )]));
        let executor = executor(
            store.clone(),
            resolver,
            Arc::new(FakeDownloader::ok()),
            &dir,
        );

        let error = executor.execute(job.clone()).await.unwrap_err();
        assert_eq!(error.code, "quality_missing");
        assert_eq!(stored(&store, &job).status, JobStatus::Failed);
    }

    #[test]
    fn progress_estimates_total_until_all_sizes_known() {
        let mut job = job(&series_title());
        let mut first =
            FileArtifact::new(ArtifactId::new("a1"), job.id.clone(), ArtifactKind::Video);
        first.size_bytes = Some(1000);
        first.downloaded_bytes = 500;
        let mut second =
            FileArtifact::new(ArtifactId::new("a2"), job.id.clone(), ArtifactKind::Video);
        second.downloaded_bytes = 100;
        job.artifacts = vec![first, second];
        recompute_progress(&mut job);
        assert_eq!(job.progress.total_bytes, None);
        assert_eq!(job.progress.estimated_total_bytes, Some(2000));
        assert_eq!(job.progress_fraction(), Some(0.25));

        job.artifacts[1].size_bytes = Some(3000);
        recompute_progress(&mut job);
        assert_eq!(job.progress.total_bytes, Some(4000));
        assert_eq!(job.progress.estimated_total_bytes, Some(4000));
    }

    #[test]
    fn skipped_artifact_removes_partial_files() {
        let dir = TempDir::new().unwrap();
        let target = dir.path().join("Серия.mp4");
        let part = dir.path().join("Серия.mp4.part");
        let meta = dir.path().join("Серия.mp4.part.meta.json");
        let hls = dir.path().join("Серия.mp4.part.hls.json");
        for path in [&part, &meta, &hls] {
            std::fs::write(path, b"x").unwrap();
        }
        assert!(remove_partial_files(&target) >= 3);
        assert!(!part.exists());
        assert!(!meta.exists());
        assert!(!hls.exists());
        assert!(remove_partial_files(&target) == 0);
    }

    #[tokio::test]
    async fn episode_download_failure_is_skipped_by_policy() {
        let dir = TempDir::new().unwrap();
        let store = store();
        let job = policy_series_job(two_episode_range(), FailurePolicy::default());
        let resolver = Arc::new(QualityResolver::new(vec![
            (EpisodeRef::new(1, 1), vec![Quality::Q1080]),
            (EpisodeRef::new(1, 2), vec![Quality::Q1080]),
        ]));
        let downloader = Arc::new(SelectiveDownloader {
            fail_fragments: vec!["s01e02"],
        });
        let executor = executor(store.clone(), resolver, downloader, &dir);

        // Пропуск серии — не «успех»: задача обязана завершиться ошибкой,
        // иначе «Завершено» врёт, а `retry` недоступен.
        let error = executor.execute(job.clone()).await.unwrap_err();
        assert_eq!(error.code, "episodes_incomplete");
        assert!(error.message.contains("S01E02"), "{}", error.message);

        let stored = stored(&store, &job);
        assert_eq!(stored.status, JobStatus::Failed);
        assert_eq!(stored.artifacts[0].status, ArtifactStatus::Completed);
        assert_eq!(stored.artifacts[1].status, ArtifactStatus::Skipped);
        assert_eq!(stored.progress.skipped_files, 1);
        assert_eq!(stored.progress.fraction(), Some(1.0));
        assert!(stored_events(&store).iter().any(|event| matches!(
            event,
            DomainEvent::EpisodeSkipped { season, episode, .. }
                if *season == 1 && *episode == 2
        )));
    }

    #[tokio::test]
    async fn episode_download_failure_can_fail_job() {
        let dir = TempDir::new().unwrap();
        let store = store();
        let policy = FailurePolicy {
            on_episode_fail: EpisodeFailAction::FailJob,
            ..FailurePolicy::default()
        };
        let job = policy_series_job(two_episode_range(), policy);
        let resolver = Arc::new(QualityResolver::new(vec![
            (EpisodeRef::new(1, 1), vec![Quality::Q1080]),
            (EpisodeRef::new(1, 2), vec![Quality::Q1080]),
        ]));
        let downloader = Arc::new(SelectiveDownloader {
            fail_fragments: vec!["s01e02"],
        });
        let executor = executor(store.clone(), resolver, downloader, &dir);

        let error = executor.execute(job.clone()).await.unwrap_err();
        assert_eq!(error.code, "download_transient");
        let stored = stored(&store, &job);
        assert_eq!(stored.status, JobStatus::Failed);
        assert_eq!(stored.artifacts[1].status, ArtifactStatus::Failed);
    }

    #[tokio::test]
    async fn episode_failure_retries_with_fresh_url() {
        let dir = TempDir::new().unwrap();
        let store = store();
        let policy = FailurePolicy {
            on_episode_fail: EpisodeFailAction::Retry,
            ..FailurePolicy::default()
        };
        let job = policy_series_job(exact_range(), policy);
        let resolver = Arc::new(RetryResolver {
            calls: AtomicUsize::new(0),
        });
        let downloader = Arc::new(SelectiveDownloader {
            fail_fragments: vec!["bad"],
        });
        let executor = executor(store.clone(), resolver.clone(), downloader, &dir);

        executor.execute(job.clone()).await.unwrap();

        let stored = stored(&store, &job);
        assert_eq!(stored.status, JobStatus::Completed);
        assert_eq!(stored.artifacts[0].status, ArtifactStatus::Completed);
        assert_eq!(resolver.calls.load(Ordering::SeqCst), 2);
        assert!(
            stored.artifacts[0]
                .source_url
                .as_deref()
                .unwrap()
                .contains("good")
        );
    }

    struct SlowDownloader;

    #[async_trait]
    impl Downloader for SlowDownloader {
        async fn download(
            &self,
            request: &DownloadRequest,
            progress: &dyn ProgressSink,
        ) -> Result<DownloadOutcome, rezka_downloader::DownloadError> {
            progress.report(1, Some(100));
            let _ = request;
            tokio::time::sleep(Duration::from_secs(30)).await;
            Ok(DownloadOutcome {
                bytes: 100,
                resumed_from: 0,
                restarted: false,
                etag: None,
                final_path: None,
            })
        }
    }

    #[tokio::test]
    async fn pause_stops_active_download_and_keeps_status() {
        use rezka_ipc::{Handler, Request};

        let dir = TempDir::new().unwrap();
        let store = store();
        let job = job(&movie_title());
        store.lock().unwrap().save_job(&job).unwrap();

        let control = JobControl::new();
        let notify = Arc::new(Notify::new());
        let handler = Arc::new(super::super::handler::DaemonHandler::with_control(
            store.clone(),
            Arc::new(MovieResolver::new()),
            notify.clone(),
            rezka_core::FailurePolicy::default(),
            control.clone(),
        ));
        let runner = DownloadRunner::new(
            store.clone(),
            Arc::new(MovieResolver::new()),
            Arc::new(SlowDownloader),
            config(&dir),
            notify,
            control,
            EventBus::default(),
        );

        let (tx, rx) = watch::channel(false);
        let handle = tokio::spawn(runner.run(rx));

        let deadline = Instant::now() + Duration::from_secs(5);
        while stored(&store, &job).status != JobStatus::Downloading {
            assert!(Instant::now() < deadline, "задача не начала скачивание");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }

        let response = handler
            .handle(Request::new(
                "r1",
                "pause",
                serde_json::json!({ "id": job.id.as_str() }),
            ))
            .await;
        assert!(response.ok, "ошибка pause: {:?}", response.error);

        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(stored(&store, &job).status, JobStatus::Paused);

        let _ = tx.send(true);
        handle.await.unwrap();
    }

    struct ConcurrencyDownloader {
        current: Arc<AtomicUsize>,
        max: Arc<AtomicUsize>,
    }

    #[async_trait]
    impl Downloader for ConcurrencyDownloader {
        async fn download(
            &self,
            request: &DownloadRequest,
            progress: &dyn ProgressSink,
        ) -> Result<DownloadOutcome, rezka_downloader::DownloadError> {
            let now = self.current.fetch_add(1, Ordering::SeqCst) + 1;
            self.max.fetch_max(now, Ordering::SeqCst);
            tokio::time::sleep(Duration::from_millis(50)).await;
            self.current.fetch_sub(1, Ordering::SeqCst);
            if let Some(parent) = request.target_path.parent() {
                std::fs::create_dir_all(parent).unwrap();
            }
            std::fs::write(&request.target_path, b"0123456789").unwrap();
            progress.report(10, Some(10));
            Ok(DownloadOutcome {
                bytes: 10,
                resumed_from: 0,
                restarted: false,
                etag: Some("etag".into()),
                final_path: None,
            })
        }
    }

    #[tokio::test]
    async fn series_downloads_episodes_in_parallel_up_to_limit() {
        let dir = TempDir::new().unwrap();
        let store = store();
        let job = policy_series_job(two_episode_range(), FailurePolicy::default());
        let max = Arc::new(AtomicUsize::new(0));
        let downloader = Arc::new(ConcurrencyDownloader {
            current: Arc::new(AtomicUsize::new(0)),
            max: max.clone(),
        });
        let executor = executor(store.clone(), Arc::new(SeriesResolver), downloader, &dir);

        executor.execute(job.clone()).await.unwrap();

        let stored = stored(&store, &job);
        assert_eq!(stored.status, JobStatus::Completed);
        assert_eq!(stored.artifacts.len(), 2);
        assert_eq!(max.load(Ordering::SeqCst), 2);
    }

    struct SubtitleResolver {
        langs: Vec<(&'static str, &'static str)>,
    }

    impl SubtitleResolver {
        fn new(langs: Vec<(&'static str, &'static str)>) -> Self {
            Self { langs }
        }
    }

    #[async_trait]
    impl Resolver for SubtitleResolver {
        async fn resolve(
            &self,
            _url: &str,
            _opts: &ResolveOpts,
        ) -> Result<ResolvedTitle, ResolveError> {
            Ok(movie_title())
        }

        async fn resolve_files(
            &self,
            _title: &ResolvedTitle,
            selection: &Selection,
            _opts: &ResolveOpts,
        ) -> Result<Vec<ResolvedFile>, ResolveError> {
            let quality = selection.quality.clone().unwrap_or(Quality::Q1080);
            let mut files = vec![ResolvedFile {
                url: "https://cdn.example/movie.mp4".into(),
                quality: Some(quality.clone()),
                voice_id: rezka_core::VoiceId::new("3"),
                episode: None,
                size_bytes: None,
                kind: ArtifactKind::Video,
                subtitle: None,
            }];
            if selection.subtitles != SubtitleSelection::None {
                for (lang, code) in &self.langs {
                    if selection.subtitles.wants(&ResolvedSubtitle {
                        url: "https://cdn.example/x.vtt".into(),
                        lang: (*lang).to_string(),
                        code: (*code).to_string(),
                        is_default: false,
                    }) {
                        files.push(ResolvedFile {
                            url: format!("https://cdn.example/subs/{code}.vtt"),
                            quality: None,
                            voice_id: rezka_core::VoiceId::new("3"),
                            episode: None,
                            size_bytes: None,
                            kind: ArtifactKind::Subtitle,
                            subtitle: Some(ResolvedSubtitle {
                                url: format!("https://cdn.example/subs/{code}.vtt"),
                                lang: (*lang).to_string(),
                                code: (*code).to_string(),
                                is_default: false,
                            }),
                        });
                    }
                }
            }
            Ok(files)
        }
    }

    #[tokio::test]
    async fn resolves_subtitles_as_separate_artifacts() {
        let dir = TempDir::new().unwrap();
        let store = store();
        let mut job = job(&movie_title());
        job.download_subtitles = true;
        let resolver = Arc::new(SubtitleResolver::new(vec![
            ("Русский", "ru"),
            ("English", "en"),
        ]));
        let executor = executor(
            store.clone(),
            resolver,
            Arc::new(FakeDownloader::ok()),
            &dir,
        );

        executor.execute(job.clone()).await.unwrap();

        let stored = stored(&store, &job);
        assert_eq!(stored.status, JobStatus::Completed);
        assert_eq!(stored.artifacts.len(), 3);
        let subtitles: Vec<_> = stored
            .artifacts
            .iter()
            .filter(|artifact| artifact.kind == ArtifactKind::Subtitle)
            .collect();
        assert_eq!(subtitles.len(), 2);
        assert_eq!(subtitles[0].language.as_deref(), Some("ru"));
        assert_eq!(subtitles[0].filename, "Матрица_(1999).ru.vtt");
        assert_eq!(subtitles[1].filename, "Матрица_(1999).en.vtt");
        assert!(
            subtitles
                .iter()
                .all(|artifact| artifact.status == ArtifactStatus::Completed)
        );
    }

    #[tokio::test]
    async fn subtitle_language_filter_limits_artifacts() {
        let dir = TempDir::new().unwrap();
        let store = store();
        let mut job = job(&movie_title());
        job.download_subtitles = true;
        job.subtitle_langs = vec!["en".into()];
        let resolver = Arc::new(SubtitleResolver::new(vec![
            ("Русский", "ru"),
            ("English", "en"),
        ]));
        let executor = executor(
            store.clone(),
            resolver,
            Arc::new(FakeDownloader::ok()),
            &dir,
        );

        executor.execute(job.clone()).await.unwrap();

        let stored = stored(&store, &job);
        let subtitles: Vec<_> = stored
            .artifacts
            .iter()
            .filter(|artifact| artifact.kind == ArtifactKind::Subtitle)
            .collect();
        assert_eq!(subtitles.len(), 1);
        assert_eq!(subtitles[0].language.as_deref(), Some("en"));
    }

    #[tokio::test]
    async fn failed_subtitle_is_skipped_by_default_policy() {
        let dir = TempDir::new().unwrap();
        let store = store();
        let mut job = job(&movie_title());
        job.status = JobStatus::Ready;
        let mut video = FileArtifact::new(
            ArtifactId::new("video"),
            job.id.clone(),
            ArtifactKind::Video,
        );
        video.filename = "movie.mp4".into();
        video.target_path = dir.path().join("movie.mp4");
        video.transition(ArtifactStatus::ResolvingUrl).unwrap();
        video.transition(ArtifactStatus::Queued).unwrap();
        video.transition(ArtifactStatus::Downloading).unwrap();
        video.transition(ArtifactStatus::Verifying).unwrap();
        video.transition(ArtifactStatus::Completed).unwrap();
        let mut subtitle = FileArtifact::new(
            ArtifactId::new("sub"),
            job.id.clone(),
            ArtifactKind::Subtitle,
        );
        subtitle.filename = "movie.ru.vtt".into();
        subtitle.target_path = dir.path().join("movie.ru.vtt");
        subtitle.language = Some("ru".into());
        subtitle.transition(ArtifactStatus::ResolvingUrl).unwrap();
        subtitle.transition(ArtifactStatus::Queued).unwrap();
        subtitle.transition(ArtifactStatus::Downloading).unwrap();
        subtitle.transition(ArtifactStatus::Failed).unwrap();
        job.artifacts = vec![video, subtitle];
        let executor = executor(
            store.clone(),
            Arc::new(MovieResolver::new()),
            Arc::new(FakeDownloader::failing()),
            &dir,
        );

        executor.execute(job.clone()).await.unwrap();

        let stored = stored(&store, &job);
        assert_eq!(stored.status, JobStatus::Completed);
        assert_eq!(stored.artifacts[1].status, ArtifactStatus::Skipped);
        assert!(
            stored_events(&store)
                .iter()
                .any(|event| matches!(event, DomainEvent::SubtitleSkipped { .. }))
        );
    }

    #[tokio::test]
    async fn subtitle_failure_can_fail_job() {
        let dir = TempDir::new().unwrap();
        let store = store();
        let policy = FailurePolicy {
            on_subtitle_fail: SubFailAction::FailJob,
            ..FailurePolicy::default()
        };
        let mut job = job(&movie_title());
        job.download_subtitles = true;
        job.failure_policy = policy;
        let resolver = Arc::new(SubtitleResolver::new(vec![("English", "en")]));
        let executor = executor(
            store.clone(),
            resolver,
            Arc::new(SelectiveDownloader {
                fail_fragments: vec![".vtt"],
            }),
            &dir,
        );

        let error = executor.execute(job.clone()).await.unwrap_err();
        assert_eq!(error.code, "download_transient");
        assert_eq!(stored(&store, &job).status, JobStatus::Failed);
    }

    #[tokio::test]
    async fn missing_subtitles_skip_episode_policy() {
        let dir = TempDir::new().unwrap();
        let store = store();
        let policy = FailurePolicy {
            on_missing_subtitles: MissingSubsAction::SkipEpisode,
            ..FailurePolicy::default()
        };
        let mut job = policy_series_job(exact_range(), policy);
        job.download_subtitles = true;
        let executor = executor(
            store.clone(),
            Arc::new(QualityResolver::new(vec![(
                EpisodeRef::new(1, 1),
                vec![Quality::Q1080],
            )])),
            Arc::new(FakeDownloader::ok()),
            &dir,
        );

        executor.execute(job.clone()).await.unwrap();

        let stored = stored(&store, &job);
        assert_eq!(stored.status, JobStatus::Completed);
        assert!(stored.artifacts.is_empty());
        assert!(stored_events(&store).iter().any(|event| matches!(
            event,
            DomainEvent::EpisodeSkipped { reason, .. } if reason.contains("субтитр")
        )));
    }
}

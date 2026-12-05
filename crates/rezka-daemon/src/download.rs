//! Фоновый загрузчик демона: планировщик, исполнитель задач и прогресс.
//!
//! Планировщик подхватывает задачи в статусах [`JobStatus::Pending`] и
//! [`JobStatus::Ready`], запускает их с учётом `max_concurrent_downloads` и
//! аккуратно останавливается по shutdown. Исполнитель разрешает ссылки,
//! создаёт артефакты и качает файлы через [`Downloader`].
//!
//! См. ADR-0015, SPEC 005 и SPEC 006.

use std::collections::HashSet;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use rezka_core::{
    ArtifactId, ArtifactKind, ArtifactStatus, Config, DomainEvent, DownloadJob, ErrorCategory,
    FileArtifact, JobError, JobId, JobStatus, NamingConfig, NamingError, Store, StoreError,
    download_root, plan_path,
};
use rezka_downloader::{DownloadOutcome, DownloadRequest, Downloader, ProgressSink};
use rezka_resolver::{ResolveError, ResolveOpts, Resolver, Selection};
use tokio::sync::{Notify, watch};
use tokio::task::JoinSet;

/// Настройки фонового загрузчика.
#[derive(Debug, Clone)]
pub struct RunnerConfig {
    /// Именование и корень загрузок.
    pub naming: NamingConfig,
    /// Максимум одновременно обрабатываемых задач.
    pub max_concurrent_jobs: usize,
    /// Как часто сохранять промежуточный прогресс.
    pub progress_interval: Duration,
    /// Как часто проверять очередь без уведомления.
    pub poll_interval: Duration,
}

impl RunnerConfig {
    /// Собирает настройки из конфига и проверяет корень загрузок.
    pub fn from_config(config: &Config) -> Result<Self, NamingError> {
        download_root(&config.naming)?;
        Ok(Self {
            naming: config.naming.clone(),
            max_concurrent_jobs: config.download.max_concurrent_downloads.max(1) as usize,
            progress_interval: Duration::from_secs(1),
            poll_interval: Duration::from_secs(1),
        })
    }
}

/// Исполняет одну задачу: resolve → артефакты → скачивание.
pub struct JobExecutor {
    store: Arc<Mutex<Store>>,
    resolver: Arc<dyn Resolver>,
    downloader: Arc<dyn Downloader>,
    config: RunnerConfig,
}

impl JobExecutor {
    /// Создаёт исполнителя.
    pub fn new(
        store: Arc<Mutex<Store>>,
        resolver: Arc<dyn Resolver>,
        downloader: Arc<dyn Downloader>,
        config: RunnerConfig,
    ) -> Self {
        Self {
            store,
            resolver,
            downloader,
            config,
        }
    }

    /// Выполняет задачу до терминального статуса.
    ///
    /// При ошибке задача переводится в [`JobStatus::Failed`], а ошибка
    /// возвращается для лога планировщика.
    pub async fn execute(&self, job: DownloadJob) -> Result<(), JobError> {
        let id = job.id.clone();
        let job = Arc::new(Mutex::new(job));
        let result = self.run(&job).await;
        if let Err(error) = &result {
            tracing::warn!(job = %id, code = %error.code, "загрузка не удалась");
            self.fail(&job, error.clone());
        }
        result
    }

    async fn run(&self, job: &Arc<Mutex<DownloadJob>>) -> Result<(), JobError> {
        if lock_job(job)?.status == JobStatus::Pending {
            self.transition(job, JobStatus::Resolving)?;
        }
        if lock_job(job)?.artifacts.is_empty() {
            self.resolve_into(job).await?;
        }
        if lock_job(job)?.status == JobStatus::Resolving {
            self.transition(job, JobStatus::Ready)?;
        }
        self.transition(job, JobStatus::Downloading)?;
        self.download_all(job).await?;
        self.transition(job, JobStatus::Completed)?;
        Ok(())
    }

    /// Разрешает ссылки и создаёт артефакты (по одному на файл).
    async fn resolve_into(&self, job: &Arc<Mutex<DownloadJob>>) -> Result<(), JobError> {
        let (url, voice_id, quality, range) = {
            let job = lock_job(job)?;
            (
                job.title.url.clone(),
                job.selected_voice.clone(),
                job.selected_quality.clone(),
                job.episode_range,
            )
        };

        let resolved = self
            .resolver
            .resolve(&url, &ResolveOpts::default())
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

        let selection = Selection {
            voice_id: Some(voice_id),
            quality: Some(quality),
            range,
        };
        let files = self
            .resolver
            .resolve_files(&resolved, &selection, &ResolveOpts::default())
            .await
            .map_err(map_resolve)?;
        if files.is_empty() {
            return Err(job_error(
                "not_found",
                "resolver не вернул ни одного файла",
                ErrorCategory::Permanent,
                false,
            ));
        }

        let snapshot = self.snapshot(job)?;
        let mut artifacts = Vec::with_capacity(files.len());
        for file in &files {
            let planned = plan_path(
                &snapshot,
                &self.config.naming,
                file.episode,
                &voice_name,
                &file.quality,
                &file.url,
            )
            .map_err(map_naming)?;
            let mut artifact = FileArtifact::new(
                ArtifactId::new(uuid::Uuid::new_v4().to_string()),
                snapshot.id.clone(),
                ArtifactKind::Video,
            );
            artifact.season = file.episode.map(|episode| episode.season);
            artifact.episode = file.episode.map(|episode| episode.episode);
            artifact.filename = planned.filename;
            artifact.target_path = planned.path;
            artifact.source_url = Some(file.url.clone());
            artifact.declared_quality = Some(file.quality.clone());
            artifact.size_bytes = file.size_bytes;
            artifact
                .transition(ArtifactStatus::ResolvingUrl)
                .map_err(map_artifact_transition)?;
            artifact
                .transition(ArtifactStatus::Queued)
                .map_err(map_artifact_transition)?;
            artifacts.push(artifact);
        }

        let snapshot = {
            let mut job = lock_job(job)?;
            job.artifacts = artifacts;
            job.touch();
            recompute_progress(&mut job);
            job.clone()
        };
        self.save(&snapshot)
    }

    async fn download_all(&self, job: &Arc<Mutex<DownloadJob>>) -> Result<(), JobError> {
        let total = lock_job(job)?.artifacts.len();
        for index in 0..total {
            let status = lock_job(job)?
                .artifacts
                .get(index)
                .map(|artifact| artifact.status)
                .ok_or_else(|| internal_error("артефакт исчез из задачи"))?;
            if status == ArtifactStatus::Completed {
                continue;
            }
            if status == ArtifactStatus::Failed {
                return Err(job_error(
                    "artifact_failed",
                    format!("файл {} уже завершился ошибкой", index + 1),
                    ErrorCategory::Permanent,
                    false,
                ));
            }
            self.prepare_artifact(job, index)?;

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

            let sink = JobProgressSink {
                job: job.clone(),
                store: self.store.clone(),
                index,
                interval: self.config.progress_interval,
                last: Mutex::new(Instant::now() - self.config.progress_interval),
            };
            let outcome = self.downloader.download(&request, &sink).await;
            drop(sink);

            match outcome {
                Ok(outcome) => self.complete_artifact(job, index, outcome)?,
                Err(error) => {
                    let error = map_download(error);
                    self.fail_artifact(job, index, error.clone())?;
                    return Err(error);
                }
            }
        }
        Ok(())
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
        let store = self.store.lock().map_err(|_| store_lock_error())?;
        store.save_job(job).map_err(map_store)
    }

    fn persist(&self, job: &DownloadJob, events: &[DomainEvent]) -> Result<(), JobError> {
        let store = self.store.lock().map_err(|_| store_lock_error())?;
        store.persist(job, events).map_err(map_store)
    }
}

/// Планировщик: выбирает задачи из очереди и запускает исполнителей.
pub struct DownloadRunner {
    executor: Arc<JobExecutor>,
    store: Arc<Mutex<Store>>,
    notify: Arc<Notify>,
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
    ) -> Self {
        let executor = Arc::new(JobExecutor::new(
            store.clone(),
            resolver,
            downloader,
            config.clone(),
        ));
        Self {
            executor,
            store,
            notify,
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
            tasks.spawn(async move {
                let id = job.id.clone();
                let result = executor.execute(job).await;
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
    last: Mutex<Instant>,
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
        let result = match event {
            Some(event) => store.persist(&snapshot, &[event]),
            None => store.save_job(&snapshot),
        };
        if let Err(err) = result {
            tracing::warn!(job = %snapshot.id, error = %err, "не удалось сохранить прогресс");
        }
    }
}

fn recompute_progress(job: &mut DownloadJob) {
    let downloaded = job
        .artifacts
        .iter()
        .map(|artifact| artifact.downloaded_bytes)
        .sum();
    let total = job
        .artifacts
        .iter()
        .map(|artifact| artifact.size_bytes)
        .collect::<Option<Vec<_>>>()
        .map(|sizes| sizes.into_iter().sum());
    job.progress.downloaded_bytes = downloaded;
    job.progress.total_bytes = total;
}

fn lock_job(job: &Arc<Mutex<DownloadJob>>) -> Result<MutexGuard<'_, DownloadJob>, JobError> {
    job.lock()
        .map_err(|_| internal_error("блокировка задачи отравлена"))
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
        ResolveError::NoMatch(message) => {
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
        Episode, EpisodeRange, EpisodeRef, JobProgress, Quality, RangeEnd, Season, Source,
        TitleKind,
    };
    use rezka_resolver::{ResolvedFile, ResolvedTitle, ResolvedVoice};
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
                    quality: quality.clone(),
                    voice_id: voice.clone(),
                    episode: Some(episode),
                    size_bytes: None,
                })
                .collect());
        }
        Ok(vec![ResolvedFile {
            url: "https://cdn.example/movie.mp4".into(),
            quality,
            voice_id: voice,
            episode: None,
            size_bytes: None,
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
            progress_interval: Duration::from_millis(50),
            poll_interval: Duration::from_millis(20),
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
        JobExecutor::new(store, resolver, downloader, config(dir))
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
}

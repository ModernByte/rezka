#!/bin/sh
# Собирает подписанный pacman-репозиторий из готовых пакетов (FR-141/142).
#
# Использование:
#   PACMAN_GPG_KEY_ID=<отпечаток> packaging/arch/publish-repo.sh <пакеты> <репозиторий> [keep]
#
# Что делает:
#   1. копирует `*.pkg.tar.zst` в каталог репозитория и подписывает каждый;
#   2. `repo-add --sign` обновляет базу (`rezka.db.tar.gz`) и файлы
#      (`rezka.files.tar.gz`);
#   3. публикует копии баз без `.tar.gz` — GitHub Releases не поддерживает
#      симлинки (SPEC 013);
#   4. оставляет последние `keep` (по умолчанию 5) версий пакетов; имена
#      удалённых файлов печатает как `removed: <файл>` — workflow удаляет их
#      из релиза.
set -eu

src=${1:?каталог с собранными пакетами}
repo=${2:?каталог репозитория}
keep=${3:-5}
: "${PACMAN_GPG_KEY_ID:?нужен PACMAN_GPG_KEY_ID (отпечаток ключа)}"

gpg_key=$PACMAN_GPG_KEY_ID

# Подпись без интерактива: ключ CI без пароля, pinentry в CI недоступен
# («Inappropriate ioctl for device»). Тот же флаг использует repo-add внутри.
sign() {
    gpg --batch --yes --pinentry-mode loopback --passphrase '' \
        --local-user "$gpg_key" --detach-sign --output "$1.sig" "$1"
}

mkdir -p "$repo"
# Копируем только новые пакеты: старые уже лежат в репозитории.
cp -f "$src"/*.pkg.tar.zst "$repo"/
cd "$repo"

# Подпись каждого пакета: `${pkg}.sig` рядом с файлом.
for pkg in "$src"/*.pkg.tar.zst; do
    base=$(basename "$pkg")
    sign "$base"
done

# База: передаём только новые пакеты — запись с тем же именем заменяется,
# версии для отката остаются файлами (в базе у пакета одна запись).
new_packages=$(cd "$src" && ls -1 ./*.pkg.tar.zst | sed 's|^\./||')
# shellcheck disable=SC2086 # список имён без пробелов
repo-add rezka.db.tar.gz $new_packages
# Базу подписываем сами: `repo-add --sign` в CI упирается в pinentry.
sign rezka.db.tar.gz
sign rezka.files.tar.gz

# GitHub Releases: копии вместо симлинков, включая `.sig` для `rezka.db`.
rm -f rezka.db rezka.files rezka.db.sig rezka.files.sig
cp rezka.db.tar.gz rezka.db
cp rezka.files.tar.gz rezka.files
cp rezka.db.tar.gz.sig rezka.db.sig
cp rezka.files.tar.gz.sig rezka.files.sig
rm -f rezka.db.tar.gz.old rezka.files.tar.gz.old

# Оставляем `keep` самых свежих версий ДЛЯ КАЖДОГО пакета отдельно
# (`rezka`, `rezka-bin`, …): иначе два пакета на релиз вдвое сокращали бы
# историю. Имя пакета — часть имени файла до версии.
newest=$(ls -1t ./*.pkg.tar.zst)
for name in $(printf '%s\n' "$newest" \
    | sed -E 's#^\./(.*)-[0-9][^-]*-[0-9]+-[^-]+\.pkg\.tar\.zst$#\1#' \
    | sort -u); do
    printf '%s\n' "$newest" \
        | grep -E "^\./${name}-[0-9][^-]*-[0-9]+-[^-]+\.pkg\.tar\.zst$" \
        | tail -n "+$((keep + 1))" \
        | while read -r old; do
            rm -f "$old" "$old.sig"
            echo "removed: $(basename "$old")"
        done
done

echo "repo: $(pwd)"
echo "packages: $(ls -1 ./*.pkg.tar.zst | wc -l)"
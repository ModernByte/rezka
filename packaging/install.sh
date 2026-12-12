#!/bin/sh
# Rezka — установка последнего релиза одной командой (Linux x86_64).
#
#   curl -fsSL https://raw.githubusercontent.com/ModernByte/rezka/main/packaging/install.sh | sh
#
# Опции (можно передать после `sh -s --`):
#   --version vX.Y.Z   конкретная версия (по умолчанию — последний релиз)
#   --prefix DIR       префикс установки (по умолчанию ~/.local)
#   --service          поставить user-юнит systemd (не включая его)
#   --uninstall        удалить бинарник и юнит (конфиг/данные не трогаются)
#   -h, --help
#
# Переменные окружения: REZKA_VERSION, REZKA_PREFIX, REZKA_REPO,
# REZKA_BASE_URL и REZKA_API_URL (последние две — для зеркал и тестов).
# Безопасность: скачивается портируемый архив и проверяется sha256.
set -eu

repo=${REZKA_REPO:-ModernByte/rezka}
prefix=${REZKA_PREFIX:-$HOME/.local}
version=${REZKA_VERSION:-}
with_service=0
uninstall=0

die() {
    printf 'rezka install: %s\n' "$*" >&2
    exit 1
}

usage() {
    cat <<'EOF'
Rezka installer (Linux x86_64)

  curl -fsSL https://raw.githubusercontent.com/ModernByte/rezka/main/packaging/install.sh | sh

Опции:
  --version vX.Y.Z   конкретная версия (по умолчанию — последний релиз)
  --prefix DIR       префикс установки (по умолчанию ~/.local)
  --service          поставить user-юнит systemd (не включая его)
  --uninstall        удалить бинарник и юнит (конфиг/данные не трогаются)
  -h, --help

Переменные: REZKA_VERSION, REZKA_PREFIX, REZKA_REPO.
EOF
}

while [ $# -gt 0 ]; do
    case "$1" in
        --version) version=${2:?нужна версия}; shift 2 ;;
        --version=*) version=${1#*=}; shift ;;
        --prefix) prefix=${2:?нужен каталог}; shift 2 ;;
        --prefix=*) prefix=${1#*=}; shift ;;
        --service) with_service=1; shift ;;
        --uninstall) uninstall=1; shift ;;
        -h|--help) usage; exit 0 ;;
        *) die "неизвестный аргумент: $1" ;;
    esac
done

[ -n "$prefix" ] || die "пустой --prefix"
prefix=${prefix%/}
bindir="$prefix/bin"
unitdir="${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user"

if [ "$uninstall" = 1 ]; then
    rm -f "$bindir/rezka"
    rm -f "$unitdir/rezka.service"
    if command -v systemctl >/dev/null 2>&1; then
        systemctl --user daemon-reload >/dev/null 2>&1 || true
    fi
    printf 'rezka: удалены %s/rezka и юнит (конфиг и данные не тронуты)\n' "$bindir"
    exit 0
fi

os=$(uname -s 2>/dev/null || echo unknown)
arch=$(uname -m 2>/dev/null || echo unknown)
[ "$os" = Linux ] || die "поддерживается только Linux (сейчас: $os)"
case "$arch" in
    x86_64|amd64) arch=x86_64 ;;
    *) die "поддерживается только x86_64 (сейчас: $arch)" ;;
esac

fetch() {
    # fetch <url> <dest>
    if command -v curl >/dev/null 2>&1; then
        curl -fsSL "$1" -o "$2"
    elif command -v wget >/dev/null 2>&1; then
        wget -qO "$2" "$1"
    else
        die "нужен curl или wget"
    fi
}

if [ -z "$version" ]; then
    meta=$(mktemp)
    trap 'rm -f "$meta"' EXIT
    # Не используем `/releases/latest`: в репозитории есть служебный релиз
    # `pacman-repo`, и GitHub может выбрать его. Берём максимальный `vX.Y.Z`
    # среди опубликованных релизов.
    fetch "${REZKA_API_URL:-https://api.github.com/repos/$repo/releases?per_page=100}" "$meta"
    version=$(tr ',' '\n' <"$meta" |
        sed -n 's/.*"tag_name"[[:space:]]*:[[:space:]]*"\(v[0-9][^"]*\)".*/\1/p' |
        sort -V | tail -n1)
    rm -f "$meta"
    trap - EXIT
fi
[ -n "$version" ] || die "не удалось определить последнюю версию; задайте REZKA_VERSION"
case "$version" in
    v*) ;;
    *) version="v$version" ;;
esac
ver=${version#v}

name="rezka-$ver-x86_64-linux.tar.gz"
base=${REZKA_BASE_URL:-https://github.com/$repo/releases/download/$version}
tmpdir=$(mktemp -d)
trap 'rm -rf "$tmpdir"' EXIT

printf 'rezka: скачиваю %s\n' "$name"
fetch "$base/$name" "$tmpdir/$name"
fetch "$base/$name.sha256" "$tmpdir/$name.sha256"
(
    cd "$tmpdir"
    sha256sum -c "$name.sha256" >/dev/null
) || die "контрольная сумма не совпала"

tar -C "$tmpdir" -xzf "$tmpdir/$name"
srcdir="$tmpdir/rezka-$ver-x86_64-linux"
[ -x "$srcdir/rezka" ] || die "в архиве нет бинарника"

mkdir -p "$bindir"
install -m755 "$srcdir/rezka" "$bindir/rezka"
mkdir -p "$prefix/share/rezka"
install -m644 "$srcdir/README.md" "$srcdir/CHANGELOG.md" "$srcdir/LICENSE" \
    "$prefix/share/rezka/"

if [ "$with_service" = 1 ]; then
    mkdir -p "$unitdir"
    sed "s|/usr/bin/rezka|$bindir/rezka|" "$srcdir/rezka.service" \
        >"$unitdir/rezka.service"
    if command -v systemctl >/dev/null 2>&1; then
        systemctl --user daemon-reload >/dev/null 2>&1 || true
        printf 'rezka: юнит %s/rezka.service установлен\n' "$unitdir"
        printf 'rezka: запуск: systemctl --user enable --now rezka.service\n'
    fi
fi

printf 'rezka: установлен %s (%s)\n' "$bindir/rezka" "$version"
"$bindir/rezka" --version
case ":$PATH:" in
    *":$bindir:"*) ;;
    *) printf 'rezka: добавьте %s в PATH\n' "$bindir" ;;
esac
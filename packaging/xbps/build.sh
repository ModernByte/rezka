#!/bin/sh
# Собирает XBPS-пакет и индекс репозитория для Void Linux (SPEC 014).
#
#   packaging/xbps/build.sh dist/rezka-$ver-x86_64-linux.tar.gz [dist]
#
# Нужны `xbps-create` и `xbps-rindex` (пакет `xbps` в Void Linux). Результат:
#   rezka-$ver_1.x86_64.xbps
#   x86_64-repodata
set -eu

archive=${1:?нужен rezka-$ver-x86_64-linux.tar.gz}
out=${2:-dist}
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)

version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$root/Cargo.toml" | head -n1)
[ -n "$version" ] || { echo "не найдена версия в Cargo.toml" >&2; exit 1; }

archive=$(cd "$(dirname "$archive")" && pwd)/$(basename "$archive")
mkdir -p "$out"
out=$(cd "$out" && pwd)

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

tar -C "$tmp" -xzf "$archive"
src="$tmp/rezka-$version-x86_64-linux"
[ -x "$src/rezka" ] || { echo "в архиве нет бинарника rezka" >&2; exit 1; }

dest="$tmp/destdir"
install -Dm755 "$src/rezka" "$dest/usr/bin/rezka"
install -Dm644 "$src/rezka.service" "$dest/usr/lib/systemd/user/rezka.service"
install -Dm644 "$src/LICENSE" "$dest/usr/share/licenses/rezka/LICENSE"
install -Dm644 "$src/README.md" "$dest/usr/share/doc/rezka/README.md"
install -Dm644 "$src/CHANGELOG.md" "$dest/usr/share/doc/rezka/CHANGELOG.md"

cd "$out"
xbps-create \
    -A x86_64 \
    -n "rezka-${version}_1" \
    -s "Media downloader for HDrezka with daemon, CLI and TUI" \
    -H "https://github.com/ModernByte/rezka" \
    -l "MIT" \
    -m "Yuriy Tretyakov <code_warlord@proton.me>" \
    -D "glibc>=2.34 libgcc>=4.8" \
    -t "network" \
    "$dest" >/dev/null

pkg="rezka-${version}_1.x86_64.xbps"
[ -f "$pkg" ] || { echo "xbps-create не создал $pkg" >&2; exit 1; }
xbps-rindex -a "$pkg" >/dev/null
# Индекс `x86_64-repodata` создаётся рядом с пакетом.
rm -f index.plist
[ -f x86_64-repodata ] || { echo "xbps-rindex не создал x86_64-repodata" >&2; exit 1; }

xbps-query --repository="$out" -s rezka >/dev/null 2>&1 || true
echo "xbps: $out/$pkg + x86_64-repodata"

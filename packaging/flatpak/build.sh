#!/bin/sh
# Собирает Flatpak-бандл из портируемого архива (SPEC 014).
#
#   packaging/flatpak/build.sh dist/rezka-$ver-x86_64-linux.tar.gz [dist]
#
# Нужны `flatpak` и `flatpak-builder`, а также runtime/sdk
# `org.freedesktop.Platform`/`org.freedesktop.Sdk` версии 24.08.
#
# Flatpak — песочница: демон Rezka должен работать на хосте (пакет
# дистрибутива или curl-установщик), а Flatpak-приложение подключается к его
# сокету. Запуск TUI: `flatpak run io.github.ModernByte.rezka tui`.
set -eu

archive=${1:?нужен rezka-$ver-x86_64-linux.tar.gz}
out=${2:-dist}
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)

version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$root/Cargo.toml" | head -n1)
[ -n "$version" ] || { echo "не найдена версия в Cargo.toml" >&2; exit 1; }
command -v flatpak-builder >/dev/null 2>&1 ||
    { echo "не найден flatpak-builder" >&2; exit 1; }

mkdir -p "$out"
out=$(cd "$out" && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

tar -C "$tmp" -xzf "$archive"
src="$tmp/rezka-$version-x86_64-linux"
[ -x "$src/rezka" ] || { echo "в архиве нет бинарника rezka" >&2; exit 1; }

stage="$tmp/manifest"
mkdir -p "$stage"
install -m755 "$src/rezka" "$stage/rezka"
install -m644 "$src/rezka.service" "$src/LICENSE" "$src/README.md" \
    "$src/CHANGELOG.md" "$stage/"
install -m644 "$here/io.github.ModernByte.rezka.desktop" \
    "$here/io.github.ModernByte.rezka.yml" "$stage/"
sed -e "s/@VERSION@/$version/g" \
    "$here/io.github.ModernByte.rezka.metainfo.xml.in" \
    >"$stage/io.github.ModernByte.rezka.metainfo.xml"
install -m644 "$root/packaging/assets/rezka.svg" \
    "$stage/io.github.ModernByte.rezka.svg"

flatpak-builder --user --force-clean --disable-rofiles-fuse \
    --state-dir="$tmp/state" \
    --repo="$tmp/repo" "$tmp/build" \
    "$stage/io.github.ModernByte.rezka.yml" >/dev/null

target="$out/rezka-$version.flatpak"
flatpak build-bundle \
    --runtime-repo=https://flathub.org/repo/flathub.flatpakrepo \
    "$tmp/repo" "$target" io.github.ModernByte.rezka >/dev/null

echo "flatpak: $target"

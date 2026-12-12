#!/bin/sh
# Собирает Debian-пакет из портируемого архива (SPEC 014).
#
#   packaging/deb/build.sh dist/rezka-$ver-x86_64-linux.tar.gz [dist]
#
# Нужен `dpkg-deb` (Debian/Ubuntu). Пакет ставится на Debian 12+, Ubuntu
# 22.04+, Mint, Pop!_OS, elementary.
set -eu

archive=${1:?нужен rezka-$ver-x86_64-linux.tar.gz}
out=${2:-dist}
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)

version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$root/Cargo.toml" | head -n1)
[ -n "$version" ] || { echo "не найдена версия в Cargo.toml" >&2; exit 1; }

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

tar -C "$tmp" -xzf "$archive"
src="$tmp/rezka-$version-x86_64-linux"
[ -x "$src/rezka" ] || { echo "в архиве нет бинарника rezka" >&2; exit 1; }

pkg="$tmp/pkg"
install -Dm755 "$src/rezka" "$pkg/usr/bin/rezka"
install -Dm644 "$src/rezka.service" "$pkg/usr/lib/systemd/user/rezka.service"
install -Dm644 "$src/LICENSE" "$pkg/usr/share/doc/rezka/copyright"
install -Dm644 "$src/README.md" "$pkg/usr/share/doc/rezka/README.md"
install -Dm644 "$src/CHANGELOG.md" "$pkg/usr/share/doc/rezka/CHANGELOG.md"

installed_size=$(du -sk "$pkg" | cut -f1)
mkdir -p "$pkg/DEBIAN"
cat >"$pkg/DEBIAN/control" <<EOF
Package: rezka
Version: $version
Section: net
Priority: optional
Architecture: amd64
Depends: libc6 (>= 2.34), libgcc-s1
Installed-Size: $installed_size
Maintainer: Yuriy Tretyakov <code_warlord@proton.me>
Homepage: https://github.com/ModernByte/rezka
Description: Media downloader for HDrezka with daemon, CLI and TUI
 Rezka downloads movies and series from HDrezka and its mirrors.
 It provides a background daemon with a persistent queue, a command line
 client and a terminal user interface. Configuration and downloads live in
 the user's XDG directories.
EOF

mkdir -p "$out"
deb="$out/rezka_${version}_amd64.deb"
dpkg-deb --root-owner-group --build "$pkg" "$deb" >/dev/null

dpkg-deb --info "$deb" | sed -n '1,12p'
echo "deb: $deb"

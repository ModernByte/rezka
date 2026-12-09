#!/bin/sh
# Проверяет, что `pkgver` в PKGBUILD совпадает с версией workspace
# (SPEC 013: расхождение версии пакета и Cargo.toml — риск).
#
# Запуск из корня репозитория: packaging/arch/check-pkgver.sh
set -eu

root=$(cd "$(dirname "$0")/../.." && pwd)
cd "$root"

workspace_version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n1)
pkgbuild_version=$(sed -n 's/^pkgver=\(.*\)$/\1/p' PKGBUILD | head -n1)
srcinfo_version=$(sed -n 's/^\tpkgver = \(.*\)$/\1/p' .SRCINFO | head -n1)

if [ -z "$workspace_version" ] || [ -z "$pkgbuild_version" ]; then
  echo "не удалось прочитать версии (Cargo.toml / PKGBUILD)" >&2
  exit 1
fi

status=0
if [ "$workspace_version" != "$pkgbuild_version" ]; then
  echo "PKGBUILD: pkgver=$pkgbuild_version, Cargo.toml: $workspace_version" >&2
  status=1
fi
if [ -n "$srcinfo_version" ] && [ "$srcinfo_version" != "$pkgbuild_version" ]; then
  echo ".SRCINFO: pkgver=$srcinfo_version, PKGBUILD: $pkgbuild_version" >&2
  echo "перегенерируйте: makepkg --printsrcinfo > .SRCINFO" >&2
  status=1
fi

if [ "$status" -eq 0 ]; then
  echo "версии согласованы: $workspace_version"
fi
exit "$status"

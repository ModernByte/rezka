#!/bin/sh
# Рендерит Homebrew-формулу Rezka (SPEC 014).
#
#   packaging/homebrew/render.sh <sha256> [каталог]
#
# Версия берётся из Cargo.toml. Готовая формула прикладывается к релизу как
# `rezka-<ver>.rb`; установка: `brew install ./rezka-<ver>.rb`
# (Linuxbrew). Демон ставится как `brew services start rezka`.
set -eu

sha256=${1:?нужен sha256 портируемого архива}
out=${2:-dist}
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)

version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$root/Cargo.toml" | head -n1)
[ -n "$version" ] || { echo "не найдена версия в Cargo.toml" >&2; exit 1; }
case "$sha256" in
    *[!0-9a-f]*) echo "sha256 должен быть в нижнем hex" >&2; exit 1 ;;
esac
[ "${#sha256}" -eq 64 ] || { echo "sha256 должен быть длиной 64" >&2; exit 1; }

mkdir -p "$out"
sed -e "s/@VERSION@/$version/g" -e "s/@SHA256@/$sha256/g" \
    "$here/rezka.rb.in" >"$out/rezka-$version.rb"

ruby -c "$out/rezka-$version.rb" >/dev/null 2>&1 || true
echo "homebrew: $out/rezka-$version.rb"

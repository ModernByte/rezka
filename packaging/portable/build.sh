#!/bin/sh
# Собирает портируемый Linux-бинарник Rezka и архив релиза (ADR-0029).
#
# Запускается в контейнере `rockylinux:9` (glibc 2.34) на теге релиза:
#   packaging/portable/build.sh [dist]
#
# Результат:
#   dist/rezka-$ver-x86_64-linux.tar.gz
#   dist/rezka-$ver-x86_64-linux.tar.gz.sha256
#
# Бинарник собран на самом старом из актуальных таргетов (EL9), поэтому
# запускается на всех более новых glibc: Fedora, Ubuntu 22.04+, Debian 12+,
# openSUSE, Arch, Gentoo, Void (glibc).
set -eu

out=${1:-dist}
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
cd "$root"

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n1)
[ -n "$version" ] || { echo "не найдена версия в Cargo.toml" >&2; exit 1; }

baseline=2.34
max_glibc() {
    objdump -T "$1" 2>/dev/null |
        grep -oE 'GLIBC_[0-9.]+' |
        sed 's/^GLIBC_//' |
        sort -Vu |
        tail -n1
}

cargo build --release --locked

name="rezka-$version-x86_64-linux"
stage="$out/$name"
rm -rf "$stage"
mkdir -p "$stage"

install -m755 target/release/rezka "$stage/rezka"
strip "$stage/rezka"
install -m644 systemd/rezka.service LICENSE README.md CHANGELOG.md "$stage/"

required=$(max_glibc "$stage/rezka")
[ -n "$required" ] || { echo "не удалось определить требуемую glibc" >&2; exit 1; }
if [ "$(printf '%s\n%s\n' "$required" "$baseline" | sort -V | tail -n1)" != "$baseline" ]; then
    echo "бинарник требует glibc $required > $baseline: baseline сломан" >&2
    exit 1
fi

tar -C "$out" -czf "$out/$name.tar.gz" "$name"
(cd "$out" && sha256sum "$name.tar.gz" >"$name.tar.gz.sha256")

"$stage/rezka" --version
echo "portable: $out/$name.tar.gz (glibc <= $required)"

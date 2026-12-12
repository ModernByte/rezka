#!/bin/sh
# Генерирует ebuild и Manifest для бинарного пакета Rezka (SPEC 014).
#
#   packaging/gentoo/render.sh dist/rezka-$ver-x86_64-linux.tar.gz [каталог]
#
# Результат:
#   rezka-bin-<ver>.ebuild
#   Manifest
#
# Manifest содержит BLAKE2B и SHA512 (формат Gentoo), поэтому проверка
# `emerge` проходит без запуска portage.
set -eu

archive=${1:?нужен rezka-$ver-x86_64-linux.tar.gz}
out=${2:-dist}
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)

version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$root/Cargo.toml" | head -n1)
[ -n "$version" ] || { echo "не найдена версия в Cargo.toml" >&2; exit 1; }
archive=$(cd "$(dirname "$archive")" && pwd)/$(basename "$archive")
command -v python3 >/dev/null 2>&1 ||
    { echo "нужен python3 для Manifest" >&2; exit 1; }

mkdir -p "$out"
out=$(cd "$out" && pwd)

ebuild="$out/rezka-bin-$version.ebuild"
sed -e "s/@VERSION@/$version/g" "$here/rezka-bin.ebuild.in" >"$ebuild"
bash -n "$ebuild"

python3 - "$ebuild" "$archive" "$out/Manifest" "rezka-bin-$version.tar.gz" <<'PY'
import hashlib
import os
import shutil
import sys

ebuild, archive, manifest, distname = sys.argv[1:5]

# Gentoo переименовывает DIST в ${P}.tar.gz (см. SRC_URI -> ${P}.tar.gz).
staged = os.path.join(os.path.dirname(manifest), distname)
if os.path.abspath(staged) != os.path.abspath(archive):
    shutil.copyfile(archive, staged)


def entry(kind, name, path):
    data = open(path, "rb").read()
    return "%s %s %d BLAKE2B %s SHA512 %s" % (
        kind,
        name,
        len(data),
        hashlib.blake2b(data, digest_size=64).hexdigest(),
        hashlib.sha512(data).hexdigest(),
    )


lines = [
    entry("DIST", distname, staged),
    entry("EBUILD", os.path.basename(ebuild), ebuild),
]
with open(manifest, "w", encoding="utf-8") as fh:
    fh.write("\n".join(lines) + "\n")
PY

echo "gentoo: $ebuild + $out/Manifest"

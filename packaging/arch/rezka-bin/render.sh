#!/bin/sh
# Готовит PKGBUILD для `rezka-bin` из шаблона (SPEC 013, FR-142/143).
#
# Использование:
#   packaging/arch/rezka-bin/render.sh <pkgver> <sha256> <каталог>
#
# Шаблон `PKGBUILD.in` — единственный источник правды. Версия и контрольная
# сумма подставляются из конкретного релиза: CI собирает бинарный архив,
# считает `sha256` и рендерит PKGBUILD. В репозитории замороженный PKGBUILD не
# хранится: после следующего релиза он устарел бы, а `sha256sums=('SKIP')` для
# готового бинарника недопустим.
set -eu

pkgver=${1:?нужен pkgver}
sha256=${2:?нужен sha256}
out=${3:?нужен каталог результата}

case "$pkgver" in
    ''|*[!0-9A-Za-z.+_-]*)
        echo "некорректный pkgver: $pkgver" >&2
        exit 1
        ;;
esac
case "$sha256" in
    *[!0-9a-f]*)
        echo "sha256 должен быть в нижнем hex: $sha256" >&2
        exit 1
        ;;
esac
if [ "${#sha256}" -ne 64 ]; then
    echo "sha256 должен быть длиной 64: ${#sha256}" >&2
    exit 1
fi

here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../../.." && pwd)
template="$here/PKGBUILD.in"

mkdir -p "$out"
sed -e "s/@PKGVER@/$pkgver/g" -e "s/@SHA256@/$sha256/g" \
    "$template" >"$out/PKGBUILD"
cp "$root/rezka.install" "$out/rezka.install"

echo "rendered: $out/PKGBUILD (pkgver=$pkgver)"
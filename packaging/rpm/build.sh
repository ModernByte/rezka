#!/bin/sh
# Собирает RPM из портируемого архива (SPEC 014).
#
#   packaging/rpm/build.sh dist/rezka-$ver-x86_64-linux.tar.gz [dist]
#
# Нужен `rpmbuild` (Fedora, RHEL/Rocky/Alma, openSUSE). Один и тот же пакет
# ставится на Fedora, EL9/10 и openSUSE Leap/Tumbleweed: зависимости — только
# soname (`glibc`, `libgcc`).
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
top="$tmp/rpmbuild"
mkdir -p "$top"/{BUILD,BUILDROOT,RPMS,SOURCES,SPECS,SRPMS}
cp "$archive" "$top/SOURCES/"

sed -e "s/@VERSION@/$version/g" \
    -e "s/@CHANGELOG_DATE@/$(LC_ALL=C date '+%a %b %d %Y')/g" \
    "$here/rezka.spec.in" >"$top/SPECS/rezka.spec"

rpmbuild -bb --define "_topdir $top" "$top/SPECS/rezka.spec" >/dev/null
rpm=$(find "$top/RPMS" -name '*.rpm' | head -n1)
[ -n "$rpm" ] || { echo "rpmbuild не создал пакет" >&2; exit 1; }
cp "$rpm" "$out/"

rpm -qp --qf '%{NAME} %{VERSION}-%{RELEASE} %{ARCH}\n' "$out/$(basename "$rpm")"
rpm -qp --requires "$out/$(basename "$rpm")" | grep -E '^(glibc|libgcc)' || true
echo "rpm: $out/$(basename "$rpm")"

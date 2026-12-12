#!/bin/sh
# Собирает AppImage из портируемого архива (SPEC 014).
#
#   APPIMAGETOOL=/path/to/appimagetool packaging/appimage/build.sh \
#       dist/rezka-$ver-x86_64-linux.tar.gz [dist]
#
# AppImage — универсальный канал для любого Linux x86_64: файл запускается без
# установки. systemd user unit в AppImage не используется: демон запускается
# вручную (`rezka daemon`) или ставится пакетом дистрибутива.
set -eu

archive=${1:?нужен rezka-$ver-x86_64-linux.tar.gz}
out=${2:-dist}
tool=${APPIMAGETOOL:-appimagetool}
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)

version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$root/Cargo.toml" | head -n1)
[ -n "$version" ] || { echo "не найдена версия в Cargo.toml" >&2; exit 1; }

command -v "$tool" >/dev/null 2>&1 || [ -x "$tool" ] ||
    { echo "не найден appimagetool (APPIMAGETOOL=...)" >&2; exit 1; }

# appimagetool обычно поставляется как AppImage: без FUSE запускаем через
# извлечение. Переменная безвредна для обычного бинарника.
APPIMAGE_EXTRACT_AND_RUN=1
export APPIMAGE_EXTRACT_AND_RUN

mkdir -p "$out"
out=$(cd "$out" && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

tar -C "$tmp" -xzf "$archive"
src="$tmp/rezka-$version-x86_64-linux"
[ -x "$src/rezka" ] || { echo "в архиве нет бинарника rezka" >&2; exit 1; }

appdir="$tmp/AppDir"
mkdir -p "$appdir/usr/bin"
install -m755 "$src/rezka" "$appdir/usr/bin/rezka"
install -m644 "$here/rezka.desktop" "$appdir/rezka.desktop"
install -m644 "$root/packaging/assets/rezka.svg" "$appdir/rezka.svg"
# appimagetool ждёт .DirIcon (симлинк на иконку) — иначе предупреждение, а в
# будущих версиях отказ сборки.
ln -sf rezka.svg "$appdir/.DirIcon"

cat >"$appdir/AppRun" <<'EOF'
#!/bin/sh
# AppRun: передаём аргументы бинарнику Rezka.
exec "$APPDIR/usr/bin/rezka" "$@"
EOF
chmod 755 "$appdir/AppRun"

target="$out/rezka-$version-x86_64.AppImage"
ARCH=x86_64 "$tool" --no-appstream "$appdir" "$target" >/dev/null
chmod 755 "$target"

"$target" --appimage-extract-and-run --version || "$target" --version
echo "appimage: $target"

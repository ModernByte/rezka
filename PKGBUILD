# Maintainer: Yuriy Tretyakov <code_warlord@proton.me>

# Сборка из исходников тега `v$pkgver` (SPEC 013, FR-140).
#
# `pkgver` обязан совпадать с `[workspace.package].version` в Cargo.toml —
# это проверяет `packaging/arch/check-pkgver.sh` в CI. Тег `v$pkgver` создаёт
# workflow `.github/workflows/release.yml` из того же коммита, поэтому сборка
# из свежего `main` возможна сразу после релиза.
#
# Контрольная сумма источника — `SKIP`: tarball тега не публикуется, а хеш
# git-клона зависит от упаковки. Целостность обеспечивает сам git-тег.
pkgname=rezka
pkgver=0.45.0
pkgrel=1
pkgdesc="Загрузчик медиа с HDrezka: демон, CLI и TUI"
arch=('x86_64')
url="https://github.com/ModernByte/rezka"
license=('MIT')
depends=('gcc-libs')
makedepends=('rust' 'git' 'cmake')
conflicts=('rezka-bin')
install=rezka.install
# `!debug` — отладочные символы не нужны в релизном пакете.
# `cmake` в makedepends — сборка C-части `aws-lc-sys` (TLS, ADR-0019).
# `!lto` — makepkg собирает C-часть зависимостей (ring) с `-flto=auto`, а
# rust-lld не умеет читать GCC-биткод: линковка падает на
# `undefined symbol: ring_core_...__LIMB_is_zero`. Rust-код LTO не использовал
# и не использует (нет `[profile.release] lto`), поэтому отключение ничего
# не теряет.
options=('!debug' '!lto')
source=("$pkgname::git+$url.git#tag=v$pkgver")
sha256sums=('SKIP')

# git-источник распаковывается в каталог с именем source (`rezka`), без версии.
build() {
  cd "$pkgname"
  export RUST_BACKTRACE=1
  cargo build --release --locked
}

package() {
  cd "$pkgname"

  install -Dm755 target/release/rezka "$pkgdir/usr/bin/rezka"
  install -Dm644 systemd/rezka.service \
    "$pkgdir/usr/lib/systemd/user/rezka.service"

  install -Dm644 LICENSE "$pkgdir/usr/share/licenses/$pkgname/LICENSE"
  install -Dm644 README.md "$pkgdir/usr/share/doc/$pkgname/README.md"
  install -Dm644 CHANGELOG.md "$pkgdir/usr/share/doc/$pkgname/CHANGELOG.md"
}

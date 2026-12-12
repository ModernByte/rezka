# Сборка Rezka из исходников для NixOS (SPEC 014, ADR-0029).
#
# nix build .#rezka
# nix run .#rezka -- --version
#
# Версия берётся из Cargo.toml, зависимости — из Cargo.lock, поэтому пакет
# не нужно обновлять вручную при каждом релизе.
{
  lib,
  rustPlatform,
  cmake,
  perl,
  pkg-config,
  sqlite,
}:

let
  cargo = lib.importTOML ../Cargo.toml;
in
rustPlatform.buildRustPackage {
  pname = "rezka";
  version = cargo.workspace.package.version;

  src = lib.cleanSource ../.;
  cargoLock.lockFile = ../Cargo.lock;

  # cmake/perl нужны C-части aws-lc-sys (TLS, ADR-0019), sqlite — rusqlite.
  buildInputs = [ sqlite ];

  nativeBuildInputs = [
    cmake
    perl
    pkg-config
  ];

  doCheck = false;

  # nixpkgs' crate-overrides включают системный AWS-LC для aws-lc-sys
  # (`AWS_LC_SYS_USE_SYSTEM=1`), но его версия не всегда совпадает с
  # ожидаемой крейтом — детект отказывается, и сборка падает. Собираем
  # AWS-LC из исходников (cmake/perl уже в nativeBuildInputs).
  preBuild = ''
    unset AWS_LC_SYS_USE_SYSTEM
  '';

  postInstall = ''
    install -Dm644 ${../systemd/rezka.service} $out/lib/systemd/user/rezka.service
    install -Dm644 ${../LICENSE} $out/share/licenses/rezka/LICENSE
    install -Dm644 ${../README.md} $out/share/doc/rezka/README.md
    install -Dm644 ${../CHANGELOG.md} $out/share/doc/rezka/CHANGELOG.md
  '';

  meta = {
    description = "Media downloader for HDrezka with daemon, CLI and TUI";
    homepage = "https://github.com/ModernByte/rezka";
    license = lib.licenses.mit;
    mainProgram = "rezka";
    platforms = lib.platforms.linux;
  };
}

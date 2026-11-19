# The askpass GTK 4 dialog, GApps-wrapped so it finds GTK's runtime data.
{
  lib,
  rustPlatform,
  pkg-config,
  wrapGAppsHook4,
  gtk4,
  weston,
  makeFontsConf,
  dejavu_fonts,
}:

rustPlatform.buildRustPackage {
  pname = "askpass";
  version = (lib.importTOML ./Cargo.toml).package.version;

  # Only the files cargo and the check phase read, so editing the flake or docs
  # reuses the build.
  src = lib.fileset.toSource {
    root = ./.;
    fileset = lib.fileset.unions [
      ./Cargo.toml
      ./Cargo.lock
      ./src
      ./tests
      ./scripts/with-headless-wayland
    ];
  };
  cargoLock.lockFile = ./Cargo.lock;

  nativeBuildInputs = [ pkg-config wrapGAppsHook4 ];
  buildInputs = [ gtk4 ];

  # The GTK suite is #[ignore]d for plain `cargo test` because it needs a
  # Wayland display. Run it here as the mutants check does: against a private
  # headless Weston, with fonts and a writable HOME. Shadowing cargo on PATH
  # wraps only cargoCheckHook's `cargo test`, keeping its profile and flags.
  nativeCheckInputs = [ weston ];
  checkFlags = [ "--include-ignored" ];
  preCheck = ''
    export FONTCONFIG_FILE=${makeFontsConf { fontDirectories = [ dejavu_fonts ]; }}
    export HOME=$TMPDIR
    headlessBin=$TMPDIR/headless-wayland-bin
    mkdir -p "$headlessBin"
    cat > "$headlessBin/cargo" <<EOF
    #!$SHELL
    exec $SHELL $PWD/scripts/with-headless-wayland $(command -v cargo) "\$@"
    EOF
    chmod +x "$headlessBin/cargo"
    savedPath=$PATH
    export PATH=$headlessBin:$PATH
  '';
  postCheck = ''
    export PATH=$savedPath
  '';

  meta = {
    description = "Wayland GTK 4 password review dialog";
    license = lib.licenses.mit;
    mainProgram = "askpass";
    platforms = lib.platforms.linux;
  };
}

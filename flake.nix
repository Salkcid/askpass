{
  description = "Rust and GTK 4 development environment for askpass";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-26.05";
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs = { nixpkgs, rust-overlay, ... }:
    let
      systems = [ "x86_64-linux" "aarch64-linux" ];
      forSystems = f: nixpkgs.lib.genAttrs systems (system:
        let
          pkgs = import nixpkgs {
            inherit system;
            overlays = [ rust-overlay.overlays.default ];
          };
        in
        f pkgs (pkgs.rust-bin.stable.latest.default.override {
          extensions = [ "rust-src" "rust-analyzer" ];
        }));
    in
    {
      devShells = forSystems (pkgs: rust: {
        default = pkgs.mkShell {
          nativeBuildInputs = [ rust pkgs.pkg-config pkgs.cargo-mutants pkgs.weston ];
          buildInputs = [ pkgs.gtk4 ];
          # Use the committed hooks; .githooks/pre-commit runs lint and mutants.
          shellHook = ''
            git config core.hooksPath .githooks
          '';
        };
      });

      # `nix flake check` enforces formatting, the [lints] table in Cargo.toml,
      # and that every viable mutant is caught by the test suite, including the
      # GTK suite, which runs against a headless Weston.
      # Dependencies are vendored from Cargo.lock so cargo runs offline.
      checks = forSystems (pkgs: rust:
        let
          vendor = pkgs.rustPlatform.importCargoLock { lockFile = ./Cargo.lock; };
          check = name: extraInputs: script: pkgs.runCommand "askpass-${name}" {
            nativeBuildInputs = [ rust pkgs.pkg-config ] ++ extraInputs;
            buildInputs = [ pkgs.gtk4 ];
          } ''
            cp -r ${./.} src && chmod -R u+w src && cd src
            export CARGO_HOME=$TMPDIR/cargo
            mkdir -p $CARGO_HOME
            cat > $CARGO_HOME/config.toml <<CONFIG
            [source.crates-io]
            replace-with = "vendored-sources"
            [source.vendored-sources]
            directory = "${vendor}"
            CONFIG
            ${script}
            touch $out
          '';
        in
        {
          lint = check "lint" [ ] ''
            cargo fmt --check
            cargo clippy --offline --all-targets --all-features -- -D warnings
          '';
          mutants = check "mutants" [ pkgs.cargo-mutants pkgs.weston ] ''
            export FONTCONFIG_FILE=${pkgs.makeFontsConf { fontDirectories = [ pkgs.dejavu_fonts ]; }}
            export HOME=$TMPDIR
            sh scripts/with-headless-wayland cargo mutants --no-shuffle --jobs 4
          '';
        });
    };
}

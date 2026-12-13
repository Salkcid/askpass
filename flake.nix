{
  description = "askpass: GTK 4 password review dialog for Wayland";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-26.11";
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs = { self, nixpkgs, rust-overlay, ... }:
    let
      systems = [ "x86_64-linux" "aarch64-linux" ];
      forSystems = f: nixpkgs.lib.genAttrs systems (system:
        let
          pkgs = import nixpkgs {
            inherit system;
            overlays = [ rust-overlay.overlays.default ];
          };
          # Keep in step with rust-version in Cargo.toml. To upgrade, bump both
          # (and `nix flake update rust-overlay` if it lacks the new release).
          rustBin = pkgs.rust-bin.stable."1.100.0";
        in
        f pkgs {
          # One toolchain for the package, the checks and the dev shell. It
          # leaves out rust-src: with the std sources in its sysroot, rustc
          # writes their store paths into panic locations, and the binaries
          # then keep this whole toolchain (~2 GiB) as a runtime dependency.
          rust = rustBin.minimal.override { extensions = [ "clippy" "rustfmt" ]; };
          # For the dev shell's rust-analyzer only.
          inherit (rustBin) rust-analyzer rust-src;
        });
    in
    {
      # Built with the same toolchain as the dev shell and the checks, so the
      # system gets exactly what was tested. Consumers should not make this
      # input follow their nixpkgs: that swaps in their (possibly older) rustc.
      packages = forSystems (pkgs: { rust, ... }: {
        # disallowedReferences fails the build if the binaries would keep the
        # toolchain at runtime again.
        default = (pkgs.callPackage ./package.nix {
          rustPlatform = pkgs.makeRustPlatform { cargo = rust; rustc = rust; };
        }).overrideAttrs { disallowedReferences = [ rust ]; };
      });

      devShells = forSystems (pkgs: { rust, rust-analyzer, rust-src }: {
        default = pkgs.mkShell {
          nativeBuildInputs = [ rust rust-analyzer pkgs.pkg-config pkgs.cargo-mutants pkgs.weston ];
          buildInputs = [ pkgs.gtk4 ];
          # rust-analyzer finds the std sources here, outside rustc's sysroot.
          RUST_SRC_PATH = "${rust-src}/lib/rustlib/src/rust/library";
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
      checks = forSystems (pkgs: { rust, ... }:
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
          # The derivation consumers install, including its test run (with the
          # GTK suite under headless Weston).
          package = self.packages.${pkgs.stdenv.hostPlatform.system}.default;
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

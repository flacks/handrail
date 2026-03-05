{
  description = "myo-mouse: Myo armband → Linux virtual mouse daemon";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixpkgs-unstable";
    flake-parts.url = "github:hercules-ci/flake-parts";
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
    crane.url = "github:ipetkov/crane";
  };

  outputs =
    inputs@{ flake-parts, ... }:
    flake-parts.lib.mkFlake { inherit inputs; } {
      systems = [
        "x86_64-linux"
        "aarch64-linux"
      ];

      perSystem =
        {
          pkgs,
          system,
          lib,
          ...
        }:
        let
          rustToolchain = pkgs.rust-bin.stable.latest.default.override {
            extensions = [
              "rust-src"
              "rust-analyzer"
              "clippy"
            ];
          };

          craneLib = (inputs.crane.mkLib pkgs).overrideToolchain rustToolchain;

          # System dependencies required by bluer (D-Bus) and evdev (linux headers)
          nativeBuildInputs = with pkgs; [
            pkg-config
          ];

          buildInputs = with pkgs; [
            dbus
          ];

          src = craneLib.cleanCargoSource ./.;

          commonArgs = {
            inherit src nativeBuildInputs buildInputs;
          };

          # Build just the dependencies (for caching)
          cargoArtifacts = craneLib.buildDepsOnly commonArgs;

          # Build the final binary
          myo-mouse = craneLib.buildPackage (
            commonArgs
            // {
              inherit cargoArtifacts;
            }
          );
        in
        {
          _module.args.pkgs = import inputs.nixpkgs {
            inherit system;
            overlays = [ inputs.rust-overlay.overlays.default ];
          };

          packages.default = myo-mouse;

          devShells.default = pkgs.mkShell {
            inherit nativeBuildInputs buildInputs;

            packages = [
              rustToolchain

              # BLE debugging
              pkgs.bluez # bluetoothctl, btmon, gatttool
              pkgs.bluez-tools # bt-device, bt-adapter, etc.

              # Input device debugging
              pkgs.evtest # inspect /dev/input/eventN
              pkgs.libevdev # evemu-describe

              # Cargo dev tools
              pkgs.cargo-watch # `cargo watch -x run`
              pkgs.cargo-expand # macro expansion
            ];

            # Ensure dbus library is on the linker path
            PKG_CONFIG_PATH = "${pkgs.dbus.dev}/lib/pkgconfig";

            # Helpful hints on shell entry
            shellHook = ''
              echo ""
              echo "myo-mouse dev shell"
              echo "-------------------"
              echo "  cargo watch -x 'run -- --help'    rebuild & run on save"
              echo "  sudo btmon                         sniff raw BLE traffic"
              echo "  bluetoothctl                       pair / inspect Myo"
              echo "  sudo evtest                        list/inspect uinput devices"
              echo "  cargo test                         run unit tests"
              echo ""
              echo "Groups needed (one-time nixos-rebuild):"
              echo "  uinput    for /dev/uinput access"
              echo "  bluetooth for D-Bus BlueZ access"
              echo ""
            '';
          };

          checks = {
            inherit myo-mouse;

            clippy = craneLib.cargoClippy (
              commonArgs
              // {
                inherit cargoArtifacts;
                cargoClippyExtraArgs = "--all-targets -- -D warnings";
              }
            );

            fmt = craneLib.cargoFmt {
              inherit src;
            };
          };
        };

      flake = {
        # NixOS module for running as a systemd user service (optional, for later)
        nixosModules.myo-mouse = import ./nixos/module.nix;
      };
    };
}

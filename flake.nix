{
  description = "handrail: Unified Myo and Leap spatial input daemon";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixpkgs-unstable";
    flake-parts.url = "github:hercules-ci/flake-parts";
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
    crane.url = "github:ipetkov/crane";
    treefmt-nix = {
      url = "github:numtide/treefmt-nix";
      inputs.nixpkgs.follows = "nixpkgs";
    };
    git-hooks = {
      url = "github:cachix/git-hooks.nix";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs =
    inputs@{ flake-parts, self, ... }:
    flake-parts.lib.mkFlake { inherit inputs; } {
      systems = [
        "x86_64-linux"
        "aarch64-linux"
      ];

      imports = [
        inputs.treefmt-nix.flakeModule
        inputs.git-hooks.flakeModule
      ];

      perSystem =
        {
          config,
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
              "rustfmt"
            ];
          };

          craneLib = (inputs.crane.mkLib pkgs).overrideToolchain rustToolchain;

          # System dependencies required by bluer (D-Bus), evdev (linux
          # headers), and capnpc (capnp schema compiler).
          nativeBuildInputs = with pkgs; [
            pkg-config
            capnproto
            llvmPackages.libclang
          ];

          buildInputs = with pkgs; [
            dbus
          ];

          gtkNativeBuildInputs = with pkgs; [
            wrapGAppsHook4
          ];

          gtkBuildInputs = with pkgs; [
            gtk4
            libadwaita
          ];

          libclangPath = "${pkgs.llvmPackages.libclang.lib}/lib";
          bindgenExtraClangArgs = "-I${pkgs.linuxHeaders}/include -I${pkgs.glibc.dev}/include";
          fontconfigFile = pkgs.writeText "handrail-fonts.conf" ''
            <?xml version="1.0"?>
            <!DOCTYPE fontconfig SYSTEM "urn:fontconfig:fonts.dtd">
            <fontconfig>
              <dir>${pkgs.adwaita-fonts}</dir>
              <dir>${pkgs.dejavu_fonts}</dir>
              <dir prefix="xdg">fonts</dir>
              <cachedir prefix="xdg">fontconfig</cachedir>
              <match target="pattern">
                <test name="family" compare="eq"><string>sans</string></test>
                <edit name="family" mode="assign" binding="strong"><string>Adwaita Sans</string></edit>
              </match>
              <match target="pattern">
                <test name="family" compare="eq"><string>serif</string></test>
                <edit name="family" mode="assign" binding="strong"><string>DejaVu Serif</string></edit>
              </match>
              <match target="pattern">
                <test name="family" compare="eq"><string>monospace</string></test>
                <edit name="family" mode="assign" binding="strong"><string>Adwaita Mono</string></edit>
              </match>
              <match target="font">
                <edit name="antialias" mode="assign"><bool>true</bool></edit>
                <edit name="hinting" mode="assign"><bool>true</bool></edit>
                <edit name="hintstyle" mode="assign"><const>hintslight</const></edit>
                <edit name="rgba" mode="assign"><const>none</const></edit>
                <edit name="lcdfilter" mode="assign"><const>lcddefault</const></edit>
              </match>
            </fontconfig>
          '';

          # craneLib.cleanCargoSource keeps only Rust/Cargo files; build.rs
          # also needs the Cap'n Proto schema.
          src = lib.cleanSourceWith {
            src = ./.;
            filter = path: type: (lib.hasSuffix ".capnp" path) || (craneLib.filterCargoSources path type);
            name = "source";
          };

          commonArgs = {
            inherit src nativeBuildInputs buildInputs;
            LIBCLANG_PATH = libclangPath;
            BINDGEN_EXTRA_CLANG_ARGS = bindgenExtraClangArgs;
          };

          cargoArtifacts = craneLib.buildDepsOnly commonArgs;

          cargoArtifactsGui = craneLib.buildDepsOnly (
            commonArgs
            // {
              cargoExtraArgs = "--features gui";
              nativeBuildInputs = commonArgs.nativeBuildInputs ++ gtkNativeBuildInputs;
              buildInputs = commonArgs.buildInputs ++ gtkBuildInputs;
            }
          );

          handrail = craneLib.buildPackage (
            commonArgs
            // {
              inherit cargoArtifacts;
              cargoExtraArgs = "--bin handrail";
            }
          );

          handrail-leap-replay = craneLib.buildPackage (
            commonArgs
            // {
              inherit cargoArtifacts;
              cargoExtraArgs = "--bin handrail-leap-replay";
              meta.mainProgram = "handrail-leap-replay";
            }
          );

          handrail-gui = pkgs.runCommand "handrail-gui" { } ''
            mkdir -p $out/bin
            ln -s ${handrail-with-gui}/bin/handrail-gui $out/bin/handrail-gui
            ln -s ${handrail}/bin/handrail $out/bin/handrail
          '';

          handrail-with-gui = craneLib.buildPackage (
            commonArgs
            // {
              cargoArtifacts = cargoArtifactsGui;
              cargoExtraArgs = "--features gui --bin handrail-gui";
              nativeBuildInputs = commonArgs.nativeBuildInputs ++ gtkNativeBuildInputs;
              buildInputs = commonArgs.buildInputs ++ gtkBuildInputs;
              preFixup = ''
                gappsWrapperArgs+=(--set FONTCONFIG_FILE "${fontconfigFile}")
              '';
            }
          );
        in
        {
          _module.args.pkgs = import inputs.nixpkgs {
            inherit system;
            overlays = [ inputs.rust-overlay.overlays.default ];
          };

          # ── nix fmt ──────────────────────────────────────────────────────
          # Single source of truth for repo formatting. The `rustfmt` field
          # is bound to *our* rust-overlay toolchain so `nix fmt` and
          # `nix develop -c rustfmt` produce byte-identical output.
          treefmt = {
            projectRootFile = "flake.nix";
            programs = {
              rustfmt = {
                enable = true;
                package = rustToolchain;
                # Edition pinned to match Cargo.toml. cargo fmt reads the
                # package edition; treefmt's standalone rustfmt does not, so
                # they must be told the same value or import sort diverges.
                edition = "2024";
              };
              nixfmt.enable = true; # the modern nixfmt (rfc-style)
              taplo.enable = true; # TOML formatter for Cargo.toml etc.
              prettier = {
                enable = true;
                includes = [
                  "*.md"
                  "*.json"
                  "*.yaml"
                  "*.yml"
                ];
              };
            };
            settings.global.excludes = [
              "Cargo.lock"
              "flake.lock"
              "target/**"
              "*.capnp" # capnp has no formatter; keep hand-aligned
              "transcript.md" # prettier mangles code blocks inside it
              "myo.json" # hardware-specific, not source
            ];
          };

          # ── pre-commit hooks ─────────────────────────────────────────────
          # Pre-commit is the *fast* gate (formatting, sanity checks) that
          # runs on every commit without needing the full Nix build env.
          # The deeper gates (clippy, build, tests) live in `nix flake check`
          # where capnproto, dbus, and pkg-config are properly set up.
          pre-commit = {
            check.enable = true;
            settings = {
              hooks = {
                # Reuse treefmt as the formatter hook so the bytes-on-disk
                # rule is the same one `nix fmt` enforces.
                treefmt = {
                  enable = true;
                  package = config.treefmt.build.wrapper;
                };
                # Sanity checks for non-Rust files.
                check-toml.enable = true;
                check-yaml.enable = true;
                check-merge-conflicts.enable = true;
                end-of-file-fixer = {
                  enable = true;
                  excludes = [
                    "transcript\\.md"
                    "myo\\.json"
                    "vendor/.*" # vendored upstream sources — keep verbatim
                  ];
                };
                trim-trailing-whitespace = {
                  enable = true;
                  excludes = [
                    "transcript\\.md"
                    "myo\\.json"
                    "vendor/.*" # vendored upstream sources — keep verbatim
                  ];
                };
              };
            };
          };

          # ── packages ─────────────────────────────────────────────────────
          packages = {
            default = handrail;
            daemon = handrail;
            gui = handrail-gui;
            replay = handrail-leap-replay;
          };

          # ── dev shell ────────────────────────────────────────────────────
          devShells.default = pkgs.mkShell {
            nativeBuildInputs = nativeBuildInputs ++ gtkNativeBuildInputs ++ [ config.treefmt.build.wrapper ];
            buildInputs = buildInputs ++ gtkBuildInputs;

            packages = [
              rustToolchain

              # BLE debugging
              pkgs.bluez # bluetoothctl, btmon, gatttool
              pkgs.bluez-tools # bt-device, bt-adapter, etc.

              # Input device debugging
              pkgs.evtest # inspect /dev/input/eventN
              pkgs.libevdev # evemu-describe
              pkgs.v4l-utils # v4l2-ctl for Leap Motion raw frame debugging

              # Cargo dev tools
              pkgs.cargo-watch
              pkgs.cargo-expand

              # Headless GTK smoke testing
              pkgs.xvfb-run
            ];

            PKG_CONFIG_PATH = "${pkgs.dbus.dev}/lib/pkgconfig";
            LIBCLANG_PATH = libclangPath;
            BINDGEN_EXTRA_CLANG_ARGS = bindgenExtraClangArgs;
            FONTCONFIG_FILE = fontconfigFile;
            shellHook = ''
              # Install git-hooks into .git/hooks once per checkout. Idempotent.
              ${config.pre-commit.installationScript}


              echo ""
              echo "handrail dev shell"
              echo "------------------"
              echo "  nix fmt                            format the whole tree"
              echo "  nix flake check                    run pre-commit + clippy + tests"
              echo "  cargo watch -x 'run -- --help'     rebuild & run on save"
              echo "  cargo test --features 'gui tui'    run all unit tests"
              echo "  xvfb-run cargo run --features gui --bin handrail-gui -- --smoke-test"
              echo ""
              echo "  sudo btmon                         sniff raw BLE traffic"
              echo "  bluetoothctl                       pair / inspect Myo"
              echo "  sudo evtest                        list/inspect uinput devices"
              echo ""
              echo "Groups needed (one-time nixos-rebuild):"
              echo "  uinput    for /dev/uinput access"
              echo "  bluetooth for D-Bus BlueZ access"
              echo ""
            '';
          };

          # ── checks ───────────────────────────────────────────────────────
          # `nix flake check` runs all of these in parallel.
          checks = {
            inherit handrail;

            clippy = craneLib.cargoClippy (
              commonArgs
              // {
                inherit cargoArtifacts;
                cargoClippyExtraArgs = "--all-targets -- -D warnings";
              }
            );

            clippyGui = craneLib.cargoClippy (
              commonArgs
              // {
                cargoArtifacts = cargoArtifactsGui;
                cargoClippyExtraArgs = "--features gui --lib --bin handrail-gui -- -D warnings";
                nativeBuildInputs = commonArgs.nativeBuildInputs ++ gtkNativeBuildInputs;
                buildInputs = commonArgs.buildInputs ++ gtkBuildInputs;
              }
            );

            fmt = craneLib.cargoFmt {
              inherit src;
            };

            nixosModule =
              let
                evaluated = inputs.nixpkgs.lib.nixosSystem {
                  system = pkgs.system;
                  specialArgs = {
                    inputs = inputs // {
                      handrail = self;
                    };
                  };
                  modules = [
                    self.nixosModules.handrail
                    {
                      module.handrail = {
                        enable = true;
                        user = "jean";
                      };
                      users.users.jean = {
                        home = "/home/jean";
                        isNormalUser = true;
                      };
                    }
                  ];
                };
                serviceConfig = evaluated.config.systemd.user.services.handrail.serviceConfig;
                readWritePaths = serviceConfig.ReadWritePaths or [ ];
              in
              assert lib.elem "%t" readWritePaths;
              assert lib.elem "%h/.config" readWritePaths;
              pkgs.runCommand "handrail-nixos-module-check" { } ''
                touch $out
              '';
          };
        };

      flake = {
        nixosModules.handrail = import ./nixos/module.nix;

        # ── Hydra CI ─────────────────────────────────────────────────────
        # Linux x86_64 only — bluer pulls in BlueZ and GTK GUI packaging is
        # validated only on this target. Each entry is what Hydra builds and
        # reports on. Constrained the values to a single system to match.
        hydraJobs = {
          daemon.x86_64-linux = self.packages.x86_64-linux.daemon;
          gui.x86_64-linux = self.packages.x86_64-linux.gui;
          # Fan the individual `nix flake check` outputs (clippy / fmt /
          # build / pre-commit) out so Hydra reports each independently.
          checks.x86_64-linux = self.checks.x86_64-linux;
        };
      };
    };
}

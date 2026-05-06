# NixOS module for myo-mouse as a systemd user service.
#
# Usage in your NixOS configuration:
#
#   imports = [ inputs.myo-mouse.nixosModules.myo-mouse ];
#   module.myo-mouse.enable = true;
#   module.myo-mouse.user = "jean";
#   module.myo-mouse.touchpadTapToClick = true;  # 1/2/3-finger = L/R/M click
#
# One-time system requirements (auto-applied when this module is enabled):
#   hardware.uinput.enable = true;
#   users.users.<you>.extraGroups = [ "uinput" "bluetooth" ];
#
# Tandem-input model:
#   The Myo drives the cursor (motion). The laptop touchpad drives clicks via
#   libinput tap-to-click — 1-finger = LMB, 2-finger = RMB, 3-finger = MMB.
#   Both feed the same global pointer, so tapping the touchpad clicks at
#   wherever the Myo last steered. This is far faster than waiting for the
#   Myo's pose classifier.
{
  config,
  lib,
  pkgs,
  inputs,
  ...
}:

let
  cfg = config.module.myo-mouse;
in
{
  options.module.myo-mouse = {
    enable = lib.mkEnableOption "myo-mouse Myo armband daemon";

    user = lib.mkOption {
      type = lib.types.str;
      description = "User account to run the daemon as (must be in uinput + bluetooth groups).";
    };

    configFile = lib.mkOption {
      type = lib.types.nullOr lib.types.path;
      default = null;
      description = "Path to a myo-mouse TOML config file. If null, uses built-in defaults.";
    };

    deviceAddress = lib.mkOption {
      type = lib.types.nullOr lib.types.str;
      default = null;
      example = "C1:A1:02:AB:CD:EF";
      description = "Bluetooth address of the Myo armband. If null, auto-discovers.";
    };

    logLevel = lib.mkOption {
      type = lib.types.str;
      default = "info";
      description = "Log verbosity: error, warn, info, debug, trace.";
    };

    touchpadTapToClick = lib.mkOption {
      type = lib.types.bool;
      default = true;
      description = ''
        Enable libinput tap-to-click on touchpads with 1-finger = left,
        2-finger = right, 3-finger = middle. This is the recommended setup
        for the tandem-input model where the Myo drives the cursor and the
        touchpad drives clicks. Disable if you have an existing libinput
        configuration you want to keep.
      '';
    };

    installGui = lib.mkOption {
      type = lib.types.bool;
      default = false;
      description = ''
        Install the iced calibration GUI (`myo-mouse-gui`) into the user's
        environment. Off by default to keep the closure small.
      '';
    };
  };

  config = lib.mkIf cfg.enable {
    # Ensure uinput is available
    hardware.uinput.enable = true;

    # Ensure the user is in the required groups
    users.users.${cfg.user}.extraGroups = lib.mkAfter [
      "uinput"
      "bluetooth"
    ];

    # Tandem-input touchpad config — make taps issue real button events. Two
    # paths: services.libinput.touchpad (NixOS abstraction) and a raw udev
    # rule fallback for Wayland compositors that bypass the NixOS option.
    services.libinput = lib.mkIf cfg.touchpadTapToClick {
      enable = lib.mkDefault true;
      touchpad = {
        tapping = true;
        # 1f=L, 2f=R, 3f=M — the only mapping libinput supports here. The
        # alternative ("lmr") puts middle on 2-finger which is less ergonomic
        # for tandem input (right-click is used much more often).
        tappingButtonMap = "lrm";
        # Tap-and-drag matches normal touchpad UX so dragging files still works.
        tappingDragLock = true;
      };
    };

    environment.systemPackages = lib.optionals cfg.installGui [
      (inputs.myo-mouse.packages.${pkgs.system}.default.overrideAttrs (_: {
        # The GUI binary requires the `gui` cargo feature.
        cargoExtraArgs = "--features gui";
      }))
    ];

    # Systemd user service
    systemd.user.services.myo-mouse = {
      description = "myo-mouse: Myo armband virtual mouse daemon";
      wantedBy = [ "graphical-session.target" ];
      after = [
        "graphical-session.target"
        "bluetooth.target"
      ];
      partOf = [ "graphical-session.target" ];

      serviceConfig = {
        Type = "simple";
        Restart = "on-failure";
        RestartSec = "5s";

        ExecStart =
          let
            args = lib.concatStringsSep " " (
              [ "--log-level ${cfg.logLevel}" ]
              ++ lib.optional (cfg.configFile != null) "--config ${cfg.configFile}"
              ++ lib.optional (cfg.deviceAddress != null) "--device ${cfg.deviceAddress}"
            );
          in
          "${inputs.myo-mouse.packages.${pkgs.system}.default}/bin/myo-mouse ${args}";

        # Security hardening. Keep RuntimeDirectory writable so the IPC socket
        # at $XDG_RUNTIME_DIR/myo-mouse.sock can be created.
        NoNewPrivileges = true;
        ProtectSystem = "strict";
        ProtectHome = "read-only";
        PrivateTmp = true;
        PrivateNetwork = false; # needs Bluetooth
        RuntimeDirectory = "myo-mouse";
      };
    };
  };
}

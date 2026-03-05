# NixOS module for myo-mouse as a systemd user service.
#
# Usage in your NixOS configuration (e.g. system/machine/racecar/default.nix):
#
#   imports = [ inputs.myo-mouse.nixosModules.myo-mouse ];
#   module.myo-mouse.enable = true;
#   module.myo-mouse.user = "jean";
#
# One-time system requirements (add to racecar NixOS config):
#   hardware.uinput.enable = true;
#   users.users.jean.extraGroups = [ "uinput" "bluetooth" ];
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
  };

  config = lib.mkIf cfg.enable {
    # Ensure uinput is available
    hardware.uinput.enable = true;

    # Ensure the user is in the required groups
    users.users.${cfg.user}.extraGroups = lib.mkAfter [
      "uinput"
      "bluetooth"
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

        # Security hardening
        NoNewPrivileges = true;
        ProtectSystem = "strict";
        ProtectHome = "read-only";
        PrivateTmp = true;
        PrivateNetwork = false; # needs Bluetooth
      };
    };
  };
}

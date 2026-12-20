{
  pkgs,
  lib,
  config,
  inputs,
  ...
}: let
  cfg = config.machine;
  nixTelemetryOptOut = {
    DETSYS_IDS_TELEMETRY = "disabled";
    NIX_SENTRY_ENDPOINT = "";
  };
in {
  imports = [
    inputs.nix-snapd.nixosModules.default

    ./ai.nix
    ./cpu.nix
    ./desktop
    ./docker.nix
    ./gpu.nix
    ./greeter.nix
    ./moonlight-kiosk.nix
    ./postgres.nix
    ./server
    ./ssh.nix
    ./webcam.nix
    ./standard.nix
  ];
  options = with lib; let
    colorOption = mkOption {
      type = types.str;
    };
  in {
    machine = {
      linux = mkOption {
        type = types.bool;
      };
      server = mkOption {
        type = types.bool;
        default = false;
      };
      cpuArch = mkOption {
        type = types.nullOr types.str;
        default = null;
      };
      user = {
        name = mkOption {
          type = types.str;
        };
        email = mkOption {
          type = types.str;
        };
      };

      hostname = mkOption {
        type = types.str;
      };

      boot = mkOption {
        type = types.nullOr types.str;
        default = "/boot";
        description = "The path to the boot dir";
      };

      hardware = mkOption {
        type = types.path;
        description = "Path to the hardware-configuration.nix file";
      };

      wm = {
        hyprland.enable = mkEnableOption "Enable hyprland";
      };

      colorscheme.name = mkOption {
        type = types.str;
      };
      colorscheme.base00 = colorOption;
      colorscheme.base01 = colorOption;
      colorscheme.base02 = colorOption;
      colorscheme.base03 = colorOption;
      colorscheme.base04 = colorOption;
      colorscheme.base05 = colorOption;
      colorscheme.base06 = colorOption;
      colorscheme.base07 = colorOption;
      colorscheme.base08 = colorOption;
      colorscheme.base09 = colorOption;
      colorscheme.base0A = colorOption;
      colorscheme.base0B = colorOption;
      colorscheme.base0C = colorOption;
      colorscheme.base0D = colorOption;
      colorscheme.base0E = colorOption;
      colorscheme.base0F = colorOption;

      wallpapers = mkOption {
        type = types.list;
      };

      displays = mkOption {
        type = types.listOf {
          name = mkOption {
            type = types.str;
            description = "The name of the display";
          };
          resolution = mkOption {
            type = types.str;
            example = "1920x1080";
          };
          position = mkOption {
            type = types.str;
            example = "0x0";
          };
          refreshRate = mkOption {
            type = types.int;
            example = 60;
          };
          scale = mkOption {
            type = types.int;
            default = 1;
          };
          oled = mkOption {
            type = types.bool;
            default = false;
          };
          auxiliary = mkOption {
            type = types.bool;
            default = false;
          };
        };
      };
    };
  };

  config = {
    time.timeZone = "Europe/London";

    # Metadata about the flake source this generation was built from.
    # Stable location: /etc/flake-generation.json. Because it's part of the
    # system closure, each generation (and rollback) carries its own copy.
    environment.etc."flake-generation.json".text = let
      self = inputs.self;
      dirty = !(self ? rev);
    in
      builtins.toJSON {
        flake_hash =
          if dirty
          then lib.removeSuffix "-dirty" (self.dirtyRev or "unknown")
          else self.rev;
        inherit dirty;
        flake_contents = self.narHash;
      };

    # Also surface the revision in `nixos-version --json` (configurationRevision).
    system.configurationRevision = inputs.self.rev or inputs.self.dirtyRev or null;

    console.keyMap = "uk";


    environment.systemPackages = with pkgs; [
      git
      curl
      vim
      networkmanager
      jq
      unixtools.ifconfig
    ];

    programs._1password.enable = true;
    programs.nix-ld.enable = true;

    security.sudo.package = pkgs.sudo.override {withInsults = true;};
    
    programs.ssh.extraConfig = ''
      Host router
        User root
      Host cudy-ap
        HostName 192.168.1.4
        User root
    '';

    nixpkgs.config.allowUnfree = true;
    nixpkgs.config.permittedInsecurePackages = [
      "electron-39.8.10"
    ];

    # Determinate Nix reads these opt-outs from the environment, not nix.conf.
    environment.sessionVariables = nixTelemetryOptOut;
    systemd.services.nix-daemon.environment = nixTelemetryOptOut;

    nix = {
      registry.nixpkgs.flake = inputs.nixpkgs;

      extraOptions = ''
        experimental-features = nix-command flakes
      '';

      settings = {
        trusted-users = ["root" "@wheel" "cameron"];
        connect-timeout = 3;
        trusted-public-keys = [
          "mini:DD2Jy+6Pb/gCpgACueQupEUUAl0cpzTy5zff94KIZxk="
        ];
        system-features =
          []
          ++ (lib.optionals (cfg.cpuArch == "znver5") ["gccarch-znver5"])
          ++ (lib.optionals (cfg.cpuArch == "alderlake") ["gccarch-alderlake"]);
      };
    };
  };
}

{inputs}: let
  mkSystem = {
    system,
    spec ? {},
    homeManager ? true,
    optimizations ? true,
    modules ? [],
    homeModules ? [],
    extraOverlays ? [],
  }: let
    overlays =
      (import ../overlays {
        inherit inputs optimizations;
        arch = spec.cpuArch or null;
      })
      ++ extraOverlays;

    machine = spec;

    specialArgs = {
      inherit inputs;
      inherit machine;
    };
  in
    inputs.nixpkgs.lib.nixosSystem {
      inherit system;
      inherit specialArgs;

      modules =
        modules
        ++ [
          inputs.determinate.nixosModules.default
          ./common.nix
          {
            inherit machine;
            nixpkgs.overlays = overlays;
          }
        ]
        ++ (inputs.nixpkgs.lib.optionals homeManager [
          inputs.home-manager.nixosModules.default
          {
            home-manager.useGlobalPkgs = true;
            home-manager.users.cameron = import ../home;
            home-manager.extraSpecialArgs = specialArgs;
            home-manager.backupFileExtension = "backup";
          }
          {
            home-manager.users.cameron = {
              imports = homeModules;
            };
          }
        ]);
    };
in {
  framework = mkSystem {
    system = "x86_64-linux";
    spec = import ./machines/specs/thinkpad.nix {inherit inputs;};
    homeModules = [
      {
        home.stateVersion = "25.05";
      }
    ];
    modules = [
      # inputs.nixos-hardware.nixosModules.framework-amd-ai-300-series
      ./hardware/framework.nix
      ({lib, ...}: {
        system.stateVersion = "25.05";
        services'.standardMachine.enable = true;
        services'.standardMachine.zenKernel = false;
        # gpu'.arch = "zen5";
        hardware'.cpuArch = "znver5";

        boot.loader.efi.efiSysMountPoint = "/boot";

        networking.hostName = "framework";
        services.tailscale.enable = true;
        programs.coolercontrol.enable = lib.mkForce false;
        services.snap.enable = lib.mkForce false;
        services.postgresql.enable = lib.mkForce false;

        programs.steam.enable = true;
        programs.steam.gamescopeSession.enable = true;
        programs.gamescope.enable = true;

        programs'.niri.enable = true;
        services'.desktop.isLaptop = true;
        services'.desktop.displays = with import ./machines/displays.nix; [
          frameworkBuiltin
          (rog
            // {
              name = "DP-10";
              refreshRate = 143.985;
            })
        ];
      })
    ];
  };
  fast = mkSystem {
    system = "x86_64-linux";
    homeModules = [
      {
        home.stateVersion = "25.05";

        programs'.deployment-tools.enable = true;
      }
    ];
    modules = [
      ./hardware/fast.nix
      ./mt7927-bt-firmware.nix
      ../ext/bolt_scroll
      ({config, ...}: {
        system.stateVersion = "25.05";
        services'.standardMachine.enable = true;
        services'.standardMachine.zenKernel = false;
        gpu'.arch = "zen5";
        hardware'.cpuArch = "znver5";

        boot.loader.efi.efiSysMountPoint = "/boot";
        boot.binfmt.emulatedSystems = ["aarch64-linux"];


        networking.hostName = "fast";

        programs'.niri.enable = true;
        services'.desktop.isLaptop = false;
        services'.desktop.displays = with import ./machines/displays.nix; [
          alien
          rog
          edge
        ];

        networking.firewall.allowedTCPPorts = [ 8080 ];

        services.tailscale.enable = true;
        # Use ordinary OpenSSH over the tailnet, not a global port 22 rule.
        services.openssh = {
          enable = true;
          openFirewall = false;
          settings = {
            AuthenticationMethods = "publickey";
            PasswordAuthentication = false;
            KbdInteractiveAuthentication = false;
            PermitRootLogin = "no";
            AllowUsers = ["cameron"];
          };
        };
        networking.firewall.interfaces.${config.services.tailscale.interfaceName}.allowedTCPPorts =
          config.services.openssh.ports;

        programs.steam.enable = true;

        services'.bolt-scroll.enable = true;
      })
    ];
  };
  thinkchad = mkSystem {
    system = "x86_64-linux";
    spec = import ./machines/specs/thinkpad.nix {inherit inputs;};
    homeModules = [
      {
        home.stateVersion = "24.11";
      }
    ];
    modules = [
      ./hardware/thinkpad.nix
      {
        system.stateVersion = "24.11";
        services'.standardMachine.enable = true;
        services'.standardMachine.zenKernel = true;
        gpu'.arch = "intel";

        boot.loader.efi.efiSysMountPoint = "/boot";

        networking.hostName = "thinkchad";

        programs'.niri.enable = true;
        services'.desktop.isLaptop = true;
        services'.desktop.displays = with import ./machines/displays.nix; [
          thinkpadBuiltin
          (rog
            // {
              name = "DP-6";
              refreshRate = 60;
            })
        ];

        programs.steam.enable = true;
      }
    ];
  };

  mini = mkSystem {
    system = "x86_64-linux";
    spec = import ./machines/specs/mini.nix {inherit inputs;};
    homeModules = [
      ({lib, ...}: {
        home.stateVersion = "25.11";
        programs'.deployment-tools.enable = true;

        # temporary workaround
        programs.obs-studio.enable = lib.mkForce false;
        programs.firefox.enable = lib.mkForce false;
        programs.qutebrowser.enable = lib.mkForce false;
        programs.ghostty.enable = lib.mkForce false;
        programs.kitty.enable = lib.mkForce false;
        programs.alacritty.enable = lib.mkForce false;
      })
    ];
    modules = [
      ./hardware/mini2.nix
      ({lib, ...}: {
        system.stateVersion = "24.11";
        services'.standardMachine.enable = true;
        services'.standardMachine.zenKernel = true;
        # gpu'.arch = "zen5";

        boot.binfmt.emulatedSystems = ["aarch64-linux"];

        networking.hostName = "mini";

        services'.jellyfin.enable = true;
        services'.immich.enable = true;
        services'.home-assistant.enable = true;
        services'.ai.enable = true;
        services'.adguardhome.enable = true;
        services'.ntopng.enable = true;
        services'.openssh.enable = true;
        services'.reverse-proxy.enable = true;
        services'.moonlight-kiosk.enable = true;

        services.librespeed = {
          enable = true;
          downloadIPDB = false;
          frontend = {
            enable = true;
            contactEmail = "";
            settings = {
              telemetry_level = "disabled";
              getIp_ispInfo = false;
            };
            servers = [
              {
                name = "mini";
                server = "http://mini:8989/";
              }
            ];
          };
        };
        networking.firewall.allowedTCPPorts = [8989];

        # Prevent external requests even if LibreSpeed's defaults change.
        systemd.services.librespeed.serviceConfig = {
          IPAddressDeny = "any";
          IPAddressAllow = [
            "localhost"
            "10.0.0.0/8"
            "172.16.0.0/12"
            "192.168.0.0/16"
            "fc00::/7"
            "fe80::/10"
          ];
        };

        programs.ssh.extraConfig = ''
          Host pi
            ForwardAgent yes
        '';

        # temporary workaround
        programs.coolercontrol.enable = lib.mkForce false;

        users.users."cameron" = {
          isNormalUser = true;
          extraGroups = [
            "wheel"
            "networkmanager"
          ];
        };

      })
    ];
  };

  pi = mkSystem {
    system = "aarch64-linux";
    homeManager = false;
    extraOverlays = [
      # rpi kernel has some missing kernel modules - build fails without this
      (final: super: {
        makeModulesClosure = x: super.makeModulesClosure (x // {allowMissing = true;});
      })
    ];
    modules = [
      ./hardware/pi.nix
      inputs.nixos-hardware.nixosModules.raspberry-pi-4
      {
        system.stateVersion = "25.11";

        networking.hostName = "pi";
        networking.wireless.enable = false;

        users.users."cameron" = {
          isNormalUser = true;
          extraGroups = [
            "wheel"
            "networkmanager"
            "video"
          ];
          openssh.authorizedKeys.keys = [
            "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAII0+Mt9HeGZy7gpWXEn4WABPWO4jAWR3r24wlhW8bsIh cameron@mini"
          ];
        };

        users.users.root.initialHashedPassword = "";

        security.pam.sshAgentAuth.enable = true;
        security.pam.services.sshAgentAuth.enable = true;
        services'.openssh.enable = true;
        services'.adguardhome.enable = true;

        programs.neovim.enable = true;
      }
    ];
  };
}

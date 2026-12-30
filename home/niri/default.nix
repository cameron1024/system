{
  pkgs,
  lib,
  config,
  nixosConfig,
  inputs,
  ...
}:
with lib;
let
  popupMode = true;
  shellCall = method: ''spawn "gdbus" "call" "--session" "--dest" "org.myshell.Shell" "--object-path" "/org/myshell/Shell" "--method" "org.myshell.Shell.${method}"'';

  # Keep hardware controls working even without the bar. `--` protects negative steps.
  hardwareBinds = ''
    XF86AudioRaiseVolume allow-when-locked=true allow-inhibiting=false { ${shellCall "Adjust"} "--" "volume" "1"; }
    XF86AudioLowerVolume allow-when-locked=true allow-inhibiting=false { ${shellCall "Adjust"} "--" "volume" "-1"; }
    XF86AudioMute allow-when-locked=true allow-inhibiting=false repeat=false { ${shellCall "Activate"} "volume"; }
    Shift+XF86AudioRaiseVolume allow-when-locked=true allow-inhibiting=false { ${shellCall "Adjust"} "--" "microphone" "1"; }
    Shift+XF86AudioLowerVolume allow-when-locked=true allow-inhibiting=false { ${shellCall "Adjust"} "--" "microphone" "-1"; }
    Shift+XF86AudioMute allow-when-locked=true allow-inhibiting=false repeat=false { ${shellCall "Activate"} "microphone"; }
    XF86MonBrightnessUp allow-when-locked=true allow-inhibiting=false { ${shellCall "Adjust"} "--" "brightness" "1"; }
    XF86MonBrightnessDown allow-when-locked=true allow-inhibiting=false { ${shellCall "Adjust"} "--" "brightness" "-1"; }
  '';

  sharedBinds = ''
    Mod+Space hotkey-overlay-title="Launcher" allow-inhibiting=false repeat=false { ${shellCall "ToggleLauncher"}; }
    Mod+Semicolon hotkey-overlay-title="Emoji" allow-inhibiting=false repeat=false { ${shellCall "ToggleLauncherMode"} "emoji"; }
    Mod+N hotkey-overlay-title="Notifications" allow-inhibiting=false repeat=false { ${shellCall "Activate"} "notifications"; }
    Mod+Shift+N hotkey-overlay-title="Do Not Disturb" allow-inhibiting=false repeat=false { ${shellCall "ToggleDoNotDisturb"}; }
    Mod+P hotkey-overlay-title="Cycle power profile" allow-inhibiting=false repeat=false { ${shellCall "Activate"} "power-profile"; }
  '';

  # Keep these available while notifications capture the keyboard.
  barBinds = ''
    Super+W hotkey-overlay-title="Wi-Fi" allow-inhibiting=false repeat=false { ${shellCall "OpenWifi"}; }
    Super+Shift+W hotkey-overlay-title="Toggle Wi-Fi" allow-inhibiting=false repeat=false { ${shellCall "ToggleWifi"}; }
    XF86AudioMedia allow-inhibiting=false repeat=false { ${shellCall "Activate"} "battery"; }
    Mod+B allow-inhibiting=false repeat=false { ${shellCall "ToggleBar"}; }
    Super+C allow-inhibiting=false repeat=false { ${shellCall "Activate"} "clock"; }
    Super+Shift+C hotkey-overlay-title="Caffeine" allow-inhibiting=false repeat=false { ${shellCall "Activate"} "caffeine"; }
    Super+M allow-inhibiting=false repeat=false { ${shellCall "Activate"} "volume"; }
  '';

  popupBinds = ''
    Mod+Shift+Ctrl+S hotkey-overlay-title="Screenshot with popup" repeat=false { screenshot; }
    Mod+B hotkey-overlay-title="System performance" allow-inhibiting=false repeat=false { ${shellCall "Activate"} "battery"; }
    Mod+C hotkey-overlay-title="Clock" allow-inhibiting=false repeat=false { ${shellCall "Activate"} "clock"; }
    Mod+Escape hotkey-overlay-title="Dismiss popup" allow-inhibiting=false repeat=false { ${shellCall "DismissPopup"}; }
    Mod allow-inhibiting=false {
        press { ${shellCall "SetPopupVisible"} "true"; }
        release { ${shellCall "SetPopupVisible"} "false"; }
    }
  '';
  myshellBinds =
    hardwareBinds
    + sharedBinds
    + (
      if popupMode
      then popupBinds
      else barBinds
    );

  # niri consumes bound keys before the layer surface sees them. Dismiss the
  # popup, but never make desktop shortcuts depend on myshell.
  desktopAction = pkgs.writeShellScript "myshell-desktop-action" ''
    ${pkgs.glib}/bin/gdbus call --session --timeout 1 --dest org.myshell.Shell \
      --object-path /org/myshell/Shell --method org.myshell.Shell.DismissPopup >/dev/null || :
    action=$1
    shift
    # DismissPopup releases input immediately, but the layer stays mapped during
    # its exit animation. Wait for niri to see it disappear before freezing the frame.
    if [[ $action == screenshot ]]; then
      for attempt in {1..20}; do
        niri msg --json layers | ${pkgs.jq}/bin/jq -e 'any(.[]; .namespace == "myshell-popup")' >/dev/null || break
        sleep 0.01
      done
    fi
    if [[ $action == spawn ]]; then
      exec "$@"
    else
      exec niri msg action "$action" -- "$@"
    fi
  '';

  # Translate the one-line desktop binds before inserting myshell's own binds.
  # Keep repeat, cooldown and titles on the niri side. The CLI takes workspace
  # numbers as strings, whereas the corresponding KDL actions use integers.
  wrapDesktopBind = line: let
    bind = builtins.match ''( *(Mod|Super)[+][^{}]*)[{] *([a-z-]+)([^;]*); *[}] *'' line;
  in
    if bind == null
    then line
    else let
      key = builtins.elemAt bind 0;
      action = builtins.elemAt bind 2;
      args = lib.trim (builtins.elemAt bind 3);
      title = lib.optionalString (!(lib.hasInfix "hotkey-overlay-title=" key)) "hotkey-overlay-title=null ";
      argv =
        if builtins.match "[0-9]+" args != null
        then builtins.toJSON args
        else args;
    in ''${key}${title}{ spawn "${desktopAction}" "${action}"${lib.optionalString (argv != "") " ${argv}"}; }'';
  desktopConfig = let
    kdl = builtins.readFile ./config.kdl;
  in
    if popupMode
    then lib.concatMapStringsSep "\n" wrapDesktopBind (lib.splitString "\n" kdl)
    else kdl;
in {
  imports = [
    ./screenshot.nix
    ../hyprland/hardware.nix
    ../desktop
  ];

  options.programs'.niri = {
    extraConfig = mkOption {
      type = types.str;
      description = "Extra .kdl config to append to the generated config";
      default = "";
    };
  };

  config = mkIf (pkgs.stdenv.hostPlatform.isLinux && (nixosConfig.programs'.niri.enable or false)) {
    services'.desktop.enable = true;
    systemd.user.services.myshell.Service.Environment = [
      "MYSHELL_POPUP=${
        if popupMode
        then "1"
        else "0"
      }"
    ];
    home.packages = with pkgs; [
      wl-clipboard
      xwayland-satellite
      material-icons
      glib
      wayscriber
      playerctl
      # Toggle gaps + window corner radius by swapping the config.kdl symlink
      # between the two Nix-generated variants. niri auto-reloads on the change
      # (it canonicalizes the watched path), and we also nudge it for zero latency.
      (writeShellScriptBin "niri-toggle-gaps" ''
        set -u
        dir="''${XDG_CONFIG_HOME:-$HOME/.config}/niri"
        cfg="$dir/config.kdl"
        gaps="$(readlink -f "$dir/config-gaps.kdl")"
        current="$(readlink -f "$cfg" 2>/dev/null || true)"
        if [ "$current" = "$gaps" ]; then
          ln -sfn "$dir/config-no-gaps.kdl" "$cfg"
        else
          ln -sfn "$dir/config-gaps.kdl" "$cfg"
        fi
        niri msg action load-config-file >/dev/null 2>&1 || true
      '')
      # Live, ephemeral GUI monitor arrangement via wlr-output-management.
      # Drag-to-arrange, applies immediately, writes no config (reverts on
      # niri restart) - exactly what we want.
      wdisplays
    ];

    home.pointerCursor = {
      enable = true;
      gtk.enable = true;
      package = pkgs.bibata-cursors;
      name = "Bibata-Modern-Classic";
    };

    # We generate two immutable config variants and let a toggle script (and the
    # activation script below) point ~/.config/niri/config.kdl at one of them.
    # config.kdl itself is intentionally NOT managed by home-manager so the
    # symlink target survives rebuilds; only the variants are regenerated.
    xdg.configFile = let
      formatDisplay = {
        name,
        resolution,
        position,
        refreshRate,
        scale,
        ...
      }:
        /*
        kdl
        */
        ''
          output "${name}" {
              mode "${toString resolution.width}x${toString resolution.height}@${toString refreshRate}"
              scale ${toString scale}
              transform "normal"
              position x=${toString position.x} y=${toString position.y}
              variable-refresh-rate
          }
        '';
      displaysConfig = map formatDisplay nixosConfig.services'.desktop.displays or [];
      baseConfig =
        /*
        kdl
        */
        ''
          ${builtins.replaceStrings ["// @myshell-binds@"] [myshellBinds] desktopConfig}
          ${lib.strings.concatMapStrings (x: x + "\n") displaysConfig}


          ${config.programs'.niri.extraConfig}
        '';
      # Flat variant: no gaps, square window corners, and no focus ring.
      # Instead of the ring, inactive windows are darkened. niri has no
      # "dark overlay" primitive, so we combine two things:
      #   1. Make the layout background opaque black (instead of transparent),
      #      so it hides the backdrop wallpaper behind windows.
      #   2. Lower inactive windows' opacity, so they blend toward that black
      #      background -- i.e. they look dimmed/darkened rather than
      #      see-through to the wallpaper.
      # Per monitor, the active window on each output stays fully opaque.
      noGapsConfig =
        builtins.replaceStrings
        [
          "gaps 24"
          "geometry-corner-radius 12"
          "background-color \"transparent\""
          "// Uncomment this line to disable the focus ring.\n        // off"
        ]
        [
          "gaps 0"
          "geometry-corner-radius 0"
          "background-color \"#000000\""
          "// Uncomment this line to disable the focus ring.\n        off"
        ]
        baseConfig
        +
        /*
        kdl
        */
        ''

          // no-gaps variant only: focus ring is disabled above; darken inactive
          // windows instead (they blend toward the opaque black background set
          // above). Lower the opacity for a stronger dim, raise it for subtler.
          // Use is-focused=false to dim all but the single globally-focused
          // window (ignores per-monitor active windows).
          window-rule {
              match is-active=false
              opacity 0.7
          }
        '';
    in {
      "niri/config-gaps.kdl".text = baseConfig;
      "niri/config-no-gaps.kdl".text = noGapsConfig;
    };

    # Default config.kdl to the gapped variant on first use (or if it goes
    # missing). Existing symlinks are left alone so the toggle state persists.
    home.activation.niriGapsDefault = lib.hm.dag.entryAfter ["writeBoundary"] ''
      cfg="''${XDG_CONFIG_HOME:-$HOME/.config}/niri/config.kdl"
      if [ ! -e "$cfg" ]; then
        run ln -sfn "$(dirname "$cfg")/config-gaps.kdl" "$cfg"
      fi
    '';
  };
}

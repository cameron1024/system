{
  pkgs,
  lib,
  ...
}: {
  config = lib.mkIf pkgs.stdenv.hostPlatform.isLinux {
    home.packages = [pkgs.brightnessctl pkgs.pulseaudio];

    wayland.windowManager.hyprland.settings = {
      exec-once = ["blueman-applet"];
      bind = [
        ",XF86MonBrightnessDown, exec, brightnessctl -n set 5%-"
        ",XF86MonBrightnessUp, exec, brightnessctl set +5%"
        ",XF86AudioLowerVolume, exec, wpctl set-volume @DEFAULT_AUDIO_SINK@ 5%-"
        ",XF86AudioRaiseVolume, exec, wpctl set-volume -l 1 @DEFAULT_AUDIO_SINK@ 5%+"
        ",XF86AudioMute, exec, wpctl set-mute @DEFAULT_AUDIO_SINK@ toggle"
      ];
    };
  };
}

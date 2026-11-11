{
  pkgs,
  config,
  ...
}: let
  package = with pkgs;
    if stdenv.hostPlatform.isLinux
    then (wrapFirefox (firefox-unwrapped.override {withPipewire = true;}) {})
    else firefox;
in {
  programs.firefox = {
    enable = true;
    inherit package;
    configPath = "${config.xdg.configHome}/mozilla/firefox";

    profiles.default = {
      userChrome = builtins.readFile ./userChrome.css;
      settings = {
        "browser.gesture.swipe.left" = "";
        "browser.gesture.swipe.right" = "";
      };
    };
  };
}

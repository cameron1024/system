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
    languagePacks = ["en-GB"];

    profiles.default = {
      userChrome = builtins.readFile ./userChrome.css;
      settings = {
        "intl.locale.requested" = "en-GB";
        "intl.accept_languages" = "en-GB, en";
        "spellchecker.dictionary" = "en-GB";
        "spellchecker.dictionary_path" = "${pkgs.hunspellDicts.en_GB-ise}/share/hunspell";
        "browser.gesture.swipe.left" = "";
        "browser.gesture.swipe.right" = "";
      };
    };
  };
}

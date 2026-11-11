{
  pkgs,
  lib,
  ...
}: {
  config = lib.mkIf pkgs.stdenv.hostPlatform.isLinux {
    home.packages = with pkgs;
      [
        vlc
      ]
      ++ (
        if (pkgs.stdenv.hostPlatform.system == "x86_64-linux")
        then [
          # remarkable desktop is windows app
          # wineWowPackages.stable
          # bottles
          # rmapi
        ]
        else []
      );
  };
}

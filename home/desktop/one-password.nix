{ lib, osConfig ? null, pkgs, ... }:
{
  home.packages = with pkgs; [
    _1password-gui
  ] ++ lib.optional (!(osConfig.programs._1password.enable or false)) _1password-cli;
}

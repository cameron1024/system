{config, ...}: {
  programs.nushell = {
    enable = true;
    loadSessionVariables = true;
    shellAliases = config.home.shellAliases;
    configFile.text = /* nu */ ''
      
    '';
  };

  programs.carapace = {
    enable = true;
    enableNushellIntegration = true;
  };
}

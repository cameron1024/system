{pkgs, ...}: let
  plugins = with pkgs.tmuxPlugins; [
    tmux-fzf
    vim-tmux-navigator
    {
      plugin = tmux-thumbs;
      extraConfig = ''
        set -g @thumbs-key f
        set -g @thumbs-command 'printf %s {} | tmux load-buffer -w -'
        set -g @thumbs-regexp-1 'sha256-[a-zA-Z0-9/\+]{44}'
      '';
    }
  ];
in {
  home.packages = with pkgs; [thumbs];
  programs.tmux = {
    enable = true;

    inherit plugins;

    prefix = "C-a";
    escapeTime = 0;
    shell = "${pkgs.fish}/bin/fish";
    # shell = "${pkgs.nushell}/bin/nu";
    mouse = true;
    historyLimit = 50000;

    extraConfig =
      /*
      tmux
      */
      ''
        ${builtins.readFile ./everforest.tmux}

        # Describe tmux to applications, not the outer terminal.
        set -g default-terminal "tmux-256color"
        set -ag terminal-overrides ",xterm-256color:RGB"

        set -s set-clipboard on
        set -s extended-keys on
        set -s extended-keys-format csi-u
        set -as terminal-features ',xterm-ghostty:RGB:extkeys:clipboard'
        set -as terminal-features ',xterm-kitty:RGB:extkeys:clipboard'

        # Image applications must also wrap Kitty graphics in tmux passthrough;
        # tmux does not manage these images natively.
        set -gq allow-passthrough on
        set -g visual-activity off

        bind-key -n M-\; command-prompt

        bind -n M-x split-window -v -c "#{pane_current_path}"
        bind -n M-v split-window -h -c "#{pane_current_path}"

        bind -n M-n next-window
        bind -n M-p previous-window
        bind -n M-c new-window -c "#{pane_current_path}"

        bind -n M-z resize-pane -Z

        unbind '"'
        unbind %

        bind c new-window -c "#{pane_current_path}"
        bind-key C-a command-prompt -p "window name:" "new-window -c #{pane_current_path}; rename-window '%%'"

        set-option -g automatic-rename-format '#{b:pane_current_path}'


        bind C-a last-window

        bind -n M-enter set -g status
      ''
      + (
        if pkgs.stdenv.hostPlatform.isLinux
        then ""
        else ''
          set-option -g default-command ${pkgs.fish}/bin/fish
        ''
      );
  };
}

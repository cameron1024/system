{pkgs, ...}: {
  # vim.g.* = ...;
  globals = {
    mapleader = " ";
    maplocalleader = "  ";
  };

  # vim.opt.* = ...;
  opts = {
    timeoutlen = 600;
    cmdheight.__raw = "vim.g.started_by_firenvim and 1 or 0";

    number = true;
    relativenumber = true;
    signcolumn = "yes:2";
    cursorline = true;
    scrolloff = 3;

    splitright = true;
    splitbelow = true;

    conceallevel = 2;

    clipboard = "unnamedplus";

    shell = "fish";

    autowriteall.__raw = "not vim.g.started_by_firenvim";
    backup = false;
    swapfile = false;
    undodir = "/tmp/.nvimdid";
    undofile = true;

    hlsearch = true;
    incsearch = true;
    showmode = false;
    ignorecase = true;
    smartcase = true;

    expandtab = true;
    shiftround = true;
    shiftwidth = 2;
    tabstop = 2;
    # textwidth = 0;
    # textwidth.__raw = "vim.g.started_by_firenvim and 0 or 80";

    spell = true;
    spelllang = "en_gb";

    guifont =
      if pkgs.stdenv.hostPlatform.isLinux
      then "FiraCode Nerd Font:10"
      else "Fira Code:10";

    exrc = true;
  };
}

{
  pkgs,
  lib,
  ...
}: {
  plugins.lean = {
    enable = true;
    lazyLoad.enable = true;
    lazyLoad.settings.ft = "lean";
    settings.mappings = true;
    # Rebuild stale imports on first open instead of silently ignoring them.
    settings.on_imports_out_of_date.__raw = ''
      function(bufnr)
        require('lean.lsp').restart_file(bufnr)
      end
    '';
  };
  dependencies.lean.enable = lib.mkForce false;
  autoCmd = [
    {
      event = "BufReadPost";
      pattern = "*.lean";
      desc = "Refresh Lean dependencies when reloading a file";
      callback.__raw = ''
        function(event)
          -- First opens are handled by lean.nvim's LSP startup and
          -- on_imports_out_of_date; only restart an already attached file.
          if #vim.lsp.get_clients({ name = 'leanls', bufnr = event.buf }) > 0 then
            require('lean.lsp').restart_file(event.buf)
          end
        end
      '';
    }
    {
      command = "set nospell";
      event = "FileType";
      pattern = "lean";
    }
  ];
}

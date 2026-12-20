{
  pkgs,
  lib,
  ...
}: {
  home.packages = with pkgs;
    [
      rustup
      kache

      cargo-info
      cargo-dist
      cargo-insta
      cargo-wipe
      cargo-rdme
      cargo-msrv
      cargo-fuzz
      cargo-dist
      cargo-udeps
      cargo-bloat
      cargo-wizard
      cargo-nextest
      cargo-spellcheck
      cargo-expand
      cargo-release
      cargo-flamegraph

      # (pkgs.callPackage ./rust-kani.nix {
      #   inherit (inputs) rust-overlay kani-tarball kani-repo;
      # })

      perf
      samply
      rr

      bacon
      rusty-man

      hyperfine

      evcxr

      mdbook

      python3 # needed for cargo-kani
    ]
    ++ (lib.optionals stdenv.hostPlatform.isLinux [
      cargo-rr
      binsider
    ]);

  home.sessionVariables = {
    "RUST_BACKTRACE" = 1;
    # Cache local Cargo builds without rewriting Cargo's user config.
    RUSTC_WRAPPER = lib.getExe pkgs.kache;
  };

  home.shellAliases = {
    "cg" = "cargo";
    "cnt" = "cargo nextest run";
  };
}

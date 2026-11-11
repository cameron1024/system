{
  config,
  lib,
  ...
}: {
  options.hardware'.cpuArch = lib.mkOption {
    type = lib.types.nullOr lib.types.str;
    default = null;
    example = "znver5";
    description = ''
      rustc CPU name (see `rustc --print target-cpus`). Rust packages that are
      built from source anyway are compiled for it, via `pkgs.nativeRust`.
    '';
  };

  config.nixpkgs.overlays = [(import ../overlays/native-rust.nix config.hardware'.cpuArch)];
}

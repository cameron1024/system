# `pkgs.nativeRust drv` compiles a Rust derivation with `-C target-cpu=${cpuArch}`,
# or returns it unchanged when `cpuArch` is null. Only use this for packages
# that are built from source anyway, since it changes the derivation hash.
cpuArch: final: prev: {
  nativeRust = drv:
    if cpuArch == null
    then drv
    else
      drv.overrideAttrs (old: let
        append = existing: prev.lib.trim "${existing} -C target-cpu=${cpuArch}";
      in
        # mkDerivation rejects a variable that is set both at the top level and in `env`.
        if old ? RUSTFLAGS
        then {RUSTFLAGS = append old.RUSTFLAGS;}
        else {env = (old.env or {}) // {RUSTFLAGS = append (old.env.RUSTFLAGS or "");};});
}

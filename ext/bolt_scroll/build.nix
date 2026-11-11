{
  craneLib,
  nativeRust,
}: let
  src = craneLib.cleanCargoSource ./.;
  commonArgs = {
    inherit src;
    strictDeps = true;
  };
  # Deps need the same RUSTFLAGS, otherwise cargo rebuilds them in the final build.
  cargoArtifacts = nativeRust (craneLib.buildDepsOnly commonArgs);
in
  nativeRust (craneLib.buildPackage (commonArgs
    // {
      inherit cargoArtifacts;
      meta.mainProgram = "bolt_scroll";
    }))

{
  lib,
  craneLib,
  nativeRust,
  fetchFromGitHub,
  applyPatches,
  pkg-config,
  makeWrapper,
  fontconfig,
  freetype,
  sqlite,
  wayland,
  libxkbcommon,
  vulkan-loader,
  pulseaudio,
  pipewire,
  libqalculate,
  wtype,
}: let
  manifest = builtins.fromTOML (builtins.readFile ./Cargo.toml);
  zed = applyPatches {
    src = fetchFromGitHub {
      owner = "zed-industries";
      repo = "zed";
      rev = manifest.dependencies.gpui.rev;
      hash = "sha256-Gd+7KpOH2wbfimdA7oAJrFMfxPCmFiVs8fOGLhrxlkY=";
    };
    patches =
      map (name: ./patches + "/${name}")
      (builtins.filter (lib.hasSuffix ".patch") (builtins.attrNames (builtins.readDir ./patches)));
  };
  runtimeLibs = [wayland libxkbcommon vulkan-loader];
  commonArgs = {
    src = lib.fileset.toSource {
      root = ./.;
      fileset = lib.fileset.unions [./Cargo.toml ./Cargo.lock ./build.rs ./src ./assets ./migrations];
    };
    # Link the real path dependencies after Crane has stubbed out myshell's sources.
    postPatch = ''
      mkdir -p vendor
      ln -s ${zed} vendor/zed
    '';
    strictDeps = true;
    nativeBuildInputs = [pkg-config];
    buildInputs = [fontconfig freetype sqlite] ++ runtimeLibs;
  };
  # Both phases need identical target-cpu flags for Cargo to reuse the artifacts.
  cargoArtifacts = nativeRust (craneLib.buildDepsOnly commonArgs);
in
  nativeRust (craneLib.buildPackage (commonArgs
    // {
      inherit cargoArtifacts;
      nativeBuildInputs = commonArgs.nativeBuildInputs ++ [makeWrapper];
      MYSHELL_QALC = "${libqalculate}/bin/qalc";
      MYSHELL_WTYPE = "${wtype}/bin/wtype";
      postFixup = ''
        wrapProgram $out/bin/myshell \
          --prefix LD_LIBRARY_PATH : ${lib.makeLibraryPath runtimeLibs} \
          --prefix PATH : ${lib.makeBinPath [pulseaudio pipewire]}
      '';
      meta.mainProgram = "myshell";
    }))

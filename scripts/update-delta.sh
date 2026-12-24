#!/usr/bin/env bash
set -euo pipefail

if [ "$#" -ne 0 ]; then
    echo "usage: $0" >&2
    exit 2
fi

TRUNK_REPO="${DELTA_NIX_LINUX_PATH:-$HOME/work/delta-nix-linux}"
STABLE_REPO="${DELTA_NIX_PATH:-$HOME/work/delta-nix}"

version_or_missing() {
    if command -v "$1" >/dev/null 2>&1; then
        "$1" --version
    else
        echo "not installed"
    fi
}

sync_repo() {
    if [[ "$(git -C "$1" branch --show-current)" != main ]] ||
        ! git -C "$1" diff --quiet HEAD --; then
        echo "==> [$1] Expected a clean main branch; refusing to discard changes" >&2
        return 1
    fi
    echo "==> [$1] Updating release pin"
    git -C "$1" pull --ff-only origin main
}

OLD_STABLE_VERSION="$(version_or_missing delta-stable)"
OLD_TRUNK_VERSION="$(version_or_missing delta)"

# Both channels publish releases.json in CI. Trunk no longer has an update app.
sync_repo "$STABLE_REPO"
sync_repo "$TRUNK_REPO"

# The trunk package owns Claude ACP and its runtime dependencies. Stable's
# delta-nix flake does not yet expose the withClaudeAgent override.
echo "==> Building stable and trunk (with Claude ACP)"
if ! LAUNCHERS="$(nix build --no-link --print-out-paths --impure --expr "
    let
      trunkFlake = builtins.getFlake (toString $TRUNK_REPO);
      stableFlake = builtins.getFlake (toString $STABLE_REPO);
      system = builtins.currentSystem;
      pkgs = import trunkFlake.inputs.nixpkgs { inherit system; };
      trunk = trunkFlake.packages.\${system}.delta-trunk.override {
        withClaudeAgent = true;
      };
      stable = stableFlake.packages.\${system}.delta;
    in pkgs.runCommand \"delta-launchers\" {} ''
      mkdir -p \$out/bin
      ln -s \${trunk}/bin/delta \$out/bin/delta
      ln -s \${stable}/bin/delta \$out/bin/delta-stable
      # Their icons are named per channel, so they don't conflict.
      for package in \${trunk} \${stable}; do
        (cd \$package/share && find icons -type f) | while read -r icon; do
          mkdir -p \$out/share/\$(dirname \$icon)
          ln -s \$package/share/\$icon \$out/share/\$icon
        done
      done
    ''
")"; then
    echo "==> Build failed, leaving profiles unchanged" >&2
    exit 1
fi

echo "==> Builds succeeded, installing launchers"

# Replace packages installed by previous versions of this script with one
# conflict-free launcher package in the normal, already-on-PATH Nix profile.
nix profile remove delta-nix-linux 2>/dev/null || true
nix profile remove delta-nightly 2>/dev/null || true
nix profile remove delta-trunk 2>/dev/null || true
nix profile remove delta-launchers 2>/dev/null || true
nix profile add "$LAUNCHERS"

# Clean up channel-specific profiles and aliases from the previous approach.
PROFILE_DIR="${XDG_STATE_HOME:-$HOME/.local/state}/nix/profiles"
BIN_DIR="${XDG_BIN_HOME:-$HOME/.local/bin}"
for channel in nightly trunk; do
    nix profile remove --profile "$PROFILE_DIR/delta-$channel" \
        "delta-$channel" 2>/dev/null || true
done
for name in delta delta-nightly delta-trunk; do
    alias="$BIN_DIR/$name"
    if [ -L "$alias" ] &&
        [[ "$(readlink "$alias")" == "$PROFILE_DIR"/delta-*/bin/delta ]]; then
        rm "$alias"
    fi
done
hash -r

NEW_STABLE_VERSION="$(version_or_missing delta-stable)"
NEW_TRUNK_VERSION="$(version_or_missing delta)"

echo "==> Done"
echo "Restart Delta, enable Claude Agent under Settings > LLM Providers > Agent Connections, and sign in."
if [ "$OLD_STABLE_VERSION" = "$NEW_STABLE_VERSION" ]; then
    echo "stable already on latest version: $NEW_STABLE_VERSION"
else
    echo "stable updated from $OLD_STABLE_VERSION to $NEW_STABLE_VERSION"
fi
if [ "$OLD_TRUNK_VERSION" = "$NEW_TRUNK_VERSION" ]; then
    echo "trunk already on latest version: $NEW_TRUNK_VERSION"
else
    echo "trunk updated from $OLD_TRUNK_VERSION to $NEW_TRUNK_VERSION"
fi

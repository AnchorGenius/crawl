#!/usr/bin/env bash
set -euo pipefail

# Fast NixOS dev deployment for AnchorGenius Crawl:
# 1. Runs an incremental Cargo release build locally (skip with --no-build)
# 2. Syncs the finished binary + emblem + tiny Nix wrapper flake to <ssh-host>
# 3. Wraps the binary on <ssh-host> with autoPatchelfHook + Wayland/Vulkan/xkbcommon
#    runtime libs and installs it atomically into `nix profile` (~2s, zero Rust rebuild)
#
# Usage:
#   ./scripts/ship-dev.sh <ssh-host> [--no-build] [--with-db] [--launch]

usage() {
  cat <<'EOF'
Usage: ./scripts/ship-dev.sh <ssh-host> [options]

Options:
  --no-build   Skip local cargo release build and ship existing release binaries
  --with-db    Mirror local crawl.db (WAL-safe SQLite backup) to the target host
  --launch     Launch ag-crawl-rune on the target host's active Wayland session
  -h, --help   Show this help message
EOF
}

if [[ $# -lt 1 ]]; then
  usage >&2
  exit 1
fi

HOST=""
NO_BUILD=0
WITH_DB=0
LAUNCH=0

while [[ $# -gt 0 ]]; do
  case "$1" in
    -h|--help)
      usage
      exit 0
      ;;
    --no-build)
      NO_BUILD=1
      shift
      ;;
    --with-db)
      WITH_DB=1
      shift
      ;;
    --launch)
      LAUNCH=1
      shift
      ;;
    -*)
      echo "Unknown option: $1" >&2
      usage >&2
      exit 1
      ;;
    *)
      if [[ -z "$HOST" ]]; then
        HOST="$1"
      else
        echo "Unexpected extra argument: $1" >&2
        usage >&2
        exit 1
      fi
      shift
      ;;
  esac
done

if [[ -z "$HOST" ]]; then
  echo "Missing <ssh-host>." >&2
  usage >&2
  exit 1
fi

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd -- "$SCRIPT_DIR/.." && pwd)"
RUNE_BIN="$REPO_ROOT/clients/rune/target/release/ag-crawl-rune"
CLI_BIN="$REPO_ROOT/target/release/ag-crawl"
EMBLEM_SVG="$REPO_ROOT/clients/rune/assets/emblem.svg"
FLAKE_LOCK="$REPO_ROOT/flake.lock"
REMOTE_DIR=".cache/anchorgenius-crawl-ship"

if [[ "$NO_BUILD" -eq 0 ]]; then
  echo "==> Building release binaries locally (incremental)..."
  (
    cd "$REPO_ROOT"
    nix develop --command bash -c '
      set -e
      cargo build --release -p crawl-cli
      cargo build --release --manifest-path clients/rune/Cargo.toml
    '
  )
fi

if [[ ! -x "$RUNE_BIN" ]]; then
  echo "Error: release binary not found at $RUNE_BIN (run without --no-build)." >&2
  exit 1
fi

STAGE_DIR="$(mktemp -d)"
trap 'rm -rf "$STAGE_DIR"' EXIT

cp "$RUNE_BIN" "$STAGE_DIR/ag-crawl-rune"
if [[ -x "$CLI_BIN" ]]; then
  cp "$CLI_BIN" "$STAGE_DIR/ag-crawl"
fi
cp "$EMBLEM_SVG" "$STAGE_DIR/emblem.svg"
if [[ -f "$FLAKE_LOCK" ]]; then
  cp "$FLAKE_LOCK" "$STAGE_DIR/flake.lock"
fi

cat > "$STAGE_DIR/flake.nix" <<'NIX'
{
  description = "AnchorGenius Crawl prebuilt dev wrapper";

  inputs.nixpkgs.url = "https://channels.nixos.org/nixpkgs-unstable/nixexprs.tar.xz";

  outputs = { self, nixpkgs }:
    let
      systems = [ "x86_64-linux" "aarch64-linux" ];
      forAllSystems = f: nixpkgs.lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});
    in
    {
      packages = forAllSystems (pkgs:
        let
          runtimeLibs = with pkgs; [
            libxkbcommon
            wayland
            vulkan-loader
            libGL
            fontconfig
            libx11
            libxcursor
            libxi
            libxrandr
            libxcb
          ];
        in
        {
          ag-crawl-dev = pkgs.stdenvNoCC.mkDerivation {
            pname = "ag-crawl-dev";
            version = "0.1.0-dev";
            src = self;
            dontUnpack = true;

            nativeBuildInputs = [
              pkgs.autoPatchelfHook
              pkgs.makeWrapper
            ];

            buildInputs = [
              pkgs.stdenv.cc.cc.lib
              pkgs.openssl
            ] ++ runtimeLibs;

            installPhase = ''
              runHook preInstall
              mkdir -p "$out/bin" \
                       "$out/share/applications" \
                       "$out/share/icons/hicolor/scalable/apps"

              install -m 755 "$src/ag-crawl-rune" "$out/bin/ag-crawl-rune"
              if [ -f "$src/ag-crawl" ]; then
                install -m 755 "$src/ag-crawl" "$out/bin/ag-crawl"
              fi
              install -m 644 "$src/emblem.svg" "$out/share/icons/hicolor/scalable/apps/anchorgenius-crawl.svg"

              cat > "$out/share/applications/anchorgenius-crawl.desktop" <<'DESKTOP'
[Desktop Entry]
Type=Application
Name=AnchorGenius Crawl
Comment=Native local-first SEO crawler and Sounding Desk
Exec=ag-crawl-rune
Icon=anchorgenius-crawl
Terminal=false
Categories=Development;Network;Utility;
DESKTOP
              runHook postInstall
            '';

            postFixup = ''
              wrapProgram "$out/bin/ag-crawl-rune" \
                --prefix LD_LIBRARY_PATH : "${pkgs.lib.makeLibraryPath runtimeLibs}"
            '';

            meta = {
              description = "AnchorGenius Crawl native desktop client + CLI (dev wrapper)";
              mainProgram = "ag-crawl-rune";
            };
          };
          default = self.packages.${pkgs.stdenv.hostPlatform.system}.ag-crawl-dev;
        });
    };
}
NIX

echo "==> Syncing release payload to $HOST:~/$REMOTE_DIR ..."
ssh -o BatchMode=yes "$HOST" "mkdir -p ~/$REMOTE_DIR"
rsync -az --compress-level=1 --delete "$STAGE_DIR/" "$HOST:~/$REMOTE_DIR/"

echo "==> Wrapping & installing into nix profile on $HOST ..."
ssh -o BatchMode=yes "$HOST" bash -s -- "$REMOTE_DIR" <<'REMOTE'
set -euo pipefail
REMOTE_DIR="$1"
nix profile remove ag-crawl-dev >/dev/null 2>&1 || true
nix profile add "path:$HOME/$REMOTE_DIR#ag-crawl-dev"
command -v ag-crawl-rune
if command -v ag-crawl >/dev/null 2>&1; then
  command -v ag-crawl
fi
REMOTE

if [[ "$WITH_DB" -eq 1 ]]; then
  LOCAL_DB="${XDG_DATA_HOME:-$HOME/.local/share}/anchorgenius-crawl/crawl.db"
  if [[ -f "$LOCAL_DB" ]]; then
    echo "==> Creating WAL-safe backup of local crawl.db and syncing to $HOST ..."
    DB_SNAP="$STAGE_DIR/crawl-backup.db"
    python3 - "$LOCAL_DB" "$DB_SNAP" <<'PY'
import sqlite3, sys
src = sqlite3.connect(sys.argv[1])
dst = sqlite3.connect(sys.argv[2])
with dst:
    src.backup(dst)
dst.close()
src.close()
PY
    ssh -o BatchMode=yes "$HOST" 'mkdir -p "${XDG_DATA_HOME:-$HOME/.local/share}/anchorgenius-crawl"'
    rsync -az "$DB_SNAP" "$HOST:.local/share/anchorgenius-crawl/crawl.db"
    ssh -o BatchMode=yes "$HOST" 'rm -f "${XDG_DATA_HOME:-$HOME/.local/share}/anchorgenius-crawl/crawl.db-wal" "${XDG_DATA_HOME:-$HOME/.local/share}/anchorgenius-crawl/crawl.db-shm"'
  else
    echo "Warning: --with-db requested, but no local DB exists at $LOCAL_DB." >&2
  fi
fi

if [[ "$LAUNCH" -eq 1 ]]; then
  echo "==> Launching ag-crawl-rune on $HOST ..."
  ssh -o BatchMode=yes "$HOST" bash -s <<'REMOTE_LAUNCH'
set -euo pipefail
RUNTIME_DIR="${XDG_RUNTIME_DIR:-/run/user/$(id -u)}"
WAYLAND_SOCK="$(ls "$RUNTIME_DIR"/wayland-* 2>/dev/null | grep -v '\.lock$' | head -n 1 | xargs -r basename || true)"
for pid in $(pgrep -f '[a]g-crawl-rune' || true); do
  if [[ "$pid" != "$$" ]]; then
    kill "$pid" 2>/dev/null || true
  fi
done
sleep 0.2
if [[ -n "$WAYLAND_SOCK" ]]; then
  nohup env XDG_RUNTIME_DIR="$RUNTIME_DIR" WAYLAND_DISPLAY="$WAYLAND_SOCK" DISPLAY=":0" \
    "$HOME/.nix-profile/bin/ag-crawl-rune" >/tmp/ag-crawl-rune.log 2>&1 </dev/null &
else
  nohup env XDG_RUNTIME_DIR="$RUNTIME_DIR" DISPLAY=":0" \
    "$HOME/.nix-profile/bin/ag-crawl-rune" >/tmp/ag-crawl-rune.log 2>&1 </dev/null &
fi
sleep 1
pgrep -af "[a]g-crawl-rune" || true
REMOTE_LAUNCH
fi

echo "==> Done! Run 'ag-crawl-rune' (or pick 'AnchorGenius Crawl' from your app launcher) on $HOST."

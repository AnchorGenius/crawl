#!/usr/bin/env bash
set -euo pipefail

# Fast dev deployment for AnchorGenius Crawl (NixOS and standard Linux):
# - NixOS target (has `nix`): builds locally (skip with --no-build), syncs the
#   prebuilt binaries + emblem + tiny wrapper flake, wraps with autoPatchelfHook
#   and runtime libs, and installs atomically into `nix profile`.
# - Non-NixOS Linux target (no `nix`, has `cargo`): rsyncs source to
#   ~/.cache/anchorgenius-crawl-src (preserving remote target/ caches), runs an
#   incremental native release build against the host glibc, and installs into
#   ~/.local/bin + ~/.local/share/applications + hicolor icons.
#
# Usage:
#   ./scripts/ship-dev.sh <ssh-host> [--no-build] [--with-db] [--launch]

usage() {
  cat <<'EOF'
Usage: ./scripts/ship-dev.sh <ssh-host> [options]

Options:
  --no-build   Skip cargo release build and ship/install existing release binaries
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
APP_ICON_SVG="$REPO_ROOT/clients/rune/assets/app-icon.svg"
APP_ICON_PNG="$REPO_ROOT/clients/rune/assets/app-icon-512.png"
FLAKE_LOCK="$REPO_ROOT/flake.lock"
REMOTE_DIR=".cache/anchorgenius-crawl-ship"
REMOTE_SRC_DIR=".cache/anchorgenius-crawl-src"
STAGE_DIR="$(mktemp -d)"
trap 'rm -rf "$STAGE_DIR"' EXIT

TARGET_MODE="$(ssh -o BatchMode=yes "$HOST" 'if command -v nix >/dev/null 2>&1; then echo nix; elif command -v cargo >/dev/null 2>&1 || [ -x "$HOME/.cargo/bin/cargo" ]; then echo cargo; else echo unsupported; fi')"

case "$TARGET_MODE" in
  nix)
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

    cp "$RUNE_BIN" "$STAGE_DIR/ag-crawl-rune"
    if [[ -x "$CLI_BIN" ]]; then
      cp "$CLI_BIN" "$STAGE_DIR/ag-crawl"
    fi
    cp "$APP_ICON_SVG" "$STAGE_DIR/app-icon.svg"
    cp "$APP_ICON_PNG" "$STAGE_DIR/app-icon-512.png"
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
            version = "0.2.0-dev";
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
                       "$out/share/icons/hicolor/scalable/apps" \
                       "$out/share/icons/hicolor/512x512/apps"

              install -m 755 "$src/ag-crawl-rune" "$out/bin/ag-crawl-rune"
              if [ -f "$src/ag-crawl" ]; then
                install -m 755 "$src/ag-crawl" "$out/bin/ag-crawl"
              fi
              install -m 644 "$src/app-icon.svg" "$out/share/icons/hicolor/scalable/apps/anchorgenius-crawl.svg"
              install -m 644 "$src/app-icon-512.png" "$out/share/icons/hicolor/512x512/apps/anchorgenius-crawl.png"

              cat > "$out/share/applications/anchorgenius-crawl.desktop" <<'DESKTOP'
[Desktop Entry]
Type=Application
Name=AnchorGenius Crawl
Comment=Native local-first SEO crawler and Sounding Desk
Exec=ag-crawl-rune
Icon=anchorgenius-crawl
Terminal=false
Categories=Development;WebDevelopment;
StartupWMClass=ag-crawl-rune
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
    ;;

  cargo)
    echo "==> Non-NixOS target detected ($HOST): syncing source to ~/$REMOTE_SRC_DIR ..."
    ssh -o BatchMode=yes "$HOST" "mkdir -p ~/$REMOTE_SRC_DIR"
    rsync -az --delete \
      --exclude '.git/' \
      --exclude '.direnv/' \
      --exclude 'result' \
      --exclude '/target/' \
      --exclude '/clients/rune/target/' \
      --filter='P /target/' \
      --filter='P /clients/rune/target/' \
      "$REPO_ROOT/" "$HOST:$REMOTE_SRC_DIR/"

    echo "==> Building (incremental) and installing into ~/.local on $HOST ..."
    ssh -o BatchMode=yes "$HOST" bash -s -- "$REMOTE_SRC_DIR" "$NO_BUILD" <<'REMOTE_CARGO'
set -euo pipefail
export PATH="$HOME/.cargo/bin:$HOME/.local/bin:$PATH"
SRC="$HOME/$1"
NO_BUILD="$2"

if [[ "$NO_BUILD" -eq 0 ]]; then
  cd "$SRC"
  cargo build --release --manifest-path clients/rune/Cargo.toml --bin ag-crawl-rune
  cargo build --release -p crawl-cli --bin ag-crawl
fi

mkdir -p "$HOME/.local/bin" \
         "$HOME/.local/share/applications" \
         "$HOME/.local/share/icons/hicolor/scalable/apps" \
         "$HOME/.local/share/icons/hicolor/512x512/apps"

install -m 755 "$SRC/clients/rune/target/release/ag-crawl-rune" "$HOME/.local/bin/ag-crawl-rune"
if [[ -x "$SRC/target/release/ag-crawl" ]]; then
  install -m 755 "$SRC/target/release/ag-crawl" "$HOME/.local/bin/ag-crawl"
fi
install -m 644 "$SRC/clients/rune/assets/app-icon.svg" "$HOME/.local/share/icons/hicolor/scalable/apps/anchorgenius-crawl.svg"
install -m 644 "$SRC/clients/rune/assets/app-icon-512.png" "$HOME/.local/share/icons/hicolor/512x512/apps/anchorgenius-crawl.png"

cat > "$HOME/.local/share/applications/anchorgenius-crawl.desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=AnchorGenius Crawl
Comment=Native local-first SEO crawler and Sounding Desk
Exec=$HOME/.local/bin/ag-crawl-rune
Icon=anchorgenius-crawl
Terminal=false
Categories=Development;WebDevelopment;
StartupWMClass=ag-crawl-rune
DESKTOP

if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database "$HOME/.local/share/applications" || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
  gtk-update-icon-cache -f -t "$HOME/.local/share/icons/hicolor" 2>/dev/null || true
fi

echo "$HOME/.local/bin/ag-crawl-rune"
if [[ -x "$HOME/.local/bin/ag-crawl" ]]; then
  echo "$HOME/.local/bin/ag-crawl"
fi
REMOTE_CARGO
    ;;

  *)
    echo "Error: target host $HOST has neither 'nix' nor 'cargo' available." >&2
    exit 1
    ;;
esac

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
    ssh -o BatchMode=yes "$HOST" '
      for pid in $(pgrep -f "[a]g-crawl-rune" || true); do
        kill "$pid" 2>/dev/null || true
      done
      sleep 0.2
      mkdir -p "${XDG_DATA_HOME:-$HOME/.local/share}/anchorgenius-crawl"
      rm -f "${XDG_DATA_HOME:-$HOME/.local/share}/anchorgenius-crawl/crawl.db-wal" "${XDG_DATA_HOME:-$HOME/.local/share}/anchorgenius-crawl/crawl.db-shm"
    '
    rsync -az "$DB_SNAP" "$HOST:.local/share/anchorgenius-crawl/crawl.db"
  else
    echo "Warning: --with-db requested, but no local DB exists at $LOCAL_DB." >&2
  fi
fi

if [[ "$LAUNCH" -eq 1 ]]; then
  echo "==> Launching ag-crawl-rune on $HOST ..."
  ssh -o BatchMode=yes "$HOST" bash -s -- "$TARGET_MODE" <<'REMOTE_LAUNCH'
set -euo pipefail
TARGET_MODE="$1"
RUNTIME_DIR="${XDG_RUNTIME_DIR:-/run/user/$(id -u)}"
WAYLAND_SOCK="$(ls "$RUNTIME_DIR"/wayland-* 2>/dev/null | grep -v '\.lock$' | head -n 1 | xargs -r basename || true)"
DBUS_ADDR="unix:path=$RUNTIME_DIR/bus"
if [[ "$TARGET_MODE" == "nix" ]]; then
  BIN="$HOME/.nix-profile/bin/ag-crawl-rune"
else
  BIN="$HOME/.local/bin/ag-crawl-rune"
fi
for pid in $(pgrep -f '[a]g-crawl-rune' || true); do
  if [[ "$pid" != "$$" ]]; then
    kill "$pid" 2>/dev/null || true
  fi
done
sleep 0.2
if [[ -n "$WAYLAND_SOCK" ]]; then
  nohup env XDG_RUNTIME_DIR="$RUNTIME_DIR" WAYLAND_DISPLAY="$WAYLAND_SOCK" DISPLAY=":0" DBUS_SESSION_BUS_ADDRESS="$DBUS_ADDR" \
    "$BIN" >/tmp/ag-crawl-rune.log 2>&1 </dev/null &
else
  nohup env XDG_RUNTIME_DIR="$RUNTIME_DIR" DISPLAY=":0" DBUS_SESSION_BUS_ADDRESS="$DBUS_ADDR" \
    "$BIN" >/tmp/ag-crawl-rune.log 2>&1 </dev/null &
fi
sleep 1
pgrep -af "[a]g-crawl-rune" || true
REMOTE_LAUNCH
fi

echo "==> Done! Run 'ag-crawl-rune' (or pick 'AnchorGenius Crawl' from your app launcher) on $HOST."

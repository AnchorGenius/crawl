#!/usr/bin/env bash
set -euo pipefail

# Install or update the local Dev build of AnchorGenius Crawl on this machine.
#
# Completely isolated from any installed Release package or ship-dev.sh install:
# - Nix profile pkg: ag-crawl-rune-dev
# - Binary names:    ag-crawl-rune-dev, ag-crawl-dev
# - Desktop entry:   anchorgenius-crawl-dev.desktop ("AnchorGenius Crawl (Dev)")
# - Wayland/X11 ID:  ag-crawl-rune-dev
# - Launcher icon:   anchorgenius-crawl-dev (Deep Navy + Lantern Gold DEV badge)
# - Local data dir:  $XDG_DATA_HOME/anchorgenius-crawl-dev/ (separate crawl.db)
#
# Re-run this script anytime after pulling or editing code to rebuild incrementally
# and refresh the installed Dev app without removing the previous install if a build fails.
#
# Usage:
#   ./scripts/install-dev.sh [--no-build] [--launch] [--uninstall]

usage() {
  cat <<'EOF'
Usage: ./scripts/install-dev.sh [options]

Options:
  --no-build    Skip Cargo release build and install existing release binaries
  --launch      Restart and launch AnchorGenius Crawl (Dev) after installing
  --uninstall   Remove the installed Dev package and launcher entry
  -h, --help    Show this help message
EOF
}

NO_BUILD=0
LAUNCH=0
UNINSTALL=0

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
    --launch)
      LAUNCH=1
      shift
      ;;
    --uninstall)
      UNINSTALL=1
      shift
      ;;
    *)
      echo "Unknown option: $1" >&2
      usage >&2
      exit 1
      ;;
  esac
done

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd -- "$SCRIPT_DIR/.." && pwd)"
RUNE_BIN="$REPO_ROOT/clients/rune/target/release/ag-crawl-rune"
CLI_BIN="$REPO_ROOT/target/release/ag-crawl"
ICON_SVG="$REPO_ROOT/clients/rune/assets/app-icon-dev.svg"
ICON_PNG="$REPO_ROOT/clients/rune/assets/app-icon-dev-512.png"
FLAKE_LOCK="$REPO_ROOT/flake.lock"
PROFILE_PKG="ag-crawl-rune-dev"
PROFILE_STAGE="$HOME/.cache/anchorgenius-crawl-dev-profile"
DATA_DIR="${XDG_DATA_HOME:-$HOME/.local/share}/anchorgenius-crawl-dev"
STATE_DIR="${XDG_STATE_HOME:-$HOME/.local/state}/anchorgenius-crawl-dev"

HAS_NIX=0
if command -v nix >/dev/null 2>&1; then
  HAS_NIX=1
fi

stop_running_dev() {
  local pid exe base
  for proc_dir in /proc/[0-9]*; do
    pid="${proc_dir#/proc/}"
    [[ "$pid" == "$$" ]] && continue
    exe="$(readlink -f "$proc_dir/exe" 2>/dev/null || true)"
    exe="${exe% (deleted)}"
    base="$(basename "$exe" 2>/dev/null || true)"
    if [[ "$base" == "ag-crawl-rune-dev" || "$base" == ".ag-crawl-rune-dev-wrapped" ]]; then
      kill "$pid" 2>/dev/null || true
    fi
  done
}

if [[ "$UNINSTALL" -eq 1 ]]; then
  echo "==> Removing AnchorGenius Crawl (Dev)..."
  stop_running_dev
  if [[ "$HAS_NIX" -eq 1 ]]; then
    nix profile remove "$PROFILE_PKG" >/dev/null 2>&1 || true
    rm -rf "$PROFILE_STAGE"
  fi
  rm -f "$HOME/.local/bin/ag-crawl-rune-dev" \
        "$HOME/.local/bin/ag-crawl-dev" \
        "$HOME/.local/share/applications/anchorgenius-crawl-dev.desktop" \
        "$HOME/.local/share/icons/hicolor/scalable/apps/anchorgenius-crawl-dev.svg" \
        "$HOME/.local/share/icons/hicolor/512x512/apps/anchorgenius-crawl-dev.png"
  if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database "$HOME/.local/share/applications" >/dev/null 2>&1 || true
  fi
  echo "==> Uninstalled AnchorGenius Crawl (Dev). (Data in $DATA_DIR was kept.)"
  exit 0
fi

if [[ "$NO_BUILD" -eq 0 ]]; then
  echo "==> Building AnchorGenius Crawl release binaries (incremental)..."
  if [[ "$HAS_NIX" -eq 1 ]]; then
    (
      cd "$REPO_ROOT"
      nix develop --command bash -c '
        set -euo pipefail
        cargo build --release -p crawl-cli
        cargo build --release --manifest-path clients/rune/Cargo.toml
      '
    )
  else
    (
      cd "$REPO_ROOT"
      cargo build --release -p crawl-cli
      cargo build --release --manifest-path clients/rune/Cargo.toml
    )
  fi
fi

if [[ ! -x "$RUNE_BIN" ]]; then
  echo "Error: desktop binary not found at $RUNE_BIN (run without --no-build)." >&2
  exit 1
fi
if [[ ! -f "$ICON_SVG" || ! -f "$ICON_PNG" ]]; then
  echo "Error: dev icon assets missing under clients/rune/assets/." >&2
  exit 1
fi

if [[ "$HAS_NIX" -eq 1 ]]; then
  echo "==> Staging isolated Dev Nix profile package at $PROFILE_STAGE..."
  RAW_VER="$(sed -n 's/^version = "\([^"]*\)"/\1/p' "$REPO_ROOT/Cargo.toml" | head -n 1)"
  if [[ "$RAW_VER" =~ ^[0-9]+\.[0-9]+\.[0-9]+([.-][0-9A-Za-z.-]+)?$ ]]; then
    APP_VER="$RAW_VER"
  else
    APP_VER="0.0.0"
  fi

  NEXT_STAGE="$(mktemp -d "${TMPDIR:-/tmp}/ag-crawl-dev-stage.XXXXXX")"
  trap 'rm -rf "$NEXT_STAGE"' EXIT
  cp "$RUNE_BIN" "$NEXT_STAGE/ag-crawl-rune-dev"
  if [[ -x "$CLI_BIN" ]]; then
    cp "$CLI_BIN" "$NEXT_STAGE/ag-crawl-dev"
  fi
  cp "$ICON_SVG" "$NEXT_STAGE/app-icon-dev.svg"
  cp "$ICON_PNG" "$NEXT_STAGE/app-icon-dev-512.png"
  if [[ -f "$FLAKE_LOCK" ]]; then
    cp "$FLAKE_LOCK" "$NEXT_STAGE/flake.lock"
  fi

  cat > "$NEXT_STAGE/flake.nix" <<NIX
{
  description = "AnchorGenius Crawl (Dev) isolated local desktop package";

  inputs.nixpkgs.url = "https://channels.nixos.org/nixpkgs-unstable/nixexprs.tar.xz";

  outputs = { self, nixpkgs }:
    let
      systems = [ "x86_64-linux" "aarch64-linux" ];
      forAllSystems = f: nixpkgs.lib.genAttrs systems (system: f nixpkgs.legacyPackages.\${system});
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
          ${PROFILE_PKG} = pkgs.stdenvNoCC.mkDerivation {
            pname = "${PROFILE_PKG}";
            version = "${APP_VER}-dev";
            src = self;
            dontUnpack = true;

            nativeBuildInputs = [
              pkgs.autoPatchelfHook
              pkgs.makeWrapper
            ];

            buildInputs = [
              pkgs.stdenv.cc.cc.lib
              pkgs.openssl
              pkgs.sqlite
              pkgs.zlib
            ] ++ runtimeLibs;

            installPhase = ''
              runHook preInstall
              mkdir -p "\$out/bin" \\
                       "\$out/share/applications" \\
                       "\$out/share/icons/hicolor/scalable/apps" \\
                       "\$out/share/icons/hicolor/512x512/apps"

              install -m 755 "\$src/ag-crawl-rune-dev" "\$out/bin/ag-crawl-rune-dev"
              if [ -f "\$src/ag-crawl-dev" ]; then
                install -m 755 "\$src/ag-crawl-dev" "\$out/bin/ag-crawl-dev"
              fi
              install -m 644 "\$src/app-icon-dev.svg" "\$out/share/icons/hicolor/scalable/apps/anchorgenius-crawl-dev.svg"
              install -m 644 "\$src/app-icon-dev-512.png" "\$out/share/icons/hicolor/512x512/apps/anchorgenius-crawl-dev.png"

              cat > "\$out/share/applications/anchorgenius-crawl-dev.desktop" <<'DESKTOP'
[Desktop Entry]
Type=Application
Name=AnchorGenius Crawl (Dev)
Comment=Local development build of AnchorGenius Crawl (isolated from Release)
Exec=ag-crawl-rune-dev
Icon=anchorgenius-crawl-dev
Terminal=false
Categories=Development;WebDevelopment;
StartupWMClass=ag-crawl-rune-dev
DESKTOP
              runHook postInstall
            '';

            postFixup = ''
              wrapProgram "\$out/bin/ag-crawl-rune-dev" \\
                --set ANCHORGENIUS_CRAWL_CHANNEL dev \\
                --prefix LD_LIBRARY_PATH : "\${pkgs.lib.makeLibraryPath runtimeLibs}"
              if [ -f "\$out/bin/ag-crawl-dev" ]; then
                wrapProgram "\$out/bin/ag-crawl-dev" \\
                  --set ANCHORGENIUS_CRAWL_CHANNEL dev
              fi
            '';

            meta = {
              description = "AnchorGenius Crawl (Dev) isolated native desktop client and CLI";
              mainProgram = "ag-crawl-rune-dev";
            };
          };
          default = self.packages.\${pkgs.stdenv.hostPlatform.system}.${PROFILE_PKG};
        });
    };
}
NIX

  echo "==> Building wrapped Nix package before swapping profile..."
  nix build --no-link "path:$NEXT_STAGE#${PROFILE_PKG}"

  mkdir -p "$(dirname "$PROFILE_STAGE")"
  rm -rf "$PROFILE_STAGE"
  mv "$NEXT_STAGE" "$PROFILE_STAGE"
  trap - EXIT

  echo "==> Updating $PROFILE_PKG in nix profile..."
  nix profile remove "$PROFILE_PKG" >/dev/null 2>&1 || true
  nix profile add "path:$PROFILE_STAGE#${PROFILE_PKG}"
  INSTALLED_BIN="$HOME/.nix-profile/bin/ag-crawl-rune-dev"
else
  echo "==> Installing isolated Dev binaries into ~/.local..."
  mkdir -p "$HOME/.local/bin" \
           "$HOME/.local/share/applications" \
           "$HOME/.local/share/icons/hicolor/scalable/apps" \
           "$HOME/.local/share/icons/hicolor/512x512/apps"

  install -m 755 "$RUNE_BIN" "$HOME/.local/bin/ag-crawl-rune-dev"
  if [[ -x "$CLI_BIN" ]]; then
    install -m 755 "$CLI_BIN" "$HOME/.local/bin/ag-crawl-dev"
  fi
  install -m 644 "$ICON_SVG" "$HOME/.local/share/icons/hicolor/scalable/apps/anchorgenius-crawl-dev.svg"
  install -m 644 "$ICON_PNG" "$HOME/.local/share/icons/hicolor/512x512/apps/anchorgenius-crawl-dev.png"

  DESKTOP_EXEC="$(printf '%s' "$HOME/.local/bin/ag-crawl-rune-dev" | sed 's/\\/\\\\/g; s/"/\\"/g; s/%/%%/g')"
  cat > "$HOME/.local/share/applications/anchorgenius-crawl-dev.desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=AnchorGenius Crawl (Dev)
Comment=Local development build of AnchorGenius Crawl (isolated from Release)
Exec=env ANCHORGENIUS_CRAWL_CHANNEL=dev "${DESKTOP_EXEC}"
Icon=anchorgenius-crawl-dev
Terminal=false
Categories=Development;WebDevelopment;
StartupWMClass=ag-crawl-rune-dev
DESKTOP

  if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database "$HOME/.local/share/applications" >/dev/null 2>&1 || true
  fi
  if command -v gtk-update-icon-cache >/dev/null 2>&1; then
    gtk-update-icon-cache -f -t "$HOME/.local/share/icons/hicolor" >/dev/null 2>&1 || true
  fi
  INSTALLED_BIN="$HOME/.local/bin/ag-crawl-rune-dev"
fi

echo "==> Installed: $INSTALLED_BIN"
if command -v ag-crawl-dev >/dev/null 2>&1; then
  echo "==> Installed: $(command -v ag-crawl-dev)"
fi

if [[ "$LAUNCH" -eq 1 ]]; then
  echo "==> Launching AnchorGenius Crawl (Dev)..."
  stop_running_dev
  sleep 0.2
  install -d -m 700 "$STATE_DIR"
  LAUNCH_LOG="$STATE_DIR/launch.log"
  RUNTIME_DIR="${XDG_RUNTIME_DIR:-/run/user/$(id -u)}"
  WAYLAND_SOCK="$(ls "$RUNTIME_DIR"/wayland-* 2>/dev/null | grep -v '\.lock$' | head -n 1 | xargs -r basename || true)"
  DBUS_ADDR="unix:path=$RUNTIME_DIR/bus"
  if [[ -n "$WAYLAND_SOCK" ]]; then
    nohup env XDG_RUNTIME_DIR="$RUNTIME_DIR" WAYLAND_DISPLAY="$WAYLAND_SOCK" DISPLAY="${DISPLAY:-:0}" DBUS_SESSION_BUS_ADDRESS="$DBUS_ADDR" \
      "$INSTALLED_BIN" >"$LAUNCH_LOG" 2>&1 </dev/null &
  else
    nohup env XDG_RUNTIME_DIR="$RUNTIME_DIR" DISPLAY="${DISPLAY:-:0}" DBUS_SESSION_BUS_ADDRESS="$DBUS_ADDR" \
      "$INSTALLED_BIN" >"$LAUNCH_LOG" 2>&1 </dev/null &
  fi
  sleep 1
  echo "==> Launch log: $LAUNCH_LOG"
fi

echo "==> Ready! Search for 'AnchorGenius Crawl (Dev)' in your launcher or run 'ag-crawl-rune-dev'."

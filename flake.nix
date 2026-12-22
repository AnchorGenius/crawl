{
  description = "AnchorGenius Crawl: Rust core, CLI, and replaceable native UI clients";

  inputs.nixpkgs.url = "https://channels.nixos.org/nixpkgs-unstable/nixexprs.tar.xz";

  outputs = { self, nixpkgs }:
    let
      systems = [ "x86_64-linux" "aarch64-linux" "x86_64-darwin" "aarch64-darwin" ];
      forAllSystems = f: nixpkgs.lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});
      linuxRuntimeLibs = pkgs:
        pkgs.lib.optionals pkgs.stdenv.hostPlatform.isLinux (with pkgs; [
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
        ]);
    in
    {
      packages = forAllSystems (pkgs:
        let
          runtimeLibs = linuxRuntimeLibs pkgs;
        in
        {
          ag-crawl = pkgs.rustPlatform.buildRustPackage {
            pname = "ag-crawl";
            version = "0.3.0";
            src = self;
            cargoLock.lockFile = ./Cargo.lock;
            cargoBuildFlags = [ "-p" "crawl-cli" ];
            cargoTestFlags = [ "--workspace" ];
            nativeBuildInputs = [ pkgs.pkg-config ];
            buildInputs = [ pkgs.sqlite pkgs.zlib ]
              ++ pkgs.lib.optionals pkgs.stdenv.hostPlatform.isLinux [ pkgs.openssl ];
            meta = with pkgs.lib; {
              description = "Open-source local-first SEO crawler and AnchorGenius Cloud sync CLI";
              homepage = "https://anchorgenius.com/crawl";
              license = licenses.mit;
              mainProgram = "ag-crawl";
            };
          };

          ag-crawl-rune = pkgs.rustPlatform.buildRustPackage {
            pname = "ag-crawl-rune";
            version = "0.3.0";
            src = self;
            cargoRoot = "clients/rune";
            buildAndTestSubdir = "clients/rune";
            cargoLock = {
              lockFile = ./clients/rune/Cargo.lock;
              outputHashes = {
                "rune-0.0.1" = "sha256-ujopTM+VK/6kUEupEqzVUA0I2KIWFG+JejqomKvAz/k=";
              };
            };
            prePatch = ''
              # importCargoLock vendors git workspace crates under <name>-<ver>, so
              # cross-crate relative paths in upstream rune crates cannot resolve directly.
              # 1) Stage rune-render WGSL shaders into rune-paint's supported shaders/ dir.
              for paint_dir in "$cargoDepsCopy"/rune-paint-*; do
                for render_dir in "$cargoDepsCopy"/rune-render-*; do
                  if [ -d "$paint_dir" ] && [ -d "$render_dir/src/shaders" ]; then
                    mkdir -p "$paint_dir/shaders"
                    cp -f "$render_dir"/src/shaders/*.wgsl "$paint_dir/shaders/"
                  fi
                done
              done
              # 2) Expose rune/assets (without a duplicate Cargo.toml) for rune-text default fonts.
              for rune_dir in "$cargoDepsCopy"/rune-[0-9]*; do
                if [ -d "$rune_dir/assets" ]; then
                  mkdir -p "$cargoDepsCopy/rune"
                  ln -sfn "../$(basename "$rune_dir")/assets" "$cargoDepsCopy/rune/assets"
                fi
              done
            '';
            nativeBuildInputs = [
              pkgs.pkg-config
              pkgs.cmake
              pkgs.makeWrapper
            ];
            buildInputs = [ pkgs.sqlite pkgs.zlib ]
              ++ pkgs.lib.optionals pkgs.stdenv.hostPlatform.isLinux ([ pkgs.openssl ] ++ runtimeLibs);
            postInstall = pkgs.lib.optionalString pkgs.stdenv.hostPlatform.isLinux ''
              mkdir -p "$out/share/applications" \
                       "$out/share/icons/hicolor/scalable/apps" \
                       "$out/share/icons/hicolor/512x512/apps"
              install -m 644 clients/rune/assets/app-icon.svg "$out/share/icons/hicolor/scalable/apps/anchorgenius-crawl.svg"
              install -m 644 clients/rune/assets/app-icon-512.png "$out/share/icons/hicolor/512x512/apps/anchorgenius-crawl.png"
              cat > "$out/share/applications/anchorgenius-crawl.desktop" <<'DESKTOP'
[Desktop Entry]
Type=Application
Name=AnchorGenius Crawl
Comment=Native local-first SEO crawler and Sounding Desk
Exec=ag-crawl-rune
Icon=anchorgenius-crawl
Terminal=false
Categories=Development;Network;Utility;
StartupWMClass=ag-crawl-rune
DESKTOP
              wrapProgram "$out/bin/ag-crawl-rune" \
                --prefix LD_LIBRARY_PATH : "${pkgs.lib.makeLibraryPath runtimeLibs}"
            '';
            meta = with pkgs.lib; {
              description = "AnchorGenius Crawl native GPU desktop client (OpenCode Rune)";
              homepage = "https://anchorgenius.com/crawl";
              license = licenses.mit;
              mainProgram = "ag-crawl-rune";
            };
          };

          default = self.packages.${pkgs.stdenv.hostPlatform.system}.ag-crawl-rune;
        });

      devShells = forAllSystems (pkgs:
        let
          runtimeLibs = linuxRuntimeLibs pkgs;
        in
        {
          default = pkgs.mkShell {
            packages = (with pkgs; [
              rustc
              cargo
              clippy
              rustfmt
              pkg-config
              openssl
              cmake
              clang
            ]) ++ runtimeLibs;

            LD_LIBRARY_PATH = pkgs.lib.optionalString pkgs.stdenv.hostPlatform.isLinux (pkgs.lib.makeLibraryPath runtimeLibs);
          };
        });
    };
}

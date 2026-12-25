{
  description = "Spotify, native and fast";

  inputs = {
    # Keep the lock current. On Linux the window draws through the system's
    # graphics driver, which loads only into a program built with the same or
    # a newer glibc, so a lock older than the user's NixOS fails to open a
    # window (#904).
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    # Nixpkgs 26.11 dropped Intel Macs; 26.05 keeps them until the end of 2026.
    nixpkgs-x86_64-darwin.url = "github:NixOS/nixpkgs/nixpkgs-26.05-darwin";
    # rust-toolchain.toml pins the compiler so local builds and CI agree.
    # This reads that file rather than restating the version here.
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs =
    {
      self,
      nixpkgs,
      nixpkgs-x86_64-darwin,
      rust-overlay,
      ...
    }:
    let
      systems = [
        "aarch64-darwin"
        "x86_64-darwin"
        "aarch64-linux"
        "x86_64-linux"
      ];
      forAllSystems =
        f:
        nixpkgs.lib.genAttrs systems (
          system:
          f (
            import (if system == "x86_64-darwin" then nixpkgs-x86_64-darwin else nixpkgs) {
              inherit system;
              overlays = [ (import rust-overlay) ];
            }
          )
        );
    in
    {
      devShells = forAllSystems (pkgs: {
        default = pkgs.mkShell {
          packages =
            with pkgs;
            [
              (rust-bin.fromRustupToolchainFile ./rust-toolchain.toml)
              rust-analyzer
              pkg-config
              # libprojectM (MilkDrop) is built from source by CMake, and its
              # bindings by bindgen, which needs libclang.
              cmake
              rustPlatform.bindgenHook
            ]
            ++ lib.optionals stdenv.hostPlatform.isDarwin [
              apple-sdk
            ]
            ++ lib.optionals stdenv.hostPlatform.isLinux [
              dbus
              alsa-lib
              pipewire
              libxkbcommon
              wayland
              libGL
              libx11
              libxcursor
              libxi
              libxrandr
            ];
          # The GUI dlopens its Wayland, X11 and GL libraries at run time.
          LD_LIBRARY_PATH = pkgs.lib.optionalString pkgs.stdenv.hostPlatform.isLinux (
            pkgs.lib.makeLibraryPath (
              with pkgs;
              [
                dbus
                libxkbcommon
                wayland
                libGL
                libx11
                libxcursor
                libxi
                libxrandr
                # Soloist, started as a child, dlopens libpulse when it plays.
                libpulseaudio
              ]
            )
          );
          # The Soloist audio tap asks @available, which needs compiler-rt.
          # Apple's clang links it by itself; the Nix one has to be told.
          NIX_LDFLAGS = pkgs.lib.optionalString pkgs.stdenv.hostPlatform.isDarwin "-lclang_rt.osx";
        };
      });

      packages = forAllSystems (
        pkgs:
        let
          spotifast =
            let
              toolchain = pkgs.rust-bin.fromRustupToolchainFile ./rust-toolchain.toml;
              rustPlatform = pkgs.makeRustPlatform {
                cargo = toolchain;
                rustc = toolchain;
              };
              runtimeLibs = pkgs.lib.optionals pkgs.stdenv.hostPlatform.isLinux (
                with pkgs;
                [
                  dbus
                  libxkbcommon
                  wayland
                  libGL
                  libx11
                  libxcursor
                  libxi
                  libxrandr
                  # Soloist, started as a child, dlopens libpulse when it plays.
                  libpulseaudio
                ]
              );
            in
            rustPlatform.buildRustPackage rec {
              pname = "spotifast";
              version = (pkgs.lib.importTOML ./Cargo.toml).package.version;
              src = self;

              # Read straight from the lock file, so a dependency update needs
              # no vendor hash. Git dependencies are fetched by their pinned
              # commit, which needs no hash either.
              cargoLock = {
                lockFile = ./Cargo.lock;
                allowBuiltinFetchGit = true;
              };
              # projectm-sys only searches lib, while CMake may otherwise install to lib64.
              postPatch = ''
                substituteInPlace "$cargoDepsCopy"/projectm-sys-*/build.rs \
                  --replace-fail \
                  '.define("BUILD_SHARED_LIBS", build_shared_libs)' \
                  '.define("CMAKE_INSTALL_LIBDIR", "lib").define("BUILD_SHARED_LIBS", build_shared_libs)'
              '';

              nativeBuildInputs =
                with pkgs;
                [
                  pkg-config
                  # libprojectM (MilkDrop) is built from source by CMake, and
                  # its bindings by bindgen, which needs libclang.
                  cmake
                  rustPlatform.bindgenHook
                ]
                ++ pkgs.lib.optionals pkgs.stdenv.hostPlatform.isLinux [ makeWrapper ]
                ++ pkgs.lib.optionals pkgs.stdenv.hostPlatform.isDarwin [
                  rcodesign
                  icnsify
                ];
              # The command-alias regression starts its own bus, isolated from
              # the listener's desktop and running application.
              nativeCheckInputs = pkgs.lib.optionals pkgs.stdenv.hostPlatform.isLinux [ pkgs.dbus ];
              # It starts an orphan process from a copied binary, which never
              # comes up in the build sandbox. CI runs it outside Nix.
              checkFlags = [ "--skip=soloist::tests::reclaims_a_leftover_soloist_from_this_installation" ];
              buildInputs =
                pkgs.lib.optionals pkgs.stdenv.hostPlatform.isLinux (
                  with pkgs;
                  [
                    alsa-lib
                    pipewire
                    # libprojectM links OpenGL directly and its GL loader needs
                    # X11 headers while it is built.
                    libGL
                    libx11
                  ]
                )
                ++ pkgs.lib.optionals pkgs.stdenv.hostPlatform.isDarwin [ pkgs.apple-sdk ];

              # The Soloist audio tap asks @available, which needs compiler-rt.
              # Apple's clang links it by itself; the Nix one has to be told.
              env = pkgs.lib.optionalAttrs pkgs.stdenv.hostPlatform.isDarwin {
                NIX_LDFLAGS = "-lclang_rt.osx";
              };

              # Nix's Rust check hook deliberately points SSL_CERT_FILE at a
              # missing path. The librespot proxy regression test constructs a
              # TLS connector before asserting its CONNECT request, so give the
              # test an explicit, sandboxed trust store.
              preCheck = ''
                export SSL_CERT_FILE="${pkgs.cacert}/etc/ssl/certs/ca-bundle.crt"
              '';

              __darwinAllowLocalNetworking = true;
              # CoreText's fallback test reads the system font files.
              __impureHostDeps = pkgs.lib.optionals pkgs.stdenv.hostPlatform.isDarwin [
                "/System/Library/Fonts"
              ];

              # The GUI dlopens its Wayland, X11 and GL libraries at run time.
              postFixup =
                pkgs.lib.optionalString pkgs.stdenv.hostPlatform.isLinux ''
                  wrapProgram $out/bin/spotifast \
                    --prefix LD_LIBRARY_PATH : ${pkgs.lib.makeLibraryPath runtimeLibs}
                ''
                + pkgs.lib.optionalString pkgs.stdenv.hostPlatform.isDarwin ''
                  rcodesign sign "$out/Applications/Spotifast.app"
                '';

              postInstall =
                pkgs.lib.optionalString pkgs.stdenv.hostPlatform.isLinux ''
                  install -Dm644 packaging/applications/spotifast.desktop \
                    $out/share/applications/spotifast.desktop
                  install -Dm644 packaging/icons/spotifast.svg \
                    $out/share/icons/hicolor/scalable/apps/spotifast.svg
                  install -Dm644 contrib/omarchy/spotifast.json.tpl \
                    $out/share/spotifast/omarchy/spotifast.json.tpl
                  install -Dm755 contrib/omarchy/spotifast-theme \
                    $out/share/spotifast/omarchy/spotifast-theme
                ''
                + pkgs.lib.optionalString pkgs.stdenv.hostPlatform.isDarwin ''
                  app="$out/Applications/Spotifast.app/Contents"
                  mkdir -p "$app/MacOS" "$app/Resources"
                  executable=Spotifast
                  identifier=rocks.spotifast.Spotifast
                  # One binary, in the bundle: the command is a link to it.
                  mv "$out/bin/spotifast" "$app/MacOS/$executable"
                  ln -s "$app/MacOS/$executable" "$out/bin/spotifast"
                  icnsify packaging/macos/icon-1024.png -o "$app/Resources/spotifast.icns"
                  substitute packaging/macos/Info.plist "$app/Info.plist" \
                    --replace-fail __VERSION__ "${version}" \
                    --replace-fail __BUILD__ "${pkgs.lib.head (pkgs.lib.splitString "-" version)}" \
                    --replace-fail __EXECUTABLE__ "$executable" \
                    --replace-fail __IDENTIFIER__ "$identifier"
                  # Starting in the tray at login, as packaging/macos/bundle.sh.
                  install -Dm644 packaging/macos/autostart.plist \
                    "$app/Library/LaunchAgents/$identifier.autostart.plist"
                '';

              meta = {
                description = "Fast native Spotify client with local playback and Spotify Connect";
                homepage = "https://spotifast.rocks";
                license = pkgs.lib.licenses.mit;
                mainProgram = "spotifast";
                platforms = systems;
              };
            };

        in
        {
          default = spotifast;
          inherit spotifast;
        }
        // pkgs.lib.optionalAttrs pkgs.stdenv.hostPlatform.isDarwin {
          spotifast-app = spotifast;
        }
      );

      formatter = forAllSystems (pkgs: pkgs.nixfmt-tree);
    };
}

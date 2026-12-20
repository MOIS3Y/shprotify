{
  description = "Self-hosted music streaming service";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    flake-utils.url = "github:numtide/flake-utils";
    crane.url = "github:ipetkov/crane";
  };

  outputs =
    {
      self,
      nixpkgs,
      flake-utils,
      crane,
      ...
    }:
    flake-utils.lib.eachDefaultSystem (
      system:
      let
        pkgs = nixpkgs.legacyPackages.${system};
        craneLib = crane.mkLib pkgs;
        workspace = (pkgs.lib.importTOML ./Cargo.toml).workspace.package;
        cargoPackage = (pkgs.lib.importTOML ./crates/server/Cargo.toml).package // {
          inherit (workspace) version license repository;
        };
        runtimeTools = with pkgs; [
          yt-dlp
          ffmpeg-headless
          deno
          chromaprint
        ];

        onnxRuntimeLibrary =
          "${pkgs.lib.getLib pkgs.onnxruntime}/lib/libonnxruntime"
          + pkgs.stdenv.hostPlatform.extensions.sharedLibrary;

        commonArgs = {
          pname = cargoPackage.name;
          version = cargoPackage.version;
          src = pkgs.lib.cleanSourceWith {
            src = ./.;
            filter =
              path: type:
              !(path == toString ./docs || pkgs.lib.hasPrefix "${toString ./docs}/" path)
              && (
                craneLib.filterCargoSources path type
                || pkgs.lib.hasSuffix ".ftl" path
                || path == toString ./clippy.toml
                || path == toString ./rustfmt.toml
                || path == toString ./LICENSE
                || path == toString ./examples/shprotify.toml
                || pkgs.lib.hasPrefix "${toString ./crates/server/tests/support}/" path
                || pkgs.lib.hasPrefix "${toString ./crates/server/migrations}/" path
              );
          };
          strictDeps = true;
          cargoExtraArgs = "--locked -p shprotify";

          meta = {
            description = cargoPackage.description;
            license = pkgs.lib.meta.getLicenseFromSpdxId cargoPackage.license;
            mainProgram = cargoPackage.name;
          };
        };

        cargoArtifacts = craneLib.buildDepsOnly commonArgs;
        packageArgs = commonArgs // {
          inherit cargoArtifacts;
          # TLS clients also initialize in offline provider tests.
          SSL_CERT_FILE = "${pkgs.cacert}/etc/ssl/certs/ca-bundle.crt";
        };
        server = craneLib.buildPackage (
          packageArgs
          // {
            nativeBuildInputs = [ pkgs.makeWrapper ];
            # Transcoding and analysis tests run before the wrapper exists.
            nativeCheckInputs = [ pkgs.ffmpeg-headless ];
            cargoTestExtraArgs = "--all-targets";
            postInstall = ''
              install -Dm644 LICENSE \
                "$out/share/licenses/shprotify/LICENSE"
              wrapProgram "$out/bin/shprotify" \
                --prefix PATH : ${pkgs.lib.makeBinPath runtimeTools} \
                --set-default SSL_CERT_FILE \
                  ${pkgs.cacert}/etc/ssl/certs/ca-bundle.crt \
                --set-default ORT_DYLIB_PATH ${onnxRuntimeLibrary}
            '';
          }
        );

        web = import ./nix/web.nix {
          inherit pkgs craneLib;
          inherit (workspace) version;
        };

        shprotify =
          pkgs.runCommand "shprotify-${workspace.version}"
            {
              inherit (workspace) version;
              nativeBuildInputs = [ pkgs.makeWrapper ];
              inherit (server) meta;
            }
            ''
              mkdir -p "$out/bin"
              ln -s ${server}/share "$out/share"
              makeWrapper ${server}/bin/shprotify "$out/bin/shprotify" \
                --set SHPROTIFY_BUNDLED_WEB_DIRECTORY "${web}"
            '';

        # Linux images reuse the wrapped package and its runtime closure.
        dockerImage = import ./nix/docker.nix {
          inherit pkgs shprotify cargoPackage;
          revision = self.rev or self.dirtyRev or null;
        };

        documentation = pkgs.callPackage ./nix/docs.nix {
          inherit pkgs;
          inherit (workspace) version;
        };

        mkApp =
          drv:
          flake-utils.lib.mkApp {
            inherit drv;
            name = cargoPackage.name;
          }
          // {
            meta.description = cargoPackage.description;
          };
        app = mkApp shprotify;

        checks = {
          inherit server;
          documentation = documentation;

          # The checked-in schema must match the installed server, offline.
          openapi = pkgs.runCommand "shprotify-openapi" { } ''
            # Use the package's CA bundle for provider startup instead of
            # forwarding the sandbox's nonexistent certificate file.
            unset SSL_CERT_FILE
            ${pkgs.nodejs_24}/bin/node ${./docs/scripts/export-openapi.mjs} \
              --binary ${server}/bin/shprotify \
              --output ${./docs/public/openapi.json} --check
            touch "$out"
          '';

          clippy = craneLib.cargoClippy (
            packageArgs
            // {
              cargoExtraArgs = "--locked --workspace";
              cargoClippyExtraArgs = "--all-targets --all-features -- -D warnings";
            }
          );
          clippy-web = web.clippy;

          rustfmt = craneLib.cargoFmt { inherit (commonArgs) src pname version; };
          # buildPackage already runs every server test before installation.
          tests = server;

          translations =
            let
              # Native catalog tests use a different crate set than the server.
              args = commonArgs // {
                cargoExtraArgs = "--locked -p shprotify-i18n -p shprotify-web";
              };
            in
            craneLib.cargoTest (
              args
              // {
                cargoArtifacts = craneLib.buildDepsOnly args;
              }
            );

          # Exercise installed files and startup without the source checkout.
          runtime = pkgs.runCommand "shprotify-runtime" { } ''
            ${pkgs.python3}/bin/python ${./scripts/check-runtime.py} \
              ${server}/bin/shprotify
            touch "$out"
          '';

          nixfmt =
            pkgs.runCommand "shprotify-nixfmt"
              {
                nativeBuildInputs = [ pkgs.nixfmt ];
              }
              ''
                nixfmt --check ${./flake.nix} ${./nix/docker.nix} ${./nix/docs.nix} ${./nix/web.nix}
                touch "$out"
              '';

          tombi =
            let
              # Tombi's bundled Cargo schema references two external schemas.
              rev = "900a72c47bc8fe9ffc26a086242e1400cb0d8e08";
              lintSchema =
                name: hash:
                pkgs.fetchurl {
                  url = "https://raw.githubusercontent.com/SchemaStore/schemastore/${rev}/src/schemas/json/cargo-lints-${name}.json";
                  inherit hash;
                };
              clippy = lintSchema "clippy" "sha256-BKvj1SrKs5cpPrcx7Y9+pLZrAJzNe9BDgjWQUlRjQhs=";
              rust = lintSchema "rust" "sha256-BLlyUrWK2edDJ528V/utRkIz3wTOdKCn7gtc+kxEUOQ=";
            in
            pkgs.runCommand "shprotify-tombi"
              {
                nativeBuildInputs = [ pkgs.tombi ];
                src = pkgs.lib.cleanSource ./.;
              }
              ''
                export XDG_CACHE_HOME="$TMPDIR/cache"
                schemas="$XDG_CACHE_HOME/tombi/https/www.schemastore.org"
                mkdir -p "$schemas"
                cp ${clippy} "$schemas/cargo-lints-clippy.json"
                cp ${rust} "$schemas/cargo-lints-rust.json"
                cd "$src"
                tombi lint --offline --error-on-warnings
                tombi format --offline --check
                touch "$out"
              '';
        };
      in
      {
        packages = {
          inherit server web;
          default = shprotify;
          "${cargoPackage.name}" = shprotify;
          docs = documentation;
          docsRoot = documentation.override { basePath = "/"; };
        }
        // pkgs.lib.optionalAttrs pkgs.stdenv.hostPlatform.isLinux {
          inherit dockerImage;
        };

        apps = {
          default = app;
          "${cargoPackage.name}" = app;
          server = mkApp server;
        };

        checks = checks // {
          inherit web;
        };

        formatter = pkgs.nixfmt-tree;

        devShells.default = craneLib.devShell {
          inherit checks;

          packages =
            (with pkgs; [
              just
              git-cliff
              # Deno also ships a dx command. Prefer the Dioxus CLI.
              dioxus-cli
              wasm-bindgen-cli
              binaryen
              lld
              nixfmt
              rust-analyzer
              tombi
              nodejs_24
              python3
              graphviz
            ])
            ++ runtimeTools;

          CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_LINKER = "${pkgs.lld}/bin/wasm-ld";
          ORT_DYLIB_PATH = onnxRuntimeLibrary;
          RUST_SRC_PATH = "${pkgs.rustPlatform.rustLibSrc}";
          FONTCONFIG_FILE = pkgs.makeFontsConf {
            fontDirectories = [ pkgs.dejavu_fonts ];
          };
        };
      }
    );
}

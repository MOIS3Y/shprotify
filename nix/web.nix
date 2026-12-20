# Static Dioxus bundle, built independently of the native server.
{
  pkgs,
  craneLib,
  version,
}:
let
  inherit (pkgs) lib;
  root = ../.;
  lock = lib.importTOML ../Cargo.lock;
  bindgen = lib.findFirst (crate: crate.name == "wasm-bindgen") null lock.package;
  wasmBindgen =
    assert bindgen.version == pkgs.wasm-bindgen-cli.version;
    pkgs.wasm-bindgen-cli;
  args = {
    pname = "shprotify-web";
    inherit version;
    src = lib.cleanSourceWith {
      src = root;
      filter =
        path: type:
        craneLib.filterCargoSources path type
        || lib.hasSuffix ".ftl" path
        || path == toString ../clippy.toml
        || path == toString ../crates/web/Dioxus.toml
        || path == toString ../crates/web/index.html
        || path == toString ../crates/web/src/controls/LICENSE-MIT
        || lib.hasPrefix "${toString ../crates/web/assets}/" path
        || (lib.hasPrefix "${toString ../crates/web/src/controls}/" path && lib.hasSuffix ".css" path);
    };
    strictDeps = true;
    CARGO_BUILD_TARGET = "wasm32-unknown-unknown";
    CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_LINKER = "${pkgs.lld}/bin/wasm-ld";
    cargoExtraArgs = "--locked -p shprotify-web";
  };
  # Share the WASM target, source files and dependency cache with Clippy.
  webArgs = args // {
    cargoArtifacts = craneLib.buildDepsOnly args;
  };
in
craneLib.mkCargoDerivation (
  webArgs
  // {
    passthru.clippy = craneLib.cargoClippy (
      webArgs
      // {
        cargoClippyExtraArgs = "-- -D warnings";
      }
    );
    doInstallCargoArtifacts = false;
    allowedReferences = [ ];
    nativeBuildInputs = [
      pkgs.dioxus-cli
      wasmBindgen
      pkgs.binaryen
    ];
    buildPhaseCargoCommand = ''
      componentsSrc="$(dirname "$(realpath "$cargoVendorDir"/*/dioxus-primitives-*)")"
      export RUSTFLAGS="''${RUSTFLAGS:+$RUSTFLAGS }--remap-path-prefix=$cargoVendorDir=/cargo-vendor --remap-path-prefix=$componentsSrc=/dioxus-components"
      dx bundle --package shprotify-web --web --release \
        --locked --offline --out-dir "$TMPDIR/web"
    '';
    installPhaseCommand = ''
      test -s "$TMPDIR/web/public/index.html"
      test -s "$TMPDIR/web/public/assets/logo.svg"
      test -s "$TMPDIR/web/public/assets/apple-touch-icon.png"
      mkdir -p "$out"
      cp -r "$TMPDIR/web/public/." "$out/"
      install -m644 crates/web/src/controls/LICENSE-MIT "$out/LICENSE-MIT"
      # Dioxus embeds compile-time asset paths in the WASM file.
      find "$out" -type f -name '*.wasm' -exec \
        ${lib.getExe pkgs.removeReferencesTo} -t "$componentsSrc" {} +
    '';
  }
)

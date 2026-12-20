# Docker-compatible image built from the same package as `nix build`.
{
  pkgs,
  shprotify,
  cargoPackage,
  revision,
}:
pkgs.dockerTools.buildLayeredImage {
  name = "ghcr.io/mois3y/shprotify";
  tag = cargoPackage.version;

  contents = [
    shprotify
    pkgs.dockerTools.binSh
    pkgs.dockerTools.usrBinEnv
    pkgs.dockerTools.caCertificates
    (pkgs.dockerTools.fakeNss.override {
      extraPasswdLines = [
        "shprotify:x:1000:1000:Shprotify:/data:/sbin/nologin"
      ];
      extraGroupLines = [ "shprotify:x:1000:" ];
    })
  ];

  # Fakeroot records ownership in the archive without requiring root or KVM.
  fakeRootCommands = ''
    mkdir -p data config music tmp
    chmod 0755 config music
    chmod 0750 data
    chmod 1777 tmp
    chown 1000:1000 data
  '';

  config = {
    User = "1000:1000";
    WorkingDir = "/data";
    Entrypoint = [ "${shprotify}/bin/shprotify" ];
    Cmd = [ ];
    StopSignal = "SIGTERM";
    ExposedPorts."3000/tcp" = { };
    Volumes."/data" = { };
    Env = [
      "PATH=${shprotify}/bin:/bin:${pkgs.coreutils}/bin"
      "HOME=/data"
      "XDG_CACHE_HOME=/data/cache"
      "XDG_CONFIG_HOME=/config"
      "TMPDIR=/tmp"
      "SSL_CERT_FILE=/etc/ssl/certs/ca-certificates.crt"
      "SHPROTIFY_DEFAULTS=docker"
    ];
    Labels = {
      "org.opencontainers.image.title" = cargoPackage.name;
      "org.opencontainers.image.description" = cargoPackage.description;
      "org.opencontainers.image.version" = cargoPackage.version;
      "org.opencontainers.image.source" = cargoPackage.repository;
      "org.opencontainers.image.url" = cargoPackage.repository;
      "org.opencontainers.image.documentation" = "https://mois3y.github.io/shprotify/";
      "org.opencontainers.image.licenses" = cargoPackage.license;
    }
    // pkgs.lib.optionalAttrs (revision != null) {
      "org.opencontainers.image.revision" = revision;
    };
  };
}

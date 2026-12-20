{ pkgs ? import <nixpkgs> { } }:

pkgs.mkShell {
  name = "cyber-note-shell";

  nativeBuildInputs = [
    pkgs.cargo
    pkgs.rustc
    pkgs.rustfmt
    pkgs.clippy
    pkgs.pkg-config
  ];

  buildInputs = [
    pkgs.openssl
    pkgs.cacert
    pkgs.gnupg
    pkgs.pinentry-curses
    pkgs.git
    pkgs.nodejs_22
    pkgs.xdg-utils
  ];

  shellHook = ''
    export PKG_CONFIG_PATH="${pkgs.openssl.dev}/lib/pkgconfig''${PKG_CONFIG_PATH:+:$PKG_CONFIG_PATH}"
    echo "🛡️ Cyber-NOte Nix 開發環境已就緒 (cargo / rustc / gpg / node / openssl)"
    echo "💡 提示: 執行 ./deploy.sh 可一鍵部署至 NixOS 或本地環境。"
  '';
}

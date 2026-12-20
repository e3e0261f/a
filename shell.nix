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
    pkgs.xdg-utils
  ];

  shellHook = ''
    export PKG_CONFIG_PATH="${pkgs.openssl.dev}/lib/pkgconfig''${PKG_CONFIG_PATH:+:$PKG_CONFIG_PATH}"
    if [ -t 0 ] && [ -z "''${GPG_TTY:-}" ] && command -v tty >/dev/null 2>&1; then
      export GPG_TTY="$(tty 2>/dev/null || true)"
    fi
    echo "Cyber-NOte Nix 開發環境已就緒 (cargo / rustc / openssl / gpg)"
    echo "提示: 執行 ./deploy.sh 可一鍵拉取、編譯並安裝。"
  '';
}

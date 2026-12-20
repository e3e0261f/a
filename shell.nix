{ pkgs ? import <nixpkgs> { } }:

let
  hasAwsLc = pkgs ? aws-lc;
  awsLcPrefix =
    if hasAwsLc then
      pkgs.symlinkJoin {
        name = "aws-lc-prefix";
        paths = [ (pkgs.lib.getDev pkgs.aws-lc) (pkgs.lib.getLib pkgs.aws-lc) ];
      }
    else
      null;
in
pkgs.mkShell {
  name = "cyber-note-shell";

  nativeBuildInputs = [
    pkgs.cargo
    pkgs.rustc
    pkgs.rustfmt
    pkgs.clippy
    pkgs.pkg-config
    pkgs.cmake
  ];

  buildInputs = [
    (if hasAwsLc then pkgs.aws-lc else pkgs.openssl)
    pkgs.cacert
    pkgs.gnupg
    pkgs.pinentry-curses
    pkgs.git
    pkgs.nodejs_22
    pkgs.xdg-utils
  ];

  shellHook =
    if hasAwsLc then ''
      export AWS_LC_SYS_SYSTEM_DIR="${awsLcPrefix}"
      echo "🛡️ Cyber-NOte Nix 開發環境已就緒 (cargo / rustc / cmake / aws-lc / gpg)"
      echo "💡 提示: 執行 ./deploy.sh 可一鍵拉取、編譯並安裝。"
    '' else ''
      export PKG_CONFIG_PATH="${pkgs.openssl.dev}/lib/pkgconfig''${PKG_CONFIG_PATH:+:$PKG_CONFIG_PATH}"
      export AWS_LC_SYS_USE_SYSTEM=0
      echo "🛡️ Cyber-NOte Nix 開發環境已就緒 (cargo / rustc / cmake / openssl / gpg)"
      echo "💡 提示: 執行 ./deploy.sh 可一鍵拉取、編譯並安裝。"
    '';
}

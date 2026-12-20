{ lib
, stdenv
, rustPlatform
, pkg-config
, cmake
, openssl
, aws-lc ? null
, symlinkJoin
, gnupg
, coreutils
, which
, xdg-utils
, cacert
, makeWrapper
, darwin ? null
}:

let
  lockFilePath = ../Cargo.lock;

  # 過濾不必要的建置暫存與巨大目錄，加速 Nix Store 拷貝
  cleanSrc = lib.cleanSourceWith {
    src = ./..;
    filter = path: type:
      let baseName = baseNameOf (toString path);
      in !(type == "directory" && (
            baseName == "target" ||
            baseName == "node_modules" ||
            baseName == ".git" ||
            baseName == "dist" ||
            baseName == ".cache"
          ))
         && !(type == "regular" && (
            baseName == "a" ||
            lib.hasSuffix ".sock" baseName ||
            lib.hasSuffix ".pid" baseName ||
            lib.hasSuffix ".state" baseName
          ));
  };
in
if !(builtins.pathExists lockFilePath) then
  throw ''
    缺少 Cargo.lock，無法進行可重現的 Nix 建置！
    請在專案根目錄執行以下任一指令產生鎖定檔：
      ./deploy.sh --lock
    或：
      nix-shell --run "cargo generate-lockfile"
  ''
else
rustPlatform.buildRustPackage {
  pname = "cyber-note";
  version = "0.0.4";
  src = cleanSrc;

  cargoLock = {
    lockFile = lockFilePath;
  };

  nativeBuildInputs = [
    pkg-config
    cmake
    makeWrapper
  ];

  # reqwest 0.13 預設使用 rustls + aws-lc-rs (aws-lc-sys)
  # 僅在存在系統 aws-lc 時注入，避免 pkg-config 誤將 OpenSSL 3 當成 AWS-LC
  buildInputs =
    (if aws-lc != null then [ aws-lc ] else [ openssl ])
    ++ lib.optionals stdenv.isDarwin (
      if darwin != null && darwin ? apple_sdk then [
        darwin.apple_sdk.frameworks.Security
        darwin.apple_sdk.frameworks.SystemConfiguration
      ] else [ ]
    );

  # 適配 Nixpkgs 預設的 AWS_LC_SYS_USE_SYSTEM=1：
  # 有系統 aws-lc 時合併 dev/lib 輸出並指向 AWS_LC_SYS_SYSTEM_DIR；否則允許從源碼編譯
  env =
    if aws-lc != null then {
      AWS_LC_SYS_SYSTEM_DIR = symlinkJoin {
        name = "aws-lc-prefix";
        paths = [ (lib.getDev aws-lc) (lib.getLib aws-lc) ];
      };
    } else {
      AWS_LC_SYS_USE_SYSTEM = "0";
    };

  # 執行建置後的 NixOS 深度適配與運行時環境包裹
  postInstall = ''
    if [ ! -f "$out/bin/a" ]; then
      echo "❌ 找不到編譯產出之 a 二進位檔"
      exit 1
    fi

    # 🛡️ 自動包裹運行時必要工具鏈與預設 TLS 憑證庫
    # (Web 引擎為 Rust 原生零依賴，無需打包 Node.js，大幅縮減 Nix 閉包體積)
    wrapProgram "$out/bin/a" \
      --prefix PATH : ${lib.makeBinPath [
        gnupg
        coreutils
        which
        xdg-utils
      ]} \
      --set-default SSL_CERT_FILE "${cacert}/etc/ssl/certs/ca-bundle.crt"

    # 建立 cyber-note 友善別名軟連結
    ln -sf "$out/bin/a" "$out/bin/cyber-note"
  '';

  meta = with lib; {
    description = "Cyber-NOte: 零成本抽象、鎖定 GPG 安全審計的終端與網頁雙引擎筆記系統";
    longDescription = ''
      專為資安攻防與密碼學保密設計的筆記工具。
      具備 GPG 鎖定審計、S2K 65,011,712 輪防量子窮舉對稱加密、
      GitHub Gist 雲端在位原子套殼（In-Place Encapsulate）與多層防禦能力。
    '';
    homepage = "https://github.com/e3e0261f/a";
    license = licenses.mit;
    mainProgram = "a";
    platforms = platforms.unix;
  };
}

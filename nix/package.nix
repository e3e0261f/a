{ lib
, stdenv
, rustPlatform
, pkg-config
, openssl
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
    請在專案根目錄執行以下任一指令產生鎖定檔並納入 git 追蹤：
      ./deploy.sh --lock
    或：
      nix develop --command cargo generate-lockfile && git add Cargo.lock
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
    makeWrapper
  ];

  buildInputs = [
    openssl
  ] ++ lib.optionals stdenv.isDarwin (
    if darwin != null && darwin ? apple_sdk then [
      darwin.apple_sdk.frameworks.Security
      darwin.apple_sdk.frameworks.SystemConfiguration
    ] else [ ]
  );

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

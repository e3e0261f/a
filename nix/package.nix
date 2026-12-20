{ lib
, stdenv
, rustPlatform
, pkg-config
, openssl
, gnupg
, xdg-utils
, cacert
, makeWrapper
, darwin ? null
}:

let
  lockFilePath = ../Cargo.lock;

  # 過濾建置暫存與本機敏感檔案，避免將密鑰/二進位拷貝進全域可讀的 /nix/store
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
            baseName == "token.gpg" ||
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
    makeWrapper
  ];

  # 使用系統 OpenSSL（配合 Cargo.toml 的 reqwest native-tls），
  # 完全避開 aws-lc-sys / cmake / perl 編譯失敗與龐大依賴
  buildInputs = [
    openssl
  ] ++ lib.optionals stdenv.isDarwin (
    if darwin != null && darwin ? apple_sdk then [
      darwin.apple_sdk.frameworks.Security
      darwin.apple_sdk.frameworks.SystemConfiguration
    ] else [ ]
  );

  # 執行建置後的 NixOS 適配與運行時環境包裹
  postInstall = ''
    if [ ! -f "$out/bin/a" ]; then
      echo "❌ 找不到編譯產出之 a 二進位檔"
      exit 1
    fi

    # 僅包裹實際會調用的外部工具與預設 TLS 憑證庫
    # (行程終止已改用 libc::kill；Web 引擎為 Rust 原生零依賴，無需打包 Node.js)
    wrapProgram "$out/bin/a" \
      --prefix PATH : ${lib.makeBinPath [
        gnupg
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

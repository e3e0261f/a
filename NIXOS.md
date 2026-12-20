# ❄️ Cyber-NOte · NixOS 100% 深度適配指南

本專案提供對 **NixOS** 與 **Nix Flakes** 體系的 **100% 原生支援**，並於專案根目錄提供一鍵部署腳本 `./deploy.sh`。

透過 `makeWrapper` 運行時環境包裹（`gnupg`、`coreutils`、`which`、`xdg-utils` 與 `cacert` TLS 憑證庫）、完整的 `nixosModules` 系統級守護服務、`homeManagerModules` 使用者級聲明式配置，以及 XDG / headless systemd 適配，徹底解決 NixOS 純淨隔離環境下 `gpg` 缺失、`pinentry` 阻塞、`xdg-open` 報錯與不可寫入 `/usr/bin` 的痛點。

---

## ⚡ 1. 一鍵部署安裝腳本 (`./deploy.sh`)

專案根目錄的 `deploy.sh` 會自動偵測 NixOS、Nix Flakes、Home Manager、Rust/Cargo、GnuPG 與 `Cargo.lock`：

```bash
# 互動式選擇部署模式（預設會自動拉取 GitHub 最新代碼，並推薦 nix profile 安裝）
./deploy.sh

# NixOS 免 sudo 一鍵拉取最新代碼並安裝至使用者 nix profile（自動處理 Cargo.lock 與 git 追蹤）
./deploy.sh --profile

# 產生 NixOS 系統級模組配置片段 (services.cyber-note)
./deploy.sh --nixos

# 產生 Home Manager 使用者級配置片段 (programs.cyber-note)
./deploy.sh --home-manager

# 僅建置 Nix 套件至 ./result
./deploy.sh --build

# 透過 Cargo 拉取最新代碼、編譯並安裝至 ~/.local/bin/a
./deploy.sh --local

# 跳過自動拉取，直接使用本地代碼編譯安裝（亦可指定 --repo / --branch / --dir）
./deploy.sh --no-pull

# 產生並納入追蹤 Cargo.lock（Nix Flake 建置必要）
./deploy.sh --lock

# 執行環境健康檢查 / 解除安裝
./deploy.sh --check
./deploy.sh --uninstall
```

> **提示**：由於 `Cargo.toml` 採用 **Rust Edition 2024**，Nix Flake 會自動透過 `rust-overlay` 拉取 Rust 1.85+ 工具鏈，無需手動升級本機 `rustc`。

---

## 🚀 2. 免安裝即時體驗

在任何已啟用 Nix Flakes 的系統（NixOS, macOS, Linux）上直接執行：

```bash
# 🎯 直接運行 CLI
nix run github:e3e0261f/a -- --help

# 📝 直接記錄一筆加密筆記
nix run github:e3e0261f/a -- "這是一條受 GPG 保護的隱密訊息"

# 🌐 直接啟動 Rust 原生網頁端管理後台
nix run github:e3e0261f/a#web -- --port 3000
```

---

## 🛠️ 3. 純淨隔離開發環境 (`nix develop`)

進入預先配置好 Rust 2024 工具鏈、OpenSSL、CA 憑證庫、GnuPG、Pinentry 與 Node.js 22 的隔離 Shell：

```bash
nix develop
```

在 Shell 內部：
- 自動掛載 `RUST_SRC_PATH` 與 `PKG_CONFIG_PATH`
- `cargo generate-lockfile` 產生 Nix 建置所需的 `Cargo.lock`
- `cargo build --release` 直接編譯
- `cargo run -- --web --no-open` 啟動無瀏覽器自動彈出之原生 Web 後台

---

## 🛡️ 4. NixOS 系統級模組配置 (`configuration.nix`)

將 Cyber-NOte 作為系統服務整合至 NixOS，提供全域指令與可選的 Systemd 背景常駐 Web 管理引擎：

### (1) 在您的系統 `flake.nix` 中引入輸入：
```nix
{
  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    # 本地專案路徑（或改為 github:e3e0261f/a）
    cyber-note.url = "path:/path/to/a";
  };

  outputs = { self, nixpkgs, cyber-note, ... }: {
    nixosConfigurations.my-nixos-host = nixpkgs.lib.nixosSystem {
      system = "x86_64-linux";
      modules = [
        # 直接引入 Cyber-NOte NixOS 模組（無需手動掛載 overlay）
        cyber-note.nixosModules.default

        # 您的系統設定
        ./configuration.nix
      ];
    };
  };
}
```

### (2) 在 `/etc/nixos/configuration.nix` 啟用服務：
```nix
{ config, pkgs, ... }:

{
  services.cyber-note = {
    enable = true;

    # 自動配置 NixOS GPG Agent 與 pinentry-curses（不劫持 SSH agent）
    enableGpgAgent = true;

    # 可選：註冊 Systemd 背景守護行程常駐運行 Rust 原生 Web 管理儀表板
    web = {
      enable = true;             # 預設 false
      host = "127.0.0.1";        # 預設僅綁定本機；如需區網存取請改為 "0.0.0.0"
      port = 3000;               # 監聽通訊埠
      openFirewall = false;      # 是否自動放行 NixOS 防火牆
      user = "cyber-note";       # 預設自動建立最小權限系統帳號；亦可改為個人帳號以共用 ~/.gnupg
      dataDir = "/var/lib/cyber-note";
      # noteDir = "/var/lib/cyber-note/notes"; # 選填：覆蓋 A_NOTE_DIR
    };
  };
}
```

套用變更：
```bash
sudo nixos-rebuild switch --flake /etc/nixos
```

---

## 🏠 5. Home Manager 使用者級配置 (`home.nix`)

```nix
{ config, pkgs, inputs, ... }:

{
  imports = [
    inputs.cyber-note.homeManagerModules.default
  ];

  programs.cyber-note = {
    enable = true;
    enableZshIntegration = true;
    enableBashIntegration = true;
    enableFishIntegration = true;

    # 選填：聲明式環境變數（留空則由 a --init 設定檔管理）
    # noteDir = "${config.home.homeDirectory}/BOok/NOte";
    # gpgKey  = "YOUR_GPG_KEY_ID";
    # gistId  = "YOUR_GIST_ID";
  };
}
```

---

## 🧩 6. 使用 Nixpkgs Overlay

若您希望在自己的 Flake 中直接使用 `pkgs.cyber-note` 或 `pkgs.a`：

```nix
{
  nixpkgs.overlays = [
    inputs.cyber-note.overlays.default
  ];
}
```
隨後即可使用：
```nix
environment.systemPackages = [ pkgs.cyber-note ];
```

---

## 🎯 7. NixOS 深度適配技術細節

| 挑戰項目 | 標準 Linux 做法 | Cyber-NOte NixOS 適配方案 |
| :--- | :--- | :--- |
| **路徑與 TLS 依賴** | 假定 `/usr/bin/gpg` 與系統憑證存在 | `makeWrapper` 自動包裹 `gnupg`、`coreutils`、`which`、`xdg-utils` 並設定 `--set-default SSL_CERT_FILE` |
| **閉包體積控制** | 連帶打包 Node.js | Web 引擎為 Rust 原生零依賴，移除多餘 `nodejs` 運行時依賴 |
| **Headless 瀏覽器** | 強制執行 `xdg-open` | 偵測 `DISPLAY` / `WAYLAND_DISPLAY` 並新增 `--no-open` 與 `--port` / `PORT` / `CYBER_NOTE_BIND` |
| **XDG 目錄規範** | 硬編碼 `~/.local/share` | 優先遵循 `XDG_DATA_HOME`，相容 Home Manager 與 systemd 隔離目錄 |
| **GPG 密碼輸入** | 依賴外部 GPG 守護程式 | `nixosModules` 自動啟用 `programs.gnupg.agent` 與 `pinentry-curses`（不劫持 SSH） |
| **最小權限服務** | 以 `root` 運行常駐後台 | Systemd 預設自動建立 `cyber-note` 系統帳號、`ProtectSystem = "strict"`、`NoNewPrivileges = true` |
| **Rust 2024 Edition** | 依賴本機 rustc 版本 | 透過 `rust-overlay` 鎖定穩定版 Rust 1.85+，並由 `deploy.sh` 自動生成 `Cargo.lock` |

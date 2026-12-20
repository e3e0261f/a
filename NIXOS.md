# ❄️ Cyber-NOte · 傳統 NixOS 適配指南（無 Flake / 無 Home Manager）

本專案原生支援**傳統 NixOS**（`default.nix`、`shell.nix`、`configuration.nix`、`nix-env`、`nix-build`、`nix-shell`），無需啟用 Flakes 或 Home Manager。

---

## ⚡ 1. 一鍵自動拉取與安裝腳本 (`./deploy.sh`)

專案根目錄的 `deploy.sh` 預設會先從 GitHub（`https://github.com/e3e0261f/a.git`）拉取最新代碼，再自動產生 `Cargo.lock` 並編譯安裝：

```bash
# 一鍵全自動完成拉取、編譯、安裝（無互動確認；NixOS 固定使用 nix-env -if .）
./deploy.sh

# 免 sudo 透過 nix-env -if . 安裝或更新
./deploy.sh --nix-env

# 產生 /etc/nixos/configuration.nix 用的系統模組配置片段
./deploy.sh --nixos

# 僅透過 nix-build 建置套件至 ./result
./deploy.sh --build

# 透過 Cargo 本地編譯並安裝至 ~/.local/bin/a
./deploy.sh --local

# 跳過自動拉取，直接使用本地代碼編譯安裝（亦支援 --repo / --branch / --dir）
./deploy.sh --no-pull

# 僅產生 Cargo.lock / 環境檢查 / 解除安裝
./deploy.sh --lock
./deploy.sh --check
./deploy.sh --uninstall
```

---

## 📦 2. 傳統 Nix 指令直接操作

```bash
# 進入開發環境（Rust / OpenSSL / GnuPG / Pinentry / Node.js 22）
nix-shell

# 產生 Cargo.lock（首次建置必需）
nix-shell --run "cargo generate-lockfile"

# 建置套件至 ./result/bin/a
nix-build

# 安裝至當前使用者環境
nix-env -if .
```

---

## 🛡️ 3. 整合至 `/etc/nixos/configuration.nix`

可直接引入專案中的 `nix/nixos-module.nix`（或執行 `./deploy.sh --nixos` 自動產生配置檔）：

```nix
{ config, pkgs, ... }:

{
  imports = [
    /path/to/a/nix/nixos-module.nix
  ];

  services.cyber-note = {
    enable = true;

    # 自動啟用 GnuPG Agent 與 pinentry-curses（不劫持 SSH agent）
    enableGpgAgent = true;

    # 可選：將 Rust 原生 Web 管理後台註冊為 Systemd 守護服務
    web = {
      enable = true;             # 預設 false
      host = "127.0.0.1";        # 預設僅綁定本機；如需區網存取請改為 "0.0.0.0"
      port = 3000;
      openFirewall = false;
      user = "cyber-note";       # 預設自動建立最小權限系統帳號；亦可改為個人帳號共用 ~/.gnupg
      dataDir = "/var/lib/cyber-note";
      # noteDir = "/var/lib/cyber-note/notes"; # 選填：覆蓋 A_NOTE_DIR
    };
  };
}
```

套用系統配置：

```bash
sudo nixos-rebuild switch
```

---

## 🎯 4. 傳統 NixOS 適配要點

| 項目 | 方案說明 |
| :--- | :--- |
| **運行時路徑與憑證** | `makeWrapper` 自動包裹 `gnupg`、`coreutils`、`which`、`xdg-utils` 並設定 `--set-default SSL_CERT_FILE` |
| **閉包精簡** | Web 引擎為 Rust 原生零依賴，無需打包 Node.js |
| **Headless 支援** | 偵測 `DISPLAY` / `WAYLAND_DISPLAY`，支援 `--no-open`、`--port`、`PORT` 與 `CYBER_NOTE_BIND` |
| **XDG 目錄規範** | 優先遵循 `XDG_DATA_HOME`，未設定時回退至 `~/.local/share/cyber-note` |
| **GPG 代理隔離** | `nix/nixos-module.nix` 自動啟用 `programs.gnupg.agent` 與 `pinentry-curses`（不劫持 SSH） |
| **最小權限服務** | Systemd 預設建立 `cyber-note` 系統帳號並啟用 `ProtectSystem = "strict"` 與 `NoNewPrivileges = true` |

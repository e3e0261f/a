#!/usr/bin/env bash
# deploy.sh — Cyber-NOte (a) NixOS & Linux 通用一鍵部署安裝腳本
# 支援模式：
#   --profile       使用 Nix Flake 安裝/更新至使用者 nix profile（NixOS 推薦）
#   --nixos         產生 NixOS 系統級模組配置片段 (services.cyber-note)
#   --home-manager  產生 Home Manager 使用者級配置片段 (programs.cyber-note)
#   --build         執行 nix build .#a 建置並連結至 ./result
#   --local         使用 Cargo 編譯並安裝至 ~/.local/bin/a
#   --lock          產生並追蹤 Cargo.lock（Nix Flake 必要）
#   --check         檢查 NixOS / Nix / Rust / GPG 運行環境
#   --uninstall     移除 nix profile 與 ~/.local/bin 中的 Cyber-NOte
#   --repo <URL>    指定 GitHub 倉庫網址 (預設: https://github.com/e3e0261f/a.git)
#   --branch <名>   指定分支名稱 (預設: 目前分支或遠端預設分支)
#   --dir <路徑>    獨立執行時的倉庫克隆目錄 (預設: ~/.cache/cyber-note-src)
#   --no-pull       跳過自動拉取 GitHub 最新代碼，直接使用本地檔案
#   --yes, -y       非互動模式（自動確認安全提示）
#   --no-init       安裝完成後不提示執行 a --init
#   --help, -h      顯示說明

set -euo pipefail

ORIG_ARGS=("$@")
SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
cd "$SCRIPT_DIR"

MODE=""
AUTO_YES=0
SKIP_INIT=0
SKIP_PULL=0
REPO_URL="${CYBER_NOTE_REPO:-https://github.com/e3e0261f/a.git}"
REPO_BRANCH="${CYBER_NOTE_BRANCH:-}"
SRC_CLONE_DIR="${CYBER_NOTE_SRC_DIR:-${XDG_CACHE_HOME:-${HOME:-.}/.cache}/cyber-note-src}"
NIX_FLAGS=(--extra-experimental-features "nix-command flakes")
LOCAL_BIN_DIR="${HOME:-.}/.local/bin"
CONFIG_OUT_DIR="${XDG_CONFIG_HOME:-${HOME:-.}/.config}/cyber-note"

# 終端配色 (尊重 NO_COLOR 與非 TTY 輸出)
if [[ -t 1 && -z "${NO_COLOR:-}" ]]; then
  C_RESET=$'\033[0m'
  C_BOLD=$'\033[1m'
  C_CYAN=$'\033[36m'
  C_GREEN=$'\033[32m'
  C_YELLOW=$'\033[33m'
  C_RED=$'\033[31m'
  C_DIM=$'\033[2m'
else
  C_RESET=""
  C_BOLD=""
  C_CYAN=""
  C_GREEN=""
  C_YELLOW=""
  C_RED=""
  C_DIM=""
fi

info()  { printf "%sℹ️  %s%s\n" "$C_CYAN" "$*" "$C_RESET"; }
ok()    { printf "%s✅ %s%s\n" "$C_GREEN" "$*" "$C_RESET"; }
warn()  { printf "%s⚠️  %s%s\n" "$C_YELLOW" "$*" "$C_RESET"; }
err()   { printf "%s❌ %s%s\n" "$C_RED" "$*" "$C_RESET" >&2; }

banner() {
  printf "%s\n" "${C_CYAN}${C_BOLD}"
  cat <<'EOF'
╔══════════════════════════════════════════════════════════════╗
║       🛡️  Cyber-NOte (a) · NixOS & Linux 部署安裝精靈        ║
╚══════════════════════════════════════════════════════════════╝
EOF
  printf "%s" "$C_RESET"
}

usage() {
  cat <<EOF
用法: ./deploy.sh [選項]

選項:
  --profile         使用 Nix Flakes 安裝或更新至 nix profile（NixOS 推薦，免 sudo）
  --nixos           產生 NixOS configuration.nix / flake.nix 系統級模組配置片段
  --home-manager    產生 Home Manager (home.nix) 使用者級配置片段
  --build           僅執行 nix build .#a 建置套件至 ./result
  --local           透過 Cargo 編譯並安裝至 ~/.local/bin/a（非 Nix 環境或開發測試）
  --lock            產生並檢查 Cargo.lock（供 Nix Flakes 可重現建置使用）
  --check           執行環境與依賴健康檢查
  --uninstall       解除安裝已部署的 a / cyber-note
  --repo <URL>      指定 GitHub 倉庫網址（預設: https://github.com/e3e0261f/a.git）
  --branch <分支>   指定要拉取的分支（預設: 目前分支或遠端預設分支）
  --dir <目錄>      在非 Git 目錄獨立執行時的克隆路徑（預設: ~/.cache/cyber-note-src）
  --no-pull         跳過自動拉取 GitHub 最新代碼，直接建置本地版本
  -y, --yes         自動確認安全提示（適合自動化部署）
  --no-init         安裝完成後不詢問是否執行 a --init
  -h, --help        顯示本說明訊息

範例:
  ./deploy.sh                  # 自動拉取最新代碼並編譯安裝（NixOS 預設走 nix profile）
  ./deploy.sh --profile        # 拉取最新代碼並透過 Nix Flake 安裝/更新
  ./deploy.sh --local --yes    # 拉取最新代碼並透過 Cargo 編譯安裝至 ~/.local/bin/a
  ./deploy.sh --no-pull        # 跳過拉取，直接用本地代碼編譯安裝
  ./deploy.sh --nixos          # 產生 NixOS 系統服務設定檔
EOF
}

confirm() {
  local prompt="$1"
  local default="${2:-n}"
  if [[ "$AUTO_YES" -eq 1 ]]; then
    return 0
  fi
  if [[ ! -t 0 ]]; then
    [[ "$default" == "y" ]] && return 0 || return 1
  fi
  local suffix="[y/N]"
  if [[ "$default" == "y" ]]; then
    suffix="[Y/n]"
  fi
  local reply=""
  read -r -p "$prompt $suffix " reply
  reply="${reply:-$default}"
  [[ "$reply" =~ ^[Yy]$ ]]
}

# ──────────────────────────────────────────
# 環境偵測
# ──────────────────────────────────────────
IS_NIXOS=0
HAS_NIX=0
HAS_FLAKES=0
HAS_HM=0
HAS_CARGO=0
HAS_GPG=0
HAS_GIT=0
HAS_PINENTRY=0
HAS_LOCK=0

detect_env() {
  if [[ -f /etc/NIXOS ]] || { [[ -f /etc/os-release ]] && grep -qi '^ID=nixos' /etc/os-release; }; then
    IS_NIXOS=1
  fi
  if command -v nix >/dev/null 2>&1; then
    HAS_NIX=1
    if nix flake --help >/dev/null 2>&1 || nix "${NIX_FLAGS[@]}" flake --help >/dev/null 2>&1; then
      HAS_FLAKES=1
    fi
  fi
  if command -v home-manager >/dev/null 2>&1; then
    HAS_HM=1
  fi
  if command -v cargo >/dev/null 2>&1; then
    HAS_CARGO=1
  fi
  if command -v gpg >/dev/null 2>&1; then
    HAS_GPG=1
  fi
  if command -v git >/dev/null 2>&1; then
    HAS_GIT=1
  fi
  if command -v pinentry >/dev/null 2>&1 || command -v pinentry-curses >/dev/null 2>&1 || command -v pinentry-tty >/dev/null 2>&1; then
    HAS_PINENTRY=1
  fi
  if [[ -f "$SCRIPT_DIR/Cargo.lock" ]]; then
    HAS_LOCK=1
  fi
}

print_status() {
  printf "%s專案目錄: %s%s\n" "$C_DIM" "$SCRIPT_DIR" "$C_RESET"
  echo "------------------------------------------------------------"
  if [[ "$IS_NIXOS" -eq 1 ]]; then
    ok "作業系統: NixOS (原生支援)"
  else
    info "作業系統: $(uname -s) $(uname -m) (非 NixOS，支援 Nix 與 Cargo 模式)"
  fi

  if [[ "$HAS_NIX" -eq 1 ]]; then
    ok "Nix 工具: $(nix --version 2>/dev/null || echo '已安裝')"
  else
    warn "Nix 工具: 未安裝"
  fi

  if [[ "$HAS_HM" -eq 1 ]]; then
    ok "Home Manager: 已偵測"
  else
    printf "   Home Manager: 未偵測（可選）\n"
  fi

  if [[ "$HAS_CARGO" -eq 1 ]]; then
    ok "Rust / Cargo: $(rustc --version 2>/dev/null || cargo --version)"
  else
    warn "Rust / Cargo: 未在目前 PATH（Nix 模式會自動透過 flake 取得）"
  fi

  if [[ "$HAS_GPG" -eq 1 ]]; then
    ok "GnuPG: $(gpg --version 2>/dev/null | head -n1)"
  else
    warn "GnuPG: 未偵測（Nix 安裝模式會自動包裹 gnupg；建議啟用 programs.gnupg.agent）"
  fi

  if [[ "$HAS_PINENTRY" -eq 1 ]]; then
    ok "Pinentry: 已偵測"
  elif [[ "$IS_NIXOS" -eq 1 ]]; then
    warn "Pinentry: 未在 PATH（建議在 NixOS 啟用 services.cyber-note.enableGpgAgent = true）"
  fi

  if [[ "$HAS_LOCK" -eq 1 ]]; then
    ok "Cargo.lock: 已存在"
  else
    warn "Cargo.lock: 尚未產生（Nix Flake 建置前將自動生成）"
  fi
  echo "------------------------------------------------------------"
}

# 檢查 Cargo.toml 的 edition = "2024" 是否被目前 rustc 支援
check_rust_edition_2024() {
  if ! command -v rustc >/dev/null 2>&1; then
    return 1
  fi
  local ver
  ver="$(rustc --version | awk '{print $2}' | cut -d- -f1)"
  local major minor
  major="$(echo "$ver" | cut -d. -f1)"
  minor="$(echo "$ver" | cut -d. -f2)"
  if [[ "$major" -gt 1 ]] || ([[ "$major" -eq 1 ]] && [[ "$minor" -ge 85 ]]); then
    return 0
  fi
  return 1
}

# 確保 Cargo.lock 存在（Nix buildRustPackage 必要）
ensure_cargo_lock() {
  if [[ -f "$SCRIPT_DIR/Cargo.lock" ]]; then
    ok "Cargo.lock 已就緒。"
    return 0
  fi

  info "正在產生 Cargo.lock（Nix Flake 可重現建置必要檔）..."
  if [[ "$HAS_CARGO" -eq 1 ]] && check_rust_edition_2024; then
    cargo generate-lockfile
  elif [[ "$HAS_NIX" -eq 1 && "$HAS_FLAKES" -eq 1 ]]; then
    nix "${NIX_FLAGS[@]}" develop "$SCRIPT_DIR" --command cargo generate-lockfile
  elif [[ "$HAS_CARGO" -eq 1 ]]; then
    warn "偵測到 Rust 版本低於 1.85，仍嘗試產生 Cargo.lock..."
    cargo generate-lockfile
  else
    err "無法產生 Cargo.lock：未找到 Nix (Flakes) 或 Rust/Cargo。"
    err "請先安裝 Nix 或 Rust (>= 1.85)，然後重試。"
    return 1
  fi

  if [[ -f "$SCRIPT_DIR/Cargo.lock" ]]; then
    HAS_LOCK=1
    ok "Cargo.lock 已成功產生。"
  else
    err "Cargo.lock 產生失敗。"
    return 1
  fi
}

# Nix Flakes 僅能讀取 git 已追蹤的檔案；提示/自動暫存相關檔案
ensure_git_tracked_for_flake() {
  if [[ "$HAS_GIT" -ne 1 ]] || ! git rev-parse --is-inside-work-tree >/dev/null 2>&1; then
    return 0
  fi

  local candidates=(flake.nix default.nix shell.nix nix/ Cargo.toml Cargo.lock src/)
  local untracked=()
  local item
  for item in "${candidates[@]}"; do
    if [[ -e "$item" ]]; then
      while IFS= read -r line; do
        if [[ -n "$line" ]]; then
          untracked+=("$line")
        fi
      done < <(git ls-files --others --exclude-standard -- "$item" 2>/dev/null || true)
    fi
  done

  if [[ "${#untracked[@]}" -gt 0 ]]; then
    warn "Nix Flakes 只會讀取已被 Git 追蹤的檔案，以下檔案尚未納入追蹤："
    printf "   %s\n" "${untracked[@]}"
    if confirm "是否執行 git add 將上述檔案納入追蹤（不會自動 commit）？" "y"; then
      git add -- "${untracked[@]}"
      ok "已納入 Git 索引，Nix Flakes 可立即讀取。"
    else
      warn "跳過 git add；若 Nix 建置回報找不到檔案，請手動執行 git add。"
    fi
  fi
}

# 檢查 PATH 中是否包含目標目錄
check_path_hint() {
  local dir="$1"
  if [[ ":${PATH}:" != *":${dir}:"* ]]; then
    warn "$dir 尚未加入您的 PATH！"
    echo "   Bash/Zsh: export PATH=\"$dir:\$PATH\""
    echo "   Fish:     fish_add_path $dir"
  fi
}

post_install_verify() {
  echo ""
  if command -v a >/dev/null 2>&1; then
    ok "驗證成功：a 指令已就緒 -> $(command -v a)"
    if [[ "$SKIP_INIT" -eq 0 && -t 0 && "$AUTO_YES" -eq 0 ]]; then
      if confirm "是否現在執行 'a --init' 進行 GPG 金鑰與 Gist 初始配置？" "n"; then
        a --init
      fi
    fi
  else
    warn "目前 Shell 的 PATH 中尚未看到 'a'（可能需要重新開啟終端或執行 hash -r）。"
  fi
}

# ──────────────────────────────────────────
# 各部署模式實作
# ──────────────────────────────────────────
deploy_nix_profile() {
  if [[ "$HAS_NIX" -ne 1 ]]; then
    err "未偵測到 nix 指令，無法執行 --profile 安裝。"
    err "可改用 './deploy.sh --local' 進行 Cargo 本地安裝。"
    exit 1
  fi

  ensure_cargo_lock
  ensure_git_tracked_for_flake

  info "正在透過 Nix Flake 安裝 Cyber-NOte (a) 至使用者 nix profile..."

  # 若 profile 中已存在同名 cyber-note / a 項目，先安全移除舊版避免衝突
  local existing_matches=()
  if nix "${NIX_FLAGS[@]}" profile list --json >/dev/null 2>&1; then
    local profile_json
    profile_json="$(nix "${NIX_FLAGS[@]}" profile list --json)"
    if command -v python3 >/dev/null 2>&1; then
      while IFS= read -r key; do
        if [[ -n "$key" ]]; then
          existing_matches+=("$key")
        fi
      done < <(printf '%s' "$profile_json" | python3 -c '
import json, sys
data = json.load(sys.stdin)
elems = data.get("elements", {})
if isinstance(elems, dict):
    for k, v in elems.items():
        if k in ("a", "cyber-note") or (isinstance(v, dict) and v.get("attrPath", "").endswith((".a", ".cyber-note"))):
            print(k)
' 2>/dev/null || true)
    fi
  fi

  if [[ "${#existing_matches[@]}" -gt 0 ]]; then
    info "偵測到舊版 nix profile 項目: ${existing_matches[*]}，正在升級取代..."
    for entry in "${existing_matches[@]}"; do
      nix "${NIX_FLAGS[@]}" profile remove "$entry" || true
    done
  fi

  nix "${NIX_FLAGS[@]}" profile install "${SCRIPT_DIR}#a"
  ok "Cyber-NOte (a 與 cyber-note) 已成功安裝至 Nix Profile！"
  echo "   啟動 CLI 狀態: a"
  echo "   啟動原生 Web : a --web"
  echo "   快捷別名     : cyber-note"
  post_install_verify
}

deploy_nix_build() {
  if [[ "$HAS_NIX" -ne 1 ]]; then
    err "未偵測到 nix 指令。"
    exit 1
  fi

  ensure_cargo_lock
  ensure_git_tracked_for_flake

  info "正在執行 nix build .#a ..."
  nix "${NIX_FLAGS[@]}" build "${SCRIPT_DIR}#a"
  ok "建置完成！二進位檔位於: ${SCRIPT_DIR}/result/bin/a"
  echo "   試用執行: ./result/bin/a --help"
}

deploy_nixos_module() {
  ensure_cargo_lock
  ensure_git_tracked_for_flake

  mkdir -p "$CONFIG_OUT_DIR"
  local snippet_file="${CONFIG_OUT_DIR}/cyber-note-nixos.nix"
  local current_user="${USER:-your_username}"

  cat > "$snippet_file" <<EOF
# Cyber-NOte NixOS 系統級模組配置片段
# 由 ./deploy.sh --nixos 自動產生於 $(date -Iseconds)
# 專案路徑: ${SCRIPT_DIR}
#
# 使用方式：
#   1. 在 /etc/nixos/flake.nix 的 inputs 加入：
#        cyber-note.url = "path:${SCRIPT_DIR}";
#        # 或遠端 GitHub:
#        # cyber-note.url = "github:e3e0261f/a";
#   2. 在 nixosConfigurations.<host>.modules 加入：
#        cyber-note.nixosModules.default
#        ./cyber-note-nixos.nix
#   3. 執行: sudo nixos-rebuild switch --flake /etc/nixos#<host>

{ config, pkgs, ... }:

{
  services.cyber-note = {
    enable = true;

    # 自動啟用 GnuPG Agent 與 pinentry-curses（不劫持 SSH agent）
    enableGpgAgent = true;

    # 可選：啟用 Rust 原生 Web 管理後台 Systemd 守護服務
    web = {
      enable = false;          # 改為 true 即可開機常駐
      host = "127.0.0.1";      # 預設僅限本機；如需區網存取請改為 "0.0.0.0"
      port = 3000;
      openFirewall = false;
      # 預設使用最小權限系統帳號 cyber-note；若要存取個人 ~/.gnupg 可改為 "${current_user}"
      user = "cyber-note";
      dataDir = "/var/lib/cyber-note";
    };
  };
}
EOF

  ok "已產生 NixOS 模組配置片段: $snippet_file"
  echo ""
  cat <<EOF
${C_BOLD}下一步（將 Cyber-NOte 納入 NixOS 系統聲明式配置）：${C_RESET}
  1. 在您的系統 flake.nix 加入 input：
     ${C_CYAN}cyber-note.url = "path:${SCRIPT_DIR}";${C_RESET}
     （推送至 GitHub 後亦可改用 ${C_CYAN}"github:e3e0261f/a"${C_RESET}）

  2. 在 nixosSystem modules 引入：
     ${C_CYAN}cyber-note.nixosModules.default${C_RESET}
     ${C_CYAN}${snippet_file}${C_RESET}

  3. 驗證並套用系統配置：
     ${C_CYAN}sudo nixos-rebuild switch --flake /etc/nixos${C_RESET}
EOF

  if [[ "$IS_NIXOS" -eq 1 && -f /etc/nixos/flake.nix && "$AUTO_YES" -eq 0 && -t 0 ]]; then
    echo ""
    if confirm "偵測到 /etc/nixos/flake.nix，是否現在預覽 config 並改用 nix profile 立即安裝 CLI 供即刻使用？" "n"; then
      deploy_nix_profile
    fi
  fi
}

deploy_home_manager() {
  ensure_cargo_lock
  ensure_git_tracked_for_flake

  mkdir -p "$CONFIG_OUT_DIR"
  local hm_snippet="${CONFIG_OUT_DIR}/cyber-note-home.nix"

  cat > "$hm_snippet" <<EOF
# Cyber-NOte Home Manager 使用者級配置片段
# 由 ./deploy.sh --home-manager 自動產生於 $(date -Iseconds)
# 專案路徑: ${SCRIPT_DIR}
#
# 在 home-manager flake.nix 的 inputs 加入：
#   cyber-note.url = "path:${SCRIPT_DIR}";
# 在 home.nix 加入：
#   imports = [ inputs.cyber-note.homeManagerModules.default ];

{ config, pkgs, ... }:

{
  programs.cyber-note = {
    enable = true;

    # 自動建立快捷別名 cn -> a
    enableBashIntegration = true;
    enableZshIntegration = true;
    enableFishIntegration = true;

    # 選填：聲明式預設環境變數（留空則由 a --init 寫入設定檔管理）
    # noteDir = "\${config.home.homeDirectory}/BOok/NOte";
    # gpgKey  = "YOUR_GPG_KEY_ID";
    # gistId  = "YOUR_GIST_ID";
  };
}
EOF

  ok "已產生 Home Manager 配置片段: $hm_snippet"
  echo ""
  cat <<EOF
${C_BOLD}下一步：${C_RESET}
  1. 在 Home Manager 的 flake.nix 加入 input:
     ${C_CYAN}cyber-note.url = "path:${SCRIPT_DIR}";${C_RESET}
  2. 在 home.nix 的 imports 加入:
     ${C_CYAN}inputs.cyber-note.homeManagerModules.default${C_RESET}
     ${C_CYAN}${hm_snippet}${C_RESET}
  3. 執行: ${C_CYAN}home-manager switch${C_RESET}
EOF
}

deploy_local_cargo() {
  info "準備透過 Cargo 編譯並安裝至 ${LOCAL_BIN_DIR}/a ..."

  if [[ "$HAS_CARGO" -eq 1 ]] && check_rust_edition_2024; then
    info "使用本機 Rust Toolchain 編譯 release 版本..."
    cargo build --release
  elif [[ "$HAS_NIX" -eq 1 && "$HAS_FLAKES" -eq 1 ]]; then
    info "本機 Rust 不存在或低於 1.85，改用 nix develop 純淨環境編譯..."
    nix "${NIX_FLAGS[@]}" develop "$SCRIPT_DIR" --command cargo build --release
  else
    err "需要 Rust >= 1.85（支援 Edition 2024）或已安裝 Nix Flakes。"
    exit 1
  fi

  mkdir -p "$LOCAL_BIN_DIR"
  install -m 0755 "$SCRIPT_DIR/target/release/a" "${LOCAL_BIN_DIR}/a"
  ln -sf "${LOCAL_BIN_DIR}/a" "${LOCAL_BIN_DIR}/cyber-note"
  cp -f "$SCRIPT_DIR/target/release/a" "$SCRIPT_DIR/a"

  ok "已安裝至 ${LOCAL_BIN_DIR}/a 與 ${LOCAL_BIN_DIR}/cyber-note"
  check_path_hint "$LOCAL_BIN_DIR"
  post_install_verify
}

uninstall_all() {
  local removed=0

  if [[ "$HAS_NIX" -eq 1 ]]; then
    if nix "${NIX_FLAGS[@]}" profile list --json >/dev/null 2>&1; then
      local profile_json
      profile_json="$(nix "${NIX_FLAGS[@]}" profile list --json)"
      if command -v python3 >/dev/null 2>&1; then
        while IFS= read -r key; do
          if [[ -n "$key" ]]; then
            info "移除 nix profile 項目: $key"
            nix "${NIX_FLAGS[@]}" profile remove "$key" && removed=1
          fi
        done < <(printf '%s' "$profile_json" | python3 -c '
import json, sys
data = json.load(sys.stdin)
elems = data.get("elements", {})
if isinstance(elems, dict):
    for k, v in elems.items():
        if k in ("a", "cyber-note") or (isinstance(v, dict) and v.get("attrPath", "").endswith((".a", ".cyber-note"))):
            print(k)
' 2>/dev/null || true)
      fi
    fi
  fi

  if [[ -f "${LOCAL_BIN_DIR}/a" || -L "${LOCAL_BIN_DIR}/a" ]]; then
    info "移除 ${LOCAL_BIN_DIR}/a"
    rm -f "${LOCAL_BIN_DIR}/a"
    removed=1
  fi
  if [[ -f "${LOCAL_BIN_DIR}/cyber-note" || -L "${LOCAL_BIN_DIR}/cyber-note" ]]; then
    info "移除 ${LOCAL_BIN_DIR}/cyber-note"
    rm -f "${LOCAL_BIN_DIR}/cyber-note"
    removed=1
  fi

  if [[ "$removed" -eq 1 ]]; then
    ok "已完成解除安裝（您的筆記與 GPG 密鑰資料保留於原目錄不受影響）。"
  else
    info "未找到需要移除的安裝項目。"
  fi
}

# ──────────────────────────────────────────
# 自動拉取 GitHub 最新代碼
# ──────────────────────────────────────────
sync_github_repo() {
  if [[ "$SKIP_PULL" -eq 1 ]]; then
    info "已跳過 GitHub 代碼拉取 (--no-pull)，使用本地檔案: $SCRIPT_DIR"
    return 0
  fi

  if [[ "$HAS_GIT" -ne 1 ]]; then
    err "未偵測到 git 指令，無法拉取 GitHub 倉庫最新代碼。"
    err "請先安裝 git，或使用 './deploy.sh --no-pull' 直接以本地檔案建置。"
    exit 1
  fi

  local in_repo=0
  if git -C "$SCRIPT_DIR" rev-parse --is-inside-work-tree >/dev/null 2>&1; then
    in_repo=1
  fi

  if [[ "$in_repo" -eq 0 ]]; then
    info "目前目錄非 Git 倉庫，準備同步至: $SRC_CLONE_DIR"
    if [[ -d "$SRC_CLONE_DIR/.git" ]]; then
      SCRIPT_DIR="$SRC_CLONE_DIR"
      cd "$SCRIPT_DIR"
      info "偵測到既有克隆倉庫，正在拉取最新代碼..."
    else
      mkdir -p "$(dirname -- "$SRC_CLONE_DIR")"
      local clone_args=(clone --depth 1)
      if [[ -n "$REPO_BRANCH" ]]; then
        clone_args+=(--branch "$REPO_BRANCH")
      fi
      clone_args+=("$REPO_URL" "$SRC_CLONE_DIR")
      info "正在從 GitHub 克隆最新代碼: $REPO_URL"
      git "${clone_args[@]}"
      SCRIPT_DIR="$SRC_CLONE_DIR"
      cd "$SCRIPT_DIR"
      ok "已克隆最新代碼 ($(git log -1 --oneline))"
      HAS_LOCK=0
      if [[ -f "$SCRIPT_DIR/Cargo.lock" ]]; then
        HAS_LOCK=1
      fi
      return 0
    fi
  fi

  # 記錄更新前的 HEAD 與 deploy.sh 雜湊，若腳本自身更新則自動重啟執行
  local old_head=""
  old_head="$(git rev-parse HEAD 2>/dev/null || true)"
  local old_self_sum=""
  if command -v sha256sum >/dev/null 2>&1 && [[ -f "$SCRIPT_DIR/deploy.sh" ]]; then
    old_self_sum="$(sha256sum "$SCRIPT_DIR/deploy.sh" | awk '{print $1}')"
  fi

  # 確認遠端與目標分支
  local remote_name="origin"
  if ! git remote get-url "$remote_name" >/dev/null 2>&1; then
    info "尚未設定 origin 遠端，正在加入: $REPO_URL"
    git remote add "$remote_name" "$REPO_URL"
  fi

  local branch="$REPO_BRANCH"
  if [[ -z "$branch" ]]; then
    branch="$(git branch --show-current 2>/dev/null || true)"
  fi
  if [[ -z "$branch" ]]; then
    branch="$(git symbolic-ref --short "refs/remotes/${remote_name}/HEAD" 2>/dev/null | sed "s|^${remote_name}/||" || true)"
  fi

  # 檢查工作區是否乾淨，避免覆蓋使用者未提交的修改
  local dirty=""
  dirty="$(git status --porcelain 2>/dev/null || true)"
  if [[ -n "$dirty" ]]; then
    warn "偵測到本地有未提交的修改，為避免遺失變更："
    if confirm "是否暫存本地修改 (git stash) 並拉取最新代碼？" "n"; then
      git stash push -u -m "deploy.sh auto-stash $(date -Iseconds)"
      ok "本地修改已暫存，完成後可用 'git stash pop' 還原。"
    else
      warn "已略過 git pull，繼續使用目前本地代碼編譯安裝。"
      return 0
    fi
  fi

  local remote_url=""
  remote_url="$(git remote get-url "$remote_name" 2>/dev/null || printf '%s' "$REPO_URL")"
  info "正在從 ${remote_url} 拉取最新代碼..."

  if [[ -n "$branch" ]]; then
    git fetch --prune "$remote_name" "$branch"
    git pull --ff-only "$remote_name" "$branch"
  else
    git fetch --prune "$remote_name"
    git pull --ff-only "$remote_name"
  fi

  local new_head=""
  new_head="$(git rev-parse HEAD 2>/dev/null || true)"
  if [[ "$old_head" != "$new_head" ]]; then
    ok "代碼已更新至最新版本: $(git log -1 --oneline)"
  else
    ok "已是最新代碼: $(git log -1 --oneline)"
  fi

  if [[ -f "$SCRIPT_DIR/Cargo.lock" ]]; then
    HAS_LOCK=1
  else
    HAS_LOCK=0
  fi

  # 若拉取後 deploy.sh 本身有更新，則自動以新腳本接續執行（附加 --no-pull 避免無限循環）
  if [[ -n "$old_self_sum" ]] && command -v sha256sum >/dev/null 2>&1 && [[ -f "$SCRIPT_DIR/deploy.sh" ]]; then
    local new_self_sum=""
    new_self_sum="$(sha256sum "$SCRIPT_DIR/deploy.sh" | awk '{print $1}')"
    if [[ "$old_self_sum" != "$new_self_sum" ]]; then
      info "偵測到 deploy.sh 已更新，自動切換至新版腳本繼續編譯安裝..."
      chmod +x "$SCRIPT_DIR/deploy.sh" 2>/dev/null || true
      exec bash "$SCRIPT_DIR/deploy.sh" ${ORIG_ARGS[@]+"${ORIG_ARGS[@]}"} --no-pull
    fi
  fi
}

# ──────────────────────────────────────────
# 參數解析
# ──────────────────────────────────────────
while [[ $# -gt 0 ]]; do
  case "$1" in
    --profile)      MODE="profile" ;;
    --nixos)        MODE="nixos" ;;
    --home-manager) MODE="home-manager" ;;
    --build)        MODE="build" ;;
    --local)        MODE="local" ;;
    --lock)         MODE="lock" ;;
    --check)        MODE="check" ;;
    --uninstall)    MODE="uninstall" ;;
    --pull|--update) ;;
    --no-pull|--skip-pull) SKIP_PULL=1 ;;
    --repo)
      if [[ $# -lt 2 ]]; then
        err "--repo 需要提供 Git URL 參數。"
        exit 1
      fi
      REPO_URL="$2"
      shift
      ;;
    --repo=*)       REPO_URL="${1#--repo=}" ;;
    --branch)
      if [[ $# -lt 2 ]]; then
        err "--branch 需要提供分支名稱。"
        exit 1
      fi
      REPO_BRANCH="$2"
      shift
      ;;
    --branch=*)     REPO_BRANCH="${1#--branch=}" ;;
    --dir)
      if [[ $# -lt 2 ]]; then
        err "--dir 需要提供目錄路徑。"
        exit 1
      fi
      SRC_CLONE_DIR="$2"
      shift
      ;;
    --dir=*)        SRC_CLONE_DIR="${1#--dir=}" ;;
    -y|--yes)       AUTO_YES=1 ;;
    --no-init)      SKIP_INIT=1 ;;
    -h|--help)      usage; exit 0 ;;
    *)
      err "未知參數: $1"
      usage
      exit 1
      ;;
  esac
  shift
done

banner
detect_env
print_status

# 互動式選單（未指定模式時）
if [[ -z "$MODE" ]]; then
  if [[ ! -t 0 ]]; then
    if [[ "$HAS_NIX" -eq 1 ]]; then
      MODE="profile"
    else
      MODE="local"
    fi
  else
    echo ""
    printf "%s請選擇部署模式：%s\n" "$C_BOLD" "$C_RESET"
    if [[ "$HAS_NIX" -eq 1 ]]; then
      echo "  1) [推薦] Nix Profile 一鍵安裝 (nix profile install .#a)"
      echo "  2) 生成 NixOS 系統級模組配置片段 (services.cyber-note)"
      echo "  3) 生成 Home Manager 使用者級配置片段 (programs.cyber-note)"
      echo "  4) 僅執行 nix build .#a 建置至 ./result"
      echo "  5) Cargo 本地編譯並安裝至 ~/.local/bin/a"
      echo "  6) 解除安裝"
      echo "  q) 離開"
      echo ""
      read -r -p "請輸入選項 [預設 1]: " choice
      choice="${choice:-1}"
      case "$choice" in
        1) MODE="profile" ;;
        2) MODE="nixos" ;;
        3) MODE="home-manager" ;;
        4) MODE="build" ;;
        5) MODE="local" ;;
        6) MODE="uninstall" ;;
        q|Q) info "已取消部署。"; exit 0 ;;
        *) err "無效選項: $choice"; exit 1 ;;
      esac
    else
      echo "  1) [推薦] Cargo 本地編譯並安裝至 ~/.local/bin/a"
      echo "  2) 生成 NixOS 系統級模組配置片段 (services.cyber-note)"
      echo "  3) 生成 Home Manager 使用者級配置片段 (programs.cyber-note)"
      echo "  4) 解除安裝"
      echo "  q) 離開"
      echo ""
      read -r -p "請輸入選項 [預設 1]: " choice
      choice="${choice:-1}"
      case "$choice" in
        1) MODE="local" ;;
        2) MODE="nixos" ;;
        3) MODE="home-manager" ;;
        4) MODE="uninstall" ;;
        q|Q) info "已取消部署。"; exit 0 ;;
        *) err "無效選項: $choice"; exit 1 ;;
      esac
    fi
  fi
fi

echo ""
case "$MODE" in
  profile)
    sync_github_repo
    deploy_nix_profile
    ;;
  nixos)
    sync_github_repo
    deploy_nixos_module
    ;;
  home-manager)
    sync_github_repo
    deploy_home_manager
    ;;
  build)
    sync_github_repo
    deploy_nix_build
    ;;
  local)
    sync_github_repo
    deploy_local_cargo
    ;;
  lock)         ensure_cargo_lock && ensure_git_tracked_for_flake ;;
  check)
    if [[ "$HAS_CARGO" -eq 1 ]]; then
      if check_rust_edition_2024; then
        ok "Rust Edition 2024 支援確認通過。"
      else
        warn "本機 Rust 版本低於 1.85，建議透過 Nix Flake (./deploy.sh --profile) 建置。"
      fi
    fi
    ok "環境檢查完成。"
    ;;
  uninstall)    uninstall_all ;;
esac

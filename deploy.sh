#!/usr/bin/env bash
# deploy.sh — Cyber-NOte (a) 傳統 NixOS（無 Flake / 無 Home Manager）與 Linux 部署安裝腳本
# 預設會自動從 GitHub 拉取最新代碼，並編譯安裝。
#
# 支援模式：
#   --nix-env       使用傳統 nix-env -if . 安裝/更新至使用者環境（NixOS 推薦，免 sudo）
#   --nixos         產生傳統 /etc/nixos/configuration.nix 模組配置片段
#   --build         執行傳統 nix-build 建置並連結至 ./result
#   --local         使用 Cargo 編譯並安裝至 ~/.local/bin/a（缺失工具時自動改用 nix-shell）
#   --lock          產生 Cargo.lock（供 nix-build / nix-env 可重現建置使用）
#   --check         檢查 NixOS / nix-env / nix-build / nix-shell / Rust / GPG 環境
#   --uninstall     移除 nix-env 與 ~/.local/bin 中的 Cyber-NOte
#   --repo <URL>    指定 GitHub 倉庫網址（預設: https://github.com/e3e0261f/a.git）
#   --branch <名>   指定要拉取的分支（預設: 目前分支或遠端預設分支）
#   --dir <路徑>    獨立執行時的倉庫克隆目錄（預設: ~/.cache/cyber-note-src）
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
LOCAL_BIN_DIR="${HOME:-.}/.local/bin"
CONFIG_OUT_DIR="${XDG_CONFIG_HOME:-${HOME:-.}/.config}/cyber-note"

# 終端配色（尊重 NO_COLOR 與非 TTY 輸出）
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
║      🛡️  Cyber-NOte (a) · 傳統 NixOS & Linux 部署安裝        ║
╚══════════════════════════════════════════════════════════════╝
EOF
  printf "%s" "$C_RESET"
}

usage() {
  cat <<EOF
用法: ./deploy.sh [選項]

選項:
  --nix-env         使用 nix-env -if . 安裝或更新（傳統 NixOS 推薦，免 sudo）
  --nixos           產生 /etc/nixos/configuration.nix 用的系統模組配置片段
  --build           僅執行 nix-build 建置套件至 ./result
  --local           透過 Cargo 編譯並安裝至 ~/.local/bin/a
  --lock            產生 Cargo.lock（供 nix-build / nix-env 使用）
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
  ./deploy.sh                  # 自動拉取最新代碼並編譯安裝（NixOS 預設走 nix-env）
  ./deploy.sh --nix-env        # 拉取最新代碼並透過 nix-env 安裝/更新
  ./deploy.sh --nixos          # 產生傳統 configuration.nix 配置片段
  ./deploy.sh --local --yes    # 拉取最新代碼並透過 Cargo 編譯安裝至 ~/.local/bin/a
  ./deploy.sh --no-pull        # 跳過拉取，直接用本地代碼編譯安裝
EOF
}

confirm() {
  local prompt="$1"
  local default="${2:-n}"
  if [[ "$AUTO_YES" -eq 1 ]]; then
    return 0
  fi
  if [[ ! -t 0 ]]; then
    if [[ "$default" == "y" ]]; then
      return 0
    else
      return 1
    fi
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
HAS_NIX_ENV=0
HAS_NIX_BUILD=0
HAS_NIX_SHELL=0
HAS_CARGO=0
HAS_GPG=0
HAS_GIT=0
HAS_PINENTRY=0
HAS_LOCK=0

detect_env() {
  if [[ -f /etc/NIXOS ]] || { [[ -f /etc/os-release ]] && grep -qi '^ID=nixos' /etc/os-release; }; then
    IS_NIXOS=1
  fi
  if command -v nix-env >/dev/null 2>&1; then
    HAS_NIX_ENV=1
  fi
  if command -v nix-build >/dev/null 2>&1; then
    HAS_NIX_BUILD=1
  fi
  if command -v nix-shell >/dev/null 2>&1; then
    HAS_NIX_SHELL=1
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
    ok "作業系統: NixOS（傳統配置模式：default.nix / configuration.nix）"
  else
    info "作業系統: $(uname -s) $(uname -m)"
  fi

  if [[ "$HAS_NIX_ENV" -eq 1 || "$HAS_NIX_BUILD" -eq 1 ]]; then
    ok "傳統 Nix 工具: nix-env/nix-build 已就緒"
  else
    warn "傳統 Nix 工具: 未安裝"
  fi

  if [[ "$HAS_NIX_SHELL" -eq 1 ]]; then
    ok "nix-shell: 已就緒"
  else
    printf "   nix-shell: 未偵測\n"
  fi

  if [[ "$HAS_CARGO" -eq 1 ]]; then
    ok "Rust / Cargo: $(rustc --version 2>/dev/null || cargo --version)"
  else
    warn "Rust / Cargo: 未在目前 PATH（Nix 模式會自動透過 default.nix / shell.nix 取得）"
  fi

  if [[ "$HAS_GPG" -eq 1 ]]; then
    ok "GnuPG: $(gpg --version 2>/dev/null | head -n1)"
  else
    warn "GnuPG: 未偵測（Nix 安裝模式會自動包裹 gnupg）"
  fi

  if [[ "$HAS_PINENTRY" -eq 1 ]]; then
    ok "Pinentry: 已偵測"
  elif [[ "$IS_NIXOS" -eq 1 ]]; then
    warn "Pinentry: 未在 PATH（建議在 configuration.nix 啟用 services.cyber-note.enableGpgAgent = true）"
  fi

  if [[ "$HAS_LOCK" -eq 1 ]]; then
    ok "Cargo.lock: 已存在"
  else
    warn "Cargo.lock: 尚未產生（Nix 建置前將自動生成）"
  fi
  echo "------------------------------------------------------------"
}

# 檢查 Cargo.toml 的 edition = "2024" 是否被目前 rustc 支援
check_rust_edition_2024() {
  if ! command -v rustc >/dev/null 2>&1; then
    return 1
  fi
  local ver major minor
  ver="$(rustc --version | awk '{print $2}' | cut -d- -f1)"
  major="$(echo "$ver" | cut -d. -f1)"
  minor="$(echo "$ver" | cut -d. -f2)"
  if [[ "$major" -gt 1 ]] || { [[ "$major" -eq 1 ]] && [[ "$minor" -ge 85 ]]; }; then
    return 0
  fi
  return 1
}

# 確保 Cargo.lock 存在且與當前依賴相容（nix-build / nix-env 必要）
ensure_cargo_lock() {
  local need_regen=0
  local lock_path="$SCRIPT_DIR/Cargo.lock"

  if [[ -f "$lock_path" ]]; then
    if grep -qE 'name = "(aws-lc-sys|tokio)"' "$lock_path" 2>/dev/null; then
      warn "偵測到舊版 Cargo.lock 仍引用已移除的依賴（aws-lc-sys / tokio），正在自動重新產生..."
      need_regen=1
    else
      HAS_LOCK=1
      ok "Cargo.lock 已就緒。"
      return 0
    fi
  else
    info "正在產生 Cargo.lock（Nix 可重現建置必要檔）..."
    need_regen=1
  fi

  if [[ "$need_regen" -eq 1 ]]; then
    local lock_bak=""
    if [[ -f "$lock_path" ]]; then
      lock_bak="${lock_path}.bak.$$"
      cp -f "$lock_path" "$lock_bak"
      rm -f "$lock_path"
    fi

    local gen_ok=0
    if [[ "$HAS_CARGO" -eq 1 ]] && check_rust_edition_2024; then
      if cargo generate-lockfile; then
        gen_ok=1
      fi
    elif [[ "$HAS_NIX_SHELL" -eq 1 ]]; then
      if nix-shell "$SCRIPT_DIR/shell.nix" --run "cargo generate-lockfile"; then
        gen_ok=1
      fi
    elif [[ "$HAS_CARGO" -eq 1 ]]; then
      warn "偵測到 Rust 版本低於 1.85，仍嘗試產生 Cargo.lock..."
      if cargo generate-lockfile; then
        gen_ok=1
      fi
    else
      if [[ -n "$lock_bak" ]]; then
        mv -f "$lock_bak" "$lock_path"
      fi
      err "無法產生 Cargo.lock：未找到 nix-shell 或 Rust/Cargo。"
      err "請先在 NixOS 啟用 nix-shell 或安裝 Rust (>= 1.85)，然後重試。"
      return 1
    fi

    if [[ "$gen_ok" -eq 1 && -f "$lock_path" ]]; then
      if [[ -n "$lock_bak" ]]; then
        rm -f "$lock_bak"
      fi
      HAS_LOCK=1
      ok "Cargo.lock 已成功更新。"
    else
      if [[ -n "$lock_bak" ]]; then
        mv -f "$lock_bak" "$lock_path"
      fi
      err "Cargo.lock 產生失敗。"
      return 1
    fi
  fi
}

check_path_hint() {
  local dir="$1"
  if [[ ":${PATH}:" != *":${dir}:"* ]]; then
    warn "$dir 尚未加入您的 PATH！"
    echo "   Bash/Zsh: export PATH=\"$dir:\$PATH\""
    echo "   Fish:     fish_add_path $dir"
  fi
}

INSTALLED_A_PATH=""
REMOVED_SHADOW_LOCAL=0

post_install_verify() {
  local data_dir="${XDG_DATA_HOME:-${HOME:-.}/.local/share}/cyber-note"
  local commit_info=""
  if git -C "$SCRIPT_DIR" rev-parse --short HEAD >/dev/null 2>&1; then
    commit_info="$(git -C "$SCRIPT_DIR" rev-parse --short HEAD)"
  fi

  hash -r 2>/dev/null || true
  echo ""
  if ! command -v a >/dev/null 2>&1; then
    err "驗證失敗：目前 PATH 中找不到剛安裝的 'a' 指令！"
    if [[ -n "$INSTALLED_A_PATH" ]]; then
      err "本次安裝位置: $INSTALLED_A_PATH"
    fi
    exit 1
  fi

  local resolved_a=""
  resolved_a="$(command -v a)"
  local actual_real=""
  actual_real="$(readlink -f "$resolved_a" 2>/dev/null || printf '%s' "$resolved_a")"

  if [[ -n "$INSTALLED_A_PATH" ]]; then
    local expected_real=""
    expected_real="$(readlink -f "$INSTALLED_A_PATH" 2>/dev/null || printf '%s' "$INSTALLED_A_PATH")"
    if [[ "$actual_real" != "$expected_real" ]]; then
      err "驗證失敗：執行 'a' 實際會跑到舊版/其他路徑，而非本次剛安裝的新版！"
      echo "   本次安裝位置: ${INSTALLED_A_PATH} -> ${expected_real}"
      echo "   目前實際執行: ${resolved_a} -> ${actual_real}"
      local p=""
      local old_ifs="$IFS"
      IFS=":"
      for p in $PATH; do
        if [[ -n "$p" && -x "$p/a" && ! -d "$p/a" ]]; then
          echo "   PATH 候選: $p/a"
        fi
      done
      IFS="$old_ifs"
      exit 1
    fi
  fi

  if [[ -n "$commit_info" ]]; then
    ok "驗證成功：執行 'a' 將使用本次剛安裝的新版 -> ${resolved_a} (commit ${commit_info})"
  else
    ok "驗證成功：執行 'a' 將使用本次剛安裝的新版 -> ${resolved_a}"
  fi
  if [[ "$actual_real" != "$resolved_a" ]]; then
    printf "   指向目標: %s\n" "$actual_real"
  fi

  if [[ "$REMOVED_SHADOW_LOCAL" -eq 1 ]]; then
    warn "已自動移除遮蔽新版的舊版 ${LOCAL_BIN_DIR}/a；若目前終端剛執行過舊版 a，請執行 hash -r 或重開終端。"
  fi

  info "持久化設定已完整保留（不會因更新被重置）：${CONFIG_OUT_DIR}/config.json | ${data_dir}"
  info "提示: 首次使用可執行 'a --init' 進行 GPG 金鑰與 Gist 初始配置。"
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
      if [[ -f "$SCRIPT_DIR/Cargo.lock" ]]; then
        HAS_LOCK=1
      else
        HAS_LOCK=0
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

  local remote_url=""
  remote_url="$(git remote get-url "$remote_name" 2>/dev/null || printf '%s' "$REPO_URL")"
  info "正在從 ${remote_url} 拉取最新代碼..."

  if [[ -n "$branch" ]]; then
    git fetch --prune "$remote_name" "$branch"
  else
    git fetch --prune "$remote_name"
  fi
  # 直接對齊遠端最新提交，略過所有確認（保留未追蹤的 Cargo.lock / target）
  git reset --hard FETCH_HEAD

  local new_head=""
  new_head="$(git rev-parse HEAD 2>/dev/null || true)"
  if [[ "$old_head" != "$new_head" ]]; then
    ok "代碼已更新至最新版本: $(git log -1 --oneline)"
    if [[ -n "$old_head" && -n "$new_head" ]]; then
      echo "------------------------------------------------------------"
      info "更新內容摘要 (${old_head:0:7}..${new_head:0:7}):"
      git log --oneline "${old_head}..${new_head}" || true
      echo ""
      local color_flag="--no-color"
      if [[ -t 1 && -z "${NO_COLOR:-}" ]]; then
        color_flag="--color=always"
      fi
      git diff "$color_flag" --name-status "${old_head}..${new_head}" || true
      git diff --shortstat "${old_head}..${new_head}" || true
      info "如需查看完整差異: git diff ${old_head:0:7}..${new_head:0:7}"
      echo "------------------------------------------------------------"
    fi
  else
    ok "已是最新代碼: $(git log -1 --oneline)"
  fi

  if [[ -f "$SCRIPT_DIR/Cargo.lock" ]]; then
    HAS_LOCK=1
  else
    HAS_LOCK=0
  fi

  # 若拉取後 deploy.sh 本身有更新，則自動以新版腳本接續執行（附加 --no-pull 避免無限循環）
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
# 各部署模式實作
# ──────────────────────────────────────────
is_nix_profile_manifest() {
  local xdg_profile="${XDG_STATE_HOME:-${HOME:-.}/.local/state}/nix/profiles/profile"
  if [[ -f "${xdg_profile}/manifest.json" ]]; then
    return 0
  fi
  if [[ -e "${HOME:-.}/.nix-profile" ]]; then
    local resolved=""
    resolved="$(readlink -f "${HOME:-.}/.nix-profile" 2>/dev/null || true)"
    if [[ -n "$resolved" && -f "${resolved}/manifest.json" ]]; then
      return 0
    fi
  fi
  return 1
}

remove_cyber_note_from_nix_profile() {
  nix --extra-experimental-features nix-command profile remove --regex '.*cyber-note.*' >/dev/null 2>&1 || true
  local old_sp=""
  local list_out=""
  list_out="$(nix --extra-experimental-features nix-command profile list 2>/dev/null || true)"
  if [[ -n "$list_out" ]]; then
    while IFS= read -r old_sp; do
      if [[ -n "$old_sp" ]]; then
        nix --extra-experimental-features nix-command profile remove "$old_sp" >/dev/null 2>&1 || true
      fi
    done < <(printf '%s\n' "$list_out" | grep -oE '/nix/store/[^[:space:]]*-(cyber-note|a-[0-9])[^[:space:]]*' | sort -u || true)
  fi
}

cleanup_shadowing_local_bin() {
  local nix_bin_a="$1"
  if [[ -x "$nix_bin_a" ]]; then
    if [[ -e "${LOCAL_BIN_DIR}/a" || -L "${LOCAL_BIN_DIR}/a" ]]; then
      local local_real=""
      local nix_real=""
      local_real="$(readlink -f "${LOCAL_BIN_DIR}/a" 2>/dev/null || printf '%s' "${LOCAL_BIN_DIR}/a")"
      nix_real="$(readlink -f "$nix_bin_a" 2>/dev/null || printf '%s' "$nix_bin_a")"
      if [[ "$local_real" != "$nix_real" ]]; then
        info "自動移除遮蔽新版的舊版二進位: ${LOCAL_BIN_DIR}/a"
        rm -f "${LOCAL_BIN_DIR}/a"
        REMOVED_SHADOW_LOCAL=1
      fi
    fi
    if [[ -e "${LOCAL_BIN_DIR}/cyber-note" || -L "${LOCAL_BIN_DIR}/cyber-note" ]]; then
      rm -f "${LOCAL_BIN_DIR}/cyber-note"
    fi
  fi
}

deploy_nix_env() {
  if [[ "$HAS_NIX_ENV" -ne 1 && "$HAS_NIX_BUILD" -ne 1 ]]; then
    err "未偵測到 nix-env / nix-build 指令，無法執行 Nix 安裝。"
    err "可改用 './deploy.sh --local' 進行 Cargo 本地安裝。"
    exit 1
  fi

  ensure_cargo_lock

  local nix_profile_a="${HOME:-.}/.nix-profile/bin/a"

  if is_nix_profile_manifest; then
    if [[ "$HAS_NIX_BUILD" -ne 1 ]] || ! command -v nix >/dev/null 2>&1; then
      err "偵測到現有 profile 為 manifest.json 格式（與 nix-env 不相容），但缺少 nix-build 或 nix 指令。"
      exit 1
    fi
    info "偵測到現有 profile 為 manifest.json 格式，改以傳統 nix-build（無 Flake）建置並更新至既有 profile..."
    local store_path=""
    store_path="$(nix-build --no-out-link "$SCRIPT_DIR" | tail -n1)"
    if [[ -z "$store_path" || ! -x "${store_path}/bin/a" ]]; then
      err "nix-build 未產生有效的 ${store_path}/bin/a"
      exit 1
    fi
    remove_cyber_note_from_nix_profile
    local install_err=""
    if ! install_err="$(nix --extra-experimental-features nix-command profile install "$store_path" 2>&1)"; then
      local add_err=""
      if ! add_err="$(nix --extra-experimental-features nix-command profile add "$store_path" 2>&1)"; then
        err "寫入 Nix profile 失敗："
        printf '%s\n' "$install_err" >&2
        if [[ "$add_err" != "$install_err" ]]; then
          printf '%s\n' "$add_err" >&2
        fi
        exit 1
      fi
    fi

    if [[ ! -x "$nix_profile_a" ]]; then
      err "安裝後找不到 ${nix_profile_a}，請確認 Nix profile 狀態。"
      exit 1
    fi
    local profile_real=""
    local built_real=""
    profile_real="$(readlink -f "$nix_profile_a" 2>/dev/null || printf '%s' "$nix_profile_a")"
    built_real="$(readlink -f "${store_path}/bin/a" 2>/dev/null || printf '%s' "${store_path}/bin/a")"
    if [[ "$profile_real" != "$built_real" ]]; then
      err "profile 指向的不是本次剛建置的新版！"
      echo "   本次建置: ${built_real}"
      echo "   profile : ${profile_real}"
      exit 1
    fi
  else
    if [[ "$HAS_NIX_ENV" -ne 1 ]]; then
      err "未偵測到 nix-env 指令，無法執行 --nix-env 安裝。"
      err "可改用 './deploy.sh --local' 進行 Cargo 本地安裝。"
      exit 1
    fi
    info "正在透過傳統 nix-env 編譯並安裝 Cyber-NOte (a)..."
    nix-env -if "$SCRIPT_DIR"
  fi

  cleanup_shadowing_local_bin "$nix_profile_a"
  INSTALLED_A_PATH="$nix_profile_a"

  ok "Cyber-NOte (a 與 cyber-note) 已成功安裝至使用者環境！"
  echo "   啟動 CLI 狀態: a"
  echo "   啟動原生 Web : a --web"
  echo "   快捷別名     : cyber-note"
  post_install_verify
}

deploy_nix_build() {
  if [[ "$HAS_NIX_BUILD" -ne 1 ]]; then
    err "未偵測到 nix-build 指令。"
    exit 1
  fi

  ensure_cargo_lock

  info "正在執行 nix-build ..."
  nix-build "$SCRIPT_DIR"
  ok "建置完成！二進位檔位於: ${SCRIPT_DIR}/result/bin/a"
  echo "   試用執行: ./result/bin/a --help"
}

deploy_nixos_module() {
  ensure_cargo_lock

  mkdir -p "$CONFIG_OUT_DIR"
  local snippet_file="${CONFIG_OUT_DIR}/cyber-note-nixos.nix"
  local current_user="${USER:-your_username}"

  cat > "$snippet_file" <<EOF
# Cyber-NOte 傳統 NixOS 模組配置片段（無 Flake / 無 Home Manager）
# 由 ./deploy.sh --nixos 自動產生於 $(date -Iseconds)
# 專案路徑: ${SCRIPT_DIR}
#
# 使用方式：
#   1. 在 /etc/nixos/configuration.nix 的 imports 加入：
#        ${snippet_file}
#   2. 執行: sudo nixos-rebuild switch

{ config, pkgs, ... }:

{
  imports = [
    ${SCRIPT_DIR}/nix/nixos-module.nix
  ];

  services.cyber-note = {
    enable = true;

    # 自動啟用 GnuPG Agent、pinentry-curses 與 GPG_TTY（不劫持 SSH agent）
    enableGpgAgent = true;

    # 選填：對接聲明式只讀配置 (A_CONFIG) 或外部密鑰 (sops-nix / agenix -> A_TOKEN_FILE)
    # configFile = "/etc/cyber-note/config.json";
    # tokenFile = "/run/secrets/github_token";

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

  ok "已產生傳統 NixOS 配置片段: $snippet_file"
  echo ""
  cat <<EOF
${C_BOLD}下一步（納入 /etc/nixos/configuration.nix 聲明式管理）：${C_RESET}
  1. 在 /etc/nixos/configuration.nix 的 imports 列表加入：
     ${C_CYAN}${snippet_file}${C_RESET}

  2. 套用系統配置：
     ${C_CYAN}sudo nixos-rebuild switch${C_RESET}
EOF
}

deploy_local_cargo() {
  info "準備透過 Cargo 編譯並安裝至 ${LOCAL_BIN_DIR}/a ..."

  if [[ "$HAS_CARGO" -eq 1 ]] && check_rust_edition_2024; then
    info "使用本機 Rust Toolchain 編譯 release 版本..."
    cargo build --release
  elif [[ "$HAS_NIX_SHELL" -eq 1 ]]; then
    info "本機 Rust 不存在或低於 1.85，改用 nix-shell 編譯..."
    nix-shell "$SCRIPT_DIR/shell.nix" --run "cargo build --release"
  else
    err "需要 Rust >= 1.85（支援 Edition 2024）或可用的 nix-shell。"
    exit 1
  fi

  mkdir -p "$LOCAL_BIN_DIR"
  install -m 0755 "$SCRIPT_DIR/target/release/a" "${LOCAL_BIN_DIR}/a"
  ln -sf "${LOCAL_BIN_DIR}/a" "${LOCAL_BIN_DIR}/cyber-note"
  INSTALLED_A_PATH="${LOCAL_BIN_DIR}/a"

  ok "已安裝至 ${LOCAL_BIN_DIR}/a 與 ${LOCAL_BIN_DIR}/cyber-note"
  check_path_hint "$LOCAL_BIN_DIR"
  post_install_verify
}

uninstall_all() {
  local removed=0

  if is_nix_profile_manifest && command -v nix >/dev/null 2>&1; then
    if nix --extra-experimental-features nix-command profile list 2>/dev/null | grep -q 'cyber-note'; then
      info "正在從 nix profile 移除 cyber-note..."
      remove_cyber_note_from_nix_profile
      removed=1
    fi
  elif [[ "$HAS_NIX_ENV" -eq 1 ]]; then
    if nix-env -q 2>/dev/null | grep -q '^cyber-note'; then
      info "正在從 nix-env 移除 cyber-note..."
      nix-env -e cyber-note
      removed=1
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
# 參數解析
# ──────────────────────────────────────────
while [[ $# -gt 0 ]]; do
  case "$1" in
    --nix-env|--install) MODE="nix-env" ;;
    --nixos)             MODE="nixos" ;;
    --build)             MODE="build" ;;
    --local)             MODE="local" ;;
    --lock)              MODE="lock" ;;
    --check)             MODE="check" ;;
    --uninstall)         MODE="uninstall" ;;
    --pull|--update)     ;;
    --no-pull|--skip-pull) SKIP_PULL=1 ;;
    --repo)
      if [[ $# -lt 2 ]]; then
        err "--repo 需要提供 Git URL 參數。"
        exit 1
      fi
      REPO_URL="$2"
      shift
      ;;
    --repo=*)            REPO_URL="${1#--repo=}" ;;
    --branch)
      if [[ $# -lt 2 ]]; then
        err "--branch 需要提供分支名稱。"
        exit 1
      fi
      REPO_BRANCH="$2"
      shift
      ;;
    --branch=*)          REPO_BRANCH="${1#--branch=}" ;;
    --dir)
      if [[ $# -lt 2 ]]; then
        err "--dir 需要提供目錄路徑。"
        exit 1
      fi
      SRC_CLONE_DIR="$2"
      shift
      ;;
    --dir=*)             SRC_CLONE_DIR="${1#--dir=}" ;;
    -y|--yes)            AUTO_YES=1 ;;
    --no-init)           SKIP_INIT=1 ;;
    -h|--help)           usage; exit 0 ;;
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

# 未指定模式時：直接執行固定非 Flake / 非 Home Manager 模式（無任何互動確認）
if [[ -z "$MODE" ]]; then
  if [[ "$HAS_NIX_ENV" -eq 1 ]]; then
    MODE="nix-env"
  else
    MODE="local"
  fi
fi

echo ""
case "$MODE" in
  nix-env)
    sync_github_repo
    deploy_nix_env
    ;;
  nixos)
    sync_github_repo
    deploy_nixos_module
    ;;
  build)
    sync_github_repo
    deploy_nix_build
    ;;
  local)
    sync_github_repo
    deploy_local_cargo
    ;;
  lock)
    ensure_cargo_lock
    ;;
  check)
    if [[ "$HAS_CARGO" -eq 1 ]]; then
      if check_rust_edition_2024; then
        ok "Rust Edition 2024 支援確認通過。"
      else
        warn "本機 Rust 版本低於 1.85，建議透過 nix-env / nix-shell 建置。"
      fi
    fi
    ok "環境檢查完成。"
    ;;
  uninstall)
    uninstall_all
    ;;
esac

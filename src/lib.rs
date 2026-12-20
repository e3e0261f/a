// src/lib.rs
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

pub mod color;
pub mod encrypt;
pub mod gist;
pub mod ledger;
pub mod storage;

pub const CONFIG_SCHEMA_VERSION: u32 = 2;

/// 使用者操作習慣與持久化偏好設定（跨版本升級保留，未知欄位由 `extra` 保留不遺失）
#[derive(Serialize, Deserialize, Default, Clone, Debug)]
#[serde(default)]
pub struct UserPreferences {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_web_port: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_web_host: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_auto_open_browser: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_sync_verbose: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_raw_upload: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color_enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub key_icons: BTreeMap<String, String>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

/// 統一設定檔結構（遵循 XDG 規範，保留舊欄位與未知欄位確保更新絕不清空使用者習慣）
#[derive(Serialize, Deserialize, Default, Clone, Debug)]
#[serde(default)]
pub struct AppUnifiedConfig {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub schema_version: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note_dir: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gist_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub token_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub web_port: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub web_state: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_updated: Option<String>,
    #[serde(default)]
    pub preferences: UserPreferences,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

pub struct GameConfig;

impl GameConfig {
    pub const GIST_BASE_API: &'static str = "https://api.github.com/gists";

    fn home_dir() -> PathBuf {
        PathBuf::from(env::var("HOME").unwrap_or_else(|_| ".".to_string()))
    }

    fn xdg_dir(env_name: &str, default_subpath: &str) -> PathBuf {
        let base = env::var(env_name)
            .ok()
            .filter(|v| !v.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| Self::home_dir().join(default_subpath));
        let dir = base.join("cyber-note");
        if !dir.exists() {
            let _ = fs::create_dir_all(&dir);
        }
        dir
    }

    /// XDG 設定目錄: $XDG_CONFIG_HOME/cyber-note (預設 ~/.config/cyber-note)
    pub fn get_config_dir() -> PathBuf {
        Self::xdg_dir("XDG_CONFIG_HOME", ".config")
    }

    /// XDG 資料目錄: $XDG_DATA_HOME/cyber-note (預設 ~/.local/share/cyber-note)
    pub fn get_app_config_dir() -> PathBuf {
        Self::xdg_dir("XDG_DATA_HOME", ".local/share")
    }

    /// XDG 狀態目錄: $XDG_STATE_HOME/cyber-note (預設 ~/.local/state/cyber-note)
    pub fn get_state_dir() -> PathBuf {
        Self::xdg_dir("XDG_STATE_HOME", ".local/state")
    }

    /// XDG 執行期目錄: $XDG_RUNTIME_DIR/cyber-note (無則回退至 state 目錄)
    pub fn get_runtime_dir() -> PathBuf {
        if let Ok(rt) = env::var("XDG_RUNTIME_DIR") {
            let trimmed = rt.trim();
            if !trimmed.is_empty() {
                let dir = PathBuf::from(trimmed).join("cyber-note");
                if !dir.exists() {
                    let _ = fs::create_dir_all(&dir);
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(0o700));
                    }
                }
                if dir.exists() {
                    return dir;
                }
            }
        }
        Self::get_state_dir()
    }

    /// 統一設定檔路徑（支援 A_CONFIG 覆蓋以適配 NixOS /nix/store 唯讀聲明式配置）
    pub fn get_unified_config_path() -> PathBuf {
        if let Ok(custom) = env::var("A_CONFIG") {
            let trimmed = custom.trim();
            if !trimmed.is_empty() {
                return Self::expand_tilde(trimmed);
            }
        }
        Self::get_config_dir().join("config.json")
    }

    /// 判斷設定檔是否位於唯讀的 /nix/store（避免寫入報錯）
    pub fn is_readonly_config(path: &Path) -> bool {
        path.starts_with("/nix/store")
    }

    fn read_json_config(path: &Path) -> Option<AppUnifiedConfig> {
        let content = fs::read_to_string(path).ok()?;
        serde_json::from_str::<AppUnifiedConfig>(&content).ok()
    }

    fn fill_from_legacy_files(cfg: &mut AppUnifiedConfig, dir: &Path) {
        if cfg.note_dir.is_none() {
            if let Ok(d) = fs::read_to_string(dir.join("dir")) {
                let trimmed = d.trim();
                if !trimmed.is_empty() {
                    cfg.note_dir = Some(trimmed.to_string());
                }
            }
        }
        if cfg.key_id.is_none() {
            if let Ok(k) = fs::read_to_string(dir.join("key_id")) {
                let clean = crate::encrypt::normalize_gpg_key_id(&k);
                if !clean.is_empty() {
                    cfg.key_id = Some(clean);
                }
            }
        }
        if cfg.gist_id.is_none() {
            if let Ok(g) = fs::read_to_string(dir.join("gist_id")) {
                let trimmed = g.trim();
                if !trimmed.is_empty() {
                    cfg.gist_id = Some(Self::extract_clean_id(trimmed));
                }
            }
        }
    }

    /// 讀取統一設定檔（自動從舊路徑非破壞性遷移，保留使用者既有操作習慣）
    pub fn read_unified_config() -> AppUnifiedConfig {
        let primary_path = Self::get_unified_config_path();
        if primary_path.exists() {
            if let Some(mut cfg) = Self::read_json_config(&primary_path) {
                if let Some(ref k) = cfg.key_id {
                    let clean = crate::encrypt::normalize_gpg_key_id(k);
                    if !clean.is_empty() {
                        cfg.key_id = Some(clean);
                    }
                }
                if cfg.preferences.default_web_port.is_none() && cfg.web_port.is_some() {
                    cfg.preferences.default_web_port = cfg.web_port;
                }
                return cfg;
            }
        }

        // 若使用自訂唯讀 A_CONFIG 且不存在，回傳預設值
        if env::var("A_CONFIG").map(|v| !v.trim().is_empty()).unwrap_or(false) {
            return AppUnifiedConfig::default();
        }

        // 自動非破壞性遷移舊設定（絕不刪除舊檔，確保可回滾）
        let home = Self::home_dir();
        let old_data_dir = Self::get_app_config_dir();
        let legacy_config = home.join(".config").join("cyber-note");
        let legacy_a = home.join(".config").join("a");

        let mut cfg = Self::read_json_config(&old_data_dir.join("config.json")).unwrap_or_default();
        Self::fill_from_legacy_files(&mut cfg, &old_data_dir);
        Self::fill_from_legacy_files(&mut cfg, &legacy_config);
        Self::fill_from_legacy_files(&mut cfg, &legacy_a);

        // 也嘗試從既有 note_dir 讀取舊設定檔作為遷移來源（只讀不寫）
        if let Some(ref nd) = cfg.note_dir.clone() {
            let note_path = Self::expand_tilde(nd);
            Self::fill_from_legacy_files(&mut cfg, &note_path);
        }

        // 遷移既有 web_port 至持久化偏好
        if cfg.preferences.default_web_port.is_none() && cfg.web_port.is_some() {
            cfg.preferences.default_web_port = cfg.web_port;
        }

        let has_any = cfg.note_dir.is_some()
            || cfg.key_id.is_some()
            || cfg.gist_id.is_some()
            || cfg.token_path.is_some()
            || cfg.web_port.is_some();

        if has_any && !Self::is_readonly_config(&primary_path) {
            cfg.schema_version = Some(CONFIG_SCHEMA_VERSION);
            let _ = Self::write_unified_config(&cfg);
        }

        cfg
    }

    /// 原子寫入統一設定檔（先寫暫存檔再 rename，升級 schema 前保留 .bak 備份，不再鏡像散落檔）
    pub fn write_unified_config(cfg: &AppUnifiedConfig) -> std::io::Result<()> {
        let path = Self::get_unified_config_path();
        if Self::is_readonly_config(&path) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                format!("設定檔位於唯讀路徑 {}，請在 NixOS 配置中修改", path.display()),
            ));
        }

        if let Some(parent) = path.parent() {
            if !parent.exists() {
                fs::create_dir_all(parent)?;
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let _ = fs::set_permissions(parent, fs::Permissions::from_mode(0o700));
                }
            }
        }

        let mut merged = cfg.clone();
        // 若既有設定檔存在且 schema 版本較舊，先保留一次 .bak 備份
        if path.exists() {
            if let Some(existing) = Self::read_json_config(&path) {
                if existing.schema_version.unwrap_or(1) < CONFIG_SCHEMA_VERSION {
                    let bak_path = path.with_extension("json.bak");
                    if !bak_path.exists() {
                        let _ = fs::copy(&path, &bak_path);
                    }
                }
                // 保留任何既有未知欄位避免更新覆寫遺失
                for (k, v) in existing.extra {
                    merged.extra.entry(k).or_insert(v);
                }
                for (k, v) in existing.preferences.extra {
                    merged.preferences.extra.entry(k).or_insert(v);
                }
            }
        }

        merged.schema_version = Some(CONFIG_SCHEMA_VERSION);
        let content = serde_json::to_string_pretty(&merged)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;

        let tmp_path = path.with_extension("json.tmp");
        fs::write(&tmp_path, content.as_bytes())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&tmp_path, fs::Permissions::from_mode(0o600));
        }
        fs::rename(&tmp_path, &path)?;
        Ok(())
    }

    /// 隱私憑證隔離目錄 ($XDG_DATA_HOME/cyber-note/secrets，權限 0700)
    pub fn get_secrets_dir() -> PathBuf {
        let secrets_dir = Self::get_app_config_dir().join("secrets");
        if !secrets_dir.exists() {
            let _ = fs::create_dir_all(&secrets_dir);
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = fs::set_permissions(&secrets_dir, fs::Permissions::from_mode(0o700));
            }
        }

        // 若舊位置存在 token.gpg，非破壞性遷移至新目錄
        let home = Self::home_dir();
        let legacy_candidates = [
            home.join(".config").join("cyber-note").join("secrets").join("token.gpg"),
            home.join(".config").join("a").join("secrets").join("token.gpg"),
        ];
        let new_token = secrets_dir.join("token.gpg");
        if !new_token.exists() {
            for legacy in &legacy_candidates {
                if legacy.exists() {
                    let _ = fs::copy(legacy, &new_token);
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        let _ = fs::set_permissions(&new_token, fs::Permissions::from_mode(0o600));
                    }
                    break;
                }
            }
        }

        secrets_dir
    }

    /// 動態獲取筆記目錄 (A_NOTE_DIR > config.json > 舊設定 > $XDG_DATA_HOME/cyber-note/notes)
    pub fn get_note_dir() -> PathBuf {
        if let Ok(custom) = env::var("A_NOTE_DIR") {
            let trimmed = custom.trim();
            if !trimmed.is_empty() {
                let p = Self::expand_tilde(trimmed);
                if !p.exists() {
                    let _ = fs::create_dir_all(&p);
                }
                return p;
            }
        }

        let unified = Self::read_unified_config();
        if let Some(ref d) = unified.note_dir {
            let trimmed = d.trim();
            if !trimmed.is_empty() {
                let p = Self::expand_tilde(trimmed);
                if !p.exists() {
                    let _ = fs::create_dir_all(&p);
                }
                return p;
            }
        }

        let dir = Self::get_app_config_dir().join("notes");
        if !dir.exists() {
            let _ = fs::create_dir_all(&dir);
        }
        dir
    }

    /// 持久化寫入新筆記目錄（僅寫入統一 config.json）
    pub fn set_persistent_dir(new_path: &str) -> std::io::Result<PathBuf> {
        let clean_path = Self::expand_tilde(new_path);
        if !clean_path.exists() {
            fs::create_dir_all(&clean_path)?;
        }
        let mut unified = Self::read_unified_config();
        let path_str = clean_path.to_str().unwrap_or(new_path).to_string();
        unified.note_dir = Some(path_str);
        Self::write_unified_config(&unified)?;
        Ok(clean_path)
    }

    /// 展開路徑波浪號 (~)
    pub fn expand_tilde(path_str: &str) -> PathBuf {
        if path_str.starts_with("~/") || path_str == "~" {
            let home = Self::home_dir();
            if path_str == "~" {
                home
            } else {
                home.join(&path_str[2..])
            }
        } else {
            PathBuf::from(path_str)
        }
    }

    /// 動態提領並驗證 GPG 金鑰指紋（嚴格禁止 SSH 金鑰，自動剝離 rsa3072/ 等前綴）
    pub fn get_gpg_user_id() -> Result<String, String> {
        if let Ok(val) = env::var("A_GPG_KEY") {
            let clean = crate::encrypt::normalize_gpg_key_id(&val);
            if !clean.is_empty() {
                crate::encrypt::validate_gpg_key_not_ssh(&clean)?;
                return Ok(clean);
            }
        }

        let unified = Self::read_unified_config();
        if let Some(ref k) = unified.key_id {
            let clean = crate::encrypt::normalize_gpg_key_id(k);
            if !clean.is_empty() {
                crate::encrypt::validate_gpg_key_not_ssh(&clean)?;
                return Ok(clean);
            }
        }

        // 只讀相容舊位置
        let legacy_paths = [
            Self::get_app_config_dir().join("key_id"),
            Self::get_note_dir().join("key_id"),
            Self::home_dir().join(".config").join("cyber-note").join("key_id"),
        ];
        for path in &legacy_paths {
            if let Ok(content) = fs::read_to_string(path) {
                let clean = crate::encrypt::normalize_gpg_key_id(&content);
                if !clean.is_empty() {
                    crate::encrypt::validate_gpg_key_not_ssh(&clean)?;
                    return Ok(clean);
                }
            }
        }

        Err("未配置 GPG 金鑰，請執行 'a --init' 進行配置。".to_string())
    }

    /// 動態提領 Gist ID 並組裝標準 API 網址
    pub fn get_gist_url() -> Result<String, String> {
        let gist_id = Self::get_gist_id()?;
        Ok(format!("{}/{}", Self::GIST_BASE_API, gist_id))
    }

    /// 智慧提領 Gist ID
    pub fn get_gist_id() -> Result<String, String> {
        if let Ok(val) = env::var("A_GIST_ID") {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                return Ok(Self::extract_clean_id(trimmed));
            }
        }

        let unified = Self::read_unified_config();
        if let Some(ref g) = unified.gist_id {
            let trimmed = g.trim();
            if !trimmed.is_empty() {
                return Ok(Self::extract_clean_id(trimmed));
            }
        }

        // 只讀相容舊位置
        let note_dir = Self::get_note_dir();
        let legacy_paths = [
            Self::get_app_config_dir().join("gist_id"),
            note_dir.join("gist_id"),
            note_dir.join("gist_url"),
            Self::home_dir().join(".config").join("cyber-note").join("gist_id"),
        ];
        for path in &legacy_paths {
            if let Ok(content) = fs::read_to_string(path) {
                let trimmed = content.trim();
                if !trimmed.is_empty() {
                    return Ok(Self::extract_clean_id(trimmed));
                }
            }
        }

        Err("未配置雲端 Gist ID，請執行 'a --init' 進行配置。".to_string())
    }

    /// 萃取乾淨 ID
    pub fn extract_clean_id(raw_input: &str) -> String {
        raw_input
            .trim()
            .trim_end_matches('/')
            .rsplit('/')
            .next()
            .unwrap_or(raw_input)
            .trim()
            .to_string()
    }

    /// 檢查是否已完成基礎配置（支援 A_TOKEN_FILE / sops-nix / agenix）
    pub fn is_configured() -> bool {
        let has_key = Self::get_gpg_user_id().is_ok();
        let has_gist = Self::get_gist_id().is_ok();
        let has_token_env = env::var("A_TOKEN_FILE")
            .ok()
            .map(|p| PathBuf::from(p.trim()).exists())
            .unwrap_or(false);
        let has_token = has_token_env
            || Self::get_secrets_dir().join("token.gpg").exists()
            || Self::get_note_dir().join("token.gpg").exists();
        has_key && has_gist && has_token
    }
}

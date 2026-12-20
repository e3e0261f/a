// src/gist.rs
use std::time::Duration;
use reqwest::blocking::Client;
use serde_json::{json, Value};
use crate::GameConfig;

fn build_client() -> Client {
    Client::builder()
        .user_agent("Cyber-Forge-Client")
        .connect_timeout(Duration::from_secs(10)) // 10秒連線超時保護
        .timeout(Duration::from_secs(30))         // 30秒全域傳輸超時保護
        .build()
        .unwrap_or_else(|_| Client::new())
}

pub fn sync_to_gist(content: &str, file_name: &str, token: &str, verbose: bool) -> Result<(), String> {
    let client = build_client();
    let url = GameConfig::get_gist_url()?; 

    if verbose {
        println!("  📡 [網路] 正在向 {} 發送 PATCH 請求 (資料量: {} Bytes)...", url, content.len());
    }

    let body = json!({
        "description": "Cyber-Forge 赛博灵感管家 自动云端加密备份法典",
        "files": {
            file_name: {
                "content": content
            }
        }
    });

    let response = client.patch(&url)
        .header("Authorization", format!("Bearer {}", token))
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .json(&body)
        .send();

    match response {
        Ok(res) => {
            let status = res.status();
            if verbose {
                println!("  📥 [網路] 伺服器響應狀態碼: {}", status);
            }

            let response_text = res.text().unwrap_or_else(|_| "無法讀取雲端回傳文本".to_string());

            if status.is_success() {
                Ok(())
            } else {
                println!("🚨 [調試雷達] 雲端無情砸回錯誤！狀態碼: {}", status);
                println!("💬 [內部解密官方原文]：\n{}", response_text);
                Err(format!("❌ 雲端拒絕了貨物，狀態碼: {}", status))
            }
        },
        Err(e) => {
            if e.is_timeout() {
                Err("❌ 跨海連線超時：GitHub 連線緩慢或代理未通".to_string())
            } else {
                Err(format!("❌ 跨海管道斷裂: {}", e))
            }
        },
    }
}

pub fn fetch_from_gist(file_name: &str, token: &str, verbose: bool) -> Result<String, String> {
    let client = build_client();
    let url = GameConfig::get_gist_url()?;

    if verbose {
        println!("  📡 [網路] 正在向 {} 請求物資檔案【{}】...", url, file_name);
    }

    let response = client.get(&url)
        .header("Authorization", format!("Bearer {}", token))
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .send();

    match response {
        Ok(res) => {
            let status = res.status();
            if verbose {
                println!("  📥 [網路] 伺服器響應狀態碼: {}", status);
            }

            if !status.is_success() {
                return Err(format!("❌ 無法取得 Gist 內容，狀態碼: {}", status));
            }

            let text = res.text().map_err(|e| e.to_string())?;
            let json_val: Value = serde_json::from_str(&text).map_err(|e| format!("解析 JSON 失敗: {}", e))?;

            if let Some(content) = json_val["files"][file_name]["content"].as_str() {
                Ok(content.to_string())
            } else {
                Err(format!("❌ 在雲端 Gist 中找不到檔案: {}", file_name))
            }
        },
        Err(e) => {
            if e.is_timeout() {
                Err("❌ 下載請求超時：請檢查網路狀況".to_string())
            } else {
                Err(format!("❌ 聯絡雲端失敗: {}", e))
            }
        },
    }
}

pub fn list_gist_files(token: &str, verbose: bool) -> Result<Vec<String>, String> {
    let client = build_client();
    let url = GameConfig::get_gist_url()?;

    if verbose {
        println!("  📡 [網路] 正在向 {} 掃描倉庫清單...", url);
    }

    let response = client.get(&url)
        .header("Authorization", format!("Bearer {}", token))
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .send();

    match response {
        Ok(res) => {
            let status = res.status();
            if verbose {
                println!("  📥 [網路] 伺服器響應狀態碼: {}", status);
            }

            if !status.is_success() {
                return Err(format!("❌ 無法獲取雲端清單，狀態碼: {}", status));
            }

            let text = res.text().map_err(|e| e.to_string())?;
            let json_val: Value = serde_json::from_str(&text).map_err(|e| format!("解析 JSON 失敗: {}", e))?;

            if let Some(files_obj) = json_val["files"].as_object() {
                let file_list: Vec<String> = files_obj.keys().cloned().collect();
                Ok(file_list)
            } else {
                Err("❌ 解析 Gist 檔案架構失敗".to_string())
            }
        },
        Err(e) => {
            if e.is_timeout() {
                Err("❌ 掃描請求超時：請檢查網路連線".to_string())
            } else {
                Err(format!("❌ 聯絡雲端失敗: {}", e))
            }
        },
    }
}

#[derive(Clone, Debug)]
pub struct GistFileEntry {
    pub name: String,
    pub content: Option<String>,
    pub modified_at: String,
}

#[derive(serde::Serialize, serde::Deserialize, Default)]
struct GistMtimeCache {
    gist_id: String,
    head_version: String,
    mtimes: std::collections::BTreeMap<String, String>,
}

fn gist_mtime_cache_path() -> std::path::PathBuf {
    GameConfig::get_state_dir().join("gist_mtimes.json")
}

fn load_gist_mtime_cache(gist_id: &str) -> Option<GistMtimeCache> {
    let text = std::fs::read_to_string(gist_mtime_cache_path()).ok()?;
    let cache: GistMtimeCache = serde_json::from_str(&text).ok()?;
    if cache.gist_id == gist_id {
        Some(cache)
    } else {
        None
    }
}

fn save_gist_mtime_cache(cache: &GistMtimeCache) {
    let path = gist_mtime_cache_path();
    if let Ok(json) = serde_json::to_string_pretty(cache) {
        let tmp = path.with_extension("json.tmp");
        if std::fs::write(&tmp, json.as_bytes()).is_ok() {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
            }
            let _ = std::fs::rename(&tmp, &path);
        }
    }
}

fn file_state_signature(meta: &Value) -> (u64, String) {
    let size = meta["size"].as_u64().unwrap_or(0);
    let truncated = meta["truncated"].as_bool().unwrap_or(false);
    if !truncated {
        if let Some(c) = meta["content"].as_str() {
            return (size, crate::ledger::compute_sha256(c.as_bytes()));
        }
    }
    (size, "truncated".to_string())
}

fn fetch_gist_revision_state(
    client: &Client,
    gist_url: &str,
    version: &str,
    token: &str,
) -> Option<std::collections::HashMap<String, (u64, String)>> {
    let rev_url = format!("{}/{}", gist_url, version);
    let res = client
        .get(&rev_url)
        .header("Authorization", format!("Bearer {}", token))
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .send()
        .ok()?;
    if !res.status().is_success() {
        return None;
    }
    let text = res.text().ok()?;
    let val: Value = serde_json::from_str(&text).ok()?;
    let files_obj = val["files"].as_object()?;
    let mut map = std::collections::HashMap::with_capacity(files_obj.len());
    for (name, meta) in files_obj {
        map.insert(name.clone(), file_state_signature(meta));
    }
    Some(map)
}

/// 獲取 Gist 檔案名稱、內容標頭與每個檔案的最後修改時間（新到舊排序；搭配狀態快取加速）
pub fn list_gist_files_with_content(
    token: &str,
    verbose: bool,
) -> Result<Vec<GistFileEntry>, String> {
    const MAX_HISTORY_SCAN: usize = 20;

    let client = build_client();
    let gist_id = GameConfig::get_gist_id()?;
    let url = format!("{}/{}", GameConfig::GIST_BASE_API, gist_id);

    if verbose {
        println!("  📡 [網路] 正在向 {} 掃描倉庫清單與密文標頭...", url);
    }

    let response = client
        .get(&url)
        .header("Authorization", format!("Bearer {}", token))
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .send();

    let res = match response {
        Ok(r) => r,
        Err(e) => {
            return if e.is_timeout() {
                Err("❌ 掃描請求超時：請檢查網路連線".to_string())
            } else {
                Err(format!("❌ 聯絡雲端失敗: {}", e))
            };
        }
    };

    if !res.status().is_success() {
        return Err(format!("❌ 無法獲取雲端清單，狀態碼: {}", res.status()));
    }

    let text = res.text().map_err(|e| e.to_string())?;
    let json_val: Value =
        serde_json::from_str(&text).map_err(|e| format!("解析 JSON 失敗: {}", e))?;

    let files_obj = json_val["files"]
        .as_object()
        .ok_or_else(|| "❌ 解析 Gist 檔案架構失敗".to_string())?;

    let fallback_time = json_val["updated_at"]
        .as_str()
        .unwrap_or("")
        .to_string();

    // 建立當前各檔案狀態簽章
    let mut current_sigs: std::collections::HashMap<String, (u64, String)> =
        std::collections::HashMap::with_capacity(files_obj.len());
    for (name, meta) in files_obj {
        current_sigs.insert(name.clone(), file_state_signature(meta));
    }

    // 從 history 計算每個檔案最後一次變動時間（配合本地快取避免重複請求）
    let history: Vec<(String, String)> = json_val["history"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|item| {
                    let v = item["version"].as_str()?;
                    let t = item["committed_at"].as_str()?;
                    Some((v.to_string(), t.to_string()))
                })
                .collect()
        })
        .unwrap_or_default();

    let mut mtimes: std::collections::BTreeMap<String, String> =
        std::collections::BTreeMap::new();

    if let Some((head_ver, head_time)) = history.first() {
        let cache = load_gist_mtime_cache(&gist_id);
        let cache_exact_hit = cache
            .as_ref()
            .map(|c| {
                c.head_version == *head_ver
                    && files_obj.keys().all(|k| c.mtimes.contains_key(k))
            })
            .unwrap_or(false);

        if cache_exact_hit {
            if verbose {
                println!("  ⚡ [快取] 命中檔案修改時間快取 (version {})", &head_ver[..head_ver.len().min(7)]);
            }
            mtimes = cache.unwrap().mtimes;
        } else {
            let mut resolved: std::collections::HashSet<String> = std::collections::HashSet::new();
            let mut prev_state = current_sigs;
            let mut prev_time = head_time.clone();
            let cached_ver = cache.as_ref().map(|c| c.head_version.as_str());
            let mut scanned = 0usize;

            for (ver, committed_at) in history.iter().skip(1).take(MAX_HISTORY_SCAN) {
                if resolved.len() == files_obj.len() {
                    break;
                }
                scanned += 1;
                if let Some(this_state) = fetch_gist_revision_state(&client, &url, ver, token) {
                    for name in files_obj.keys() {
                        if resolved.contains(name) {
                            continue;
                        }
                        let changed = match (prev_state.get(name), this_state.get(name)) {
                            (Some(p), Some(t)) => p != t,
                            (Some(_), None) => true,
                            _ => false,
                        };
                        if changed {
                            mtimes.insert(name.clone(), prev_time.clone());
                            resolved.insert(name.clone());
                        }
                    }
                    prev_state = this_state;
                    prev_time = committed_at.clone();

                    // 若接續到快取版本，直接繼承未變動檔案的舊修改時間
                    if cached_ver == Some(ver.as_str()) {
                        if let Some(ref c) = cache {
                            for name in files_obj.keys() {
                                if !resolved.contains(name) {
                                    if let Some(old_t) = c.mtimes.get(name) {
                                        mtimes.insert(name.clone(), old_t.clone());
                                        resolved.insert(name.clone());
                                    }
                                }
                            }
                        }
                        break;
                    }
                } else {
                    break;
                }
            }

            if verbose && scanned > 0 {
                println!("  🕒 [歷史] 已回溯 {} 個修訂版本以計算檔案修改時間", scanned);
            }

            for name in files_obj.keys() {
                if !mtimes.contains_key(name) {
                    mtimes.insert(name.clone(), prev_time.clone());
                }
            }

            save_gist_mtime_cache(&GistMtimeCache {
                gist_id: gist_id.clone(),
                head_version: head_ver.clone(),
                mtimes: mtimes.clone(),
            });
        }
    }

    let mut result = Vec::with_capacity(files_obj.len());
    for (name, meta) in files_obj {
        let truncated = meta["truncated"].as_bool().unwrap_or(false);
        let content_opt = if !truncated {
            meta["content"].as_str().map(|s| s.to_string())
        } else if let Some(raw_url) = meta["raw_url"].as_str() {
            client
                .get(raw_url)
                .header("Authorization", format!("Bearer {}", token))
                .header("Range", "bytes=0-4095")
                .send()
                .ok()
                .filter(|r| r.status().is_success() || r.status().as_u16() == 206)
                .and_then(|r| r.text().ok())
        } else {
            meta["content"].as_str().map(|s| s.to_string())
        };
        let modified_at = mtimes
            .get(name)
            .cloned()
            .unwrap_or_else(|| fallback_time.clone());
        result.push(GistFileEntry {
            name: name.clone(),
            content: content_opt,
            modified_at,
        });
    }

    // 依檔案修改時間由新到舊排序（時間相同時依檔名字母排序）
    result.sort_by(|a, b| b.modified_at.cmp(&a.modified_at).then_with(|| a.name.cmp(&b.name)));
    Ok(result)
}

// 🚀 創建全新 Gist 倉庫以完全銷毀、抹除既有修改歷史記錄 (Clean Slate History Purge)
pub fn create_clean_slate_gist(
    files: &std::collections::HashMap<String, String>,
    description: &str,
    token: &str,
    is_public: bool,
    verbose: bool,
) -> Result<String, String> {
    let client = build_client();
    let url = GameConfig::GIST_BASE_API;

    if verbose {
        println!("  📡 [網路] 正在向 {} 發起 POST 請求建立全新乾淨倉庫 (抹除歷史記錄)...", url);
    }

    let mut files_map = serde_json::Map::new();
    for (name, content) in files {
        files_map.insert(name.clone(), json!({ "content": content }));
    }

    // 若為空，放置一個合規的占位索引檔案
    if files_map.is_empty() {
        files_map.insert(
            "cyber_note_vault.manifest".to_string(),
            json!({ "content": "Cyber-NOte 乾淨無痕加密保險庫已初始化 (修訂歷史已抹除)" }),
        );
    }

    let body = json!({
        "description": description,
        "public": is_public,
        "files": files_map
    });

    let response = client.post(url)
        .header("Authorization", format!("Bearer {}", token))
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .json(&body)
        .send();

    match response {
        Ok(res) => {
            let status = res.status();
            if !status.is_success() {
                let text = res.text().unwrap_or_default();
                return Err(format!("❌ 建立新 Gist 倉庫失敗，狀態碼: {} (詳情: {})", status, text));
            }

            let text = res.text().map_err(|e| e.to_string())?;
            let json_val: Value = serde_json::from_str(&text).map_err(|e| format!("解析 JSON 失敗: {}", e))?;
            if let Some(new_id) = json_val["id"].as_str() {
                Ok(new_id.to_string())
            } else {
                Err("❌ 雲端未回傳有效的 Gist ID".to_string())
            }
        }
        Err(e) => Err(format!("❌ 連線 GitHub API 失敗: {}", e)),
    }
}

// 🗑️ 完全銷毀舊版 Gist 倉庫
pub fn delete_gist(gist_id: &str, token: &str, verbose: bool) -> Result<(), String> {
    let client = build_client();
    let url = format!("{}/{}", GameConfig::GIST_BASE_API, gist_id);

    if verbose {
        println!("  🗑️  [網路] 正在向 {} 發送 DELETE 請求銷毀舊倉庫...", url);
    }

    let response = client.delete(&url)
        .header("Authorization", format!("Bearer {}", token))
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .send();

    match response {
        Ok(res) => {
            let status = res.status();
            if status.is_success() || status.as_u16() == 204 {
                Ok(())
            } else {
                Err(format!("❌ 銷毀舊倉庫失敗，狀態碼: {}", status))
            }
        }
        Err(e) => Err(format!("❌ 發送刪除請求失敗: {}", e)),
    }
}

// 🔄 遠端 Gist 檔案原子套殼替換（發佈 new_file，並於遠端刪除 old_file）
pub fn atomic_replace_gist_file(
    old_file: Option<&str>,
    new_file: &str,
    new_content: &str,
    token: &str,
    verbose: bool,
) -> Result<(), String> {
    let client = build_client();
    let url = GameConfig::get_gist_url()?;

    if verbose {
        println!("  📡 [網路] 正在向 {} 發起原子套殼替換請求...", url);
        if let Some(old) = old_file {
            println!("  🗑️  將自遠端刪除原始檔案: {}，並發佈新密文檔案: {}", old, new_file);
        } else {
            println!("  📤 發佈新檔案: {}", new_file);
        }
    }

    let mut files_map = serde_json::Map::new();
    files_map.insert(new_file.to_string(), json!({ "content": new_content }));
    if let Some(old) = old_file {
        if old != new_file {
            files_map.insert(old.to_string(), Value::Null);
        }
    }

    let body = json!({
        "files": files_map
    });

    let response = client.patch(&url)
        .header("Authorization", format!("Bearer {}", token))
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .json(&body)
        .send();

    match response {
        Ok(res) => {
            let status = res.status();
            if status.is_success() {
                Ok(())
            } else {
                let text = res.text().unwrap_or_default();
                Err(format!("❌ 遠端檔案替換失敗，狀態碼: {} (詳情: {})", status, text))
            }
        }
        Err(e) => Err(format!("❌ 連線 GitHub API 失敗: {}", e)),
    }
}

// 🗑️ 刪除 Gist 中的指定檔案
pub fn delete_gist_file(file_name: &str, token: &str, verbose: bool) -> Result<(), String> {
    let client = build_client();
    let url = GameConfig::get_gist_url()?;

    if verbose {
        println!("  🗑️  [網路] 正在向 {} 請求刪除檔案 {}...", url, file_name);
    }

    let body = json!({
        "files": {
            file_name: Value::Null
        }
    });

    let response = client.patch(&url)
        .header("Authorization", format!("Bearer {}", token))
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .json(&body)
        .send();

    match response {
        Ok(res) => {
            let status = res.status();
            if status.is_success() {
                Ok(())
            } else {
                let text = res.text().unwrap_or_default();
                Err(format!("❌ 刪除雲端檔案失敗，狀態碼: {} (詳情: {})", status, text))
            }
        }
        Err(e) => Err(format!("❌ 發送刪除請求失敗: {}", e)),
    }
}

// src/main.rs
// Cyber-NOte 機密記事與金鑰加密系統 (Project a)
// 核心架構：嚴格鎖定 GPG 金鑰隔離體系（嚴禁 SSH 金鑰混用）、多層巢狀加密封裝、高迭代 S2K 防窮舉加固與金鑰歸檔簿審計。

use chrono::Local;
use std::env;
use std::fs;
use std::io::{self, BufRead, BufReader, IsTerminal, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};

use a::encrypt::{
    calculate_gpg_layer, decrypt_bytes_with_gpg, decrypt_with_gpg, detect_content_encryption,
    encrypt_symmetric_s2k, encrypt_with_gpg, load_local_key_map, normalize_gpg_key_id,
    validate_gpg_key_not_ssh, verify_gpg_public_key, DetectedEncryption, DEFAULT_S2K_COUNT,
};
use a::gist::{
    atomic_replace_gist_file, create_clean_slate_gist, delete_gist, delete_gist_file,
    fetch_from_gist, list_gist_files, list_gist_files_with_content, sync_to_gist,
};
use a::ledger::{compute_sha256, print_ledger_table, record_ledger_entry};
use a::{
    color::{paint_line, TerminalColor},
    storage::{read_note, write_encrypted_note},
    GameConfig,
};

fn use_quiet_ansi() -> bool {
    io::stdout().is_terminal() && env::var("NO_COLOR").is_err()
}

fn dim_text(text: &str) -> String {
    if use_quiet_ansi() {
        format!("\x1b[2m{}\x1b[0m", text)
    } else {
        text.to_string()
    }
}

fn ok_text(text: &str) -> String {
    if use_quiet_ansi() {
        format!("\x1b[32m{}\x1b[0m", text)
    } else {
        text.to_string()
    }
}

fn err_text(text: &str) -> String {
    if use_quiet_ansi() {
        format!("\x1b[31m{}\x1b[0m", text)
    } else {
        text.to_string()
    }
}

fn prompt_input(prompt: &str, default: Option<&str>) -> String {
    if let Some(def) = default {
        if !def.is_empty() {
            print!("{} {}: ", prompt, dim_text(&format!("[{}]", def)));
        } else {
            print!("{}: ", prompt);
        }
    } else {
        print!("{}: ", prompt);
    }
    let _ = io::stdout().flush();
    let mut buffer = String::new();
    let _ = io::stdin().read_line(&mut buffer);
    let trimmed = buffer.trim();
    if trimmed.is_empty() {
        default.unwrap_or("").to_string()
    } else {
        trimmed.to_string()
    }
}

#[cfg(unix)]
fn read_secret_line() -> String {
    use std::os::unix::io::AsRawFd;

    struct EchoGuard {
        fd: libc::c_int,
        orig: libc::termios,
    }

    impl Drop for EchoGuard {
        fn drop(&mut self) {
            unsafe {
                libc::tcsetattr(self.fd, libc::TCSANOW, &self.orig);
            }
        }
    }

    let _guard = if io::stdin().is_terminal() {
        let fd = io::stdin().as_raw_fd();
        let mut orig = std::mem::MaybeUninit::<libc::termios>::zeroed();
        let ok = unsafe { libc::tcgetattr(fd, orig.as_mut_ptr()) } == 0;
        if ok {
            let orig = unsafe { orig.assume_init() };
            let mut hidden = orig;
            hidden.c_lflag &= !libc::ECHO;
            unsafe {
                libc::tcsetattr(fd, libc::TCSANOW, &hidden);
            }
            Some(EchoGuard { fd, orig })
        } else {
            None
        }
    } else {
        None
    };

    let mut buffer = String::new();
    let _ = io::stdin().read_line(&mut buffer);
    if io::stdin().is_terminal() {
        println!();
    }
    buffer.trim().to_string()
}

#[cfg(not(unix))]
fn read_secret_line() -> String {
    let mut buffer = String::new();
    let _ = io::stdin().read_line(&mut buffer);
    buffer.trim().to_string()
}

fn prompt_secret(prompt: &str, default_label: Option<&str>) -> String {
    if let Some(label) = default_label {
        print!("{} {}: ", prompt, dim_text(&format!("[{}]", label)));
    } else {
        print!("{}: ", prompt);
    }
    let _ = io::stdout().flush();
    read_secret_line()
}

// 系統初始化配置精靈（安靜簡潔排版、自動正規化 GPG Key ID、隱藏 Token 輸入）
fn run_init_wizard() {
    println!();
    if use_quiet_ansi() {
        println!("\x1b[1mCyber-NOte\x1b[0m  {}", dim_text("基礎配置"));
    } else {
        println!("Cyber-NOte  基礎配置");
    }
    println!("{}", dim_text("直接按 Enter 保留方括號中的預設值。"));
    println!();

    let mut unified = GameConfig::read_unified_config();
    let mut has_error = false;

    // 1. 筆記目錄
    let current_dir = GameConfig::get_note_dir();
    let current_dir_str = current_dir.to_str().unwrap_or("~/.local/share/cyber-note/notes");
    let note_dir_input = prompt_input("1/4 筆記目錄", Some(current_dir_str));
    let note_dir = match GameConfig::set_persistent_dir(&note_dir_input) {
        Ok(d) => {
            println!("    {}  {}", ok_text("已保存"), d.display());
            d
        }
        Err(e) => {
            println!("    {}  寫入失敗 ({})，維持原目錄", err_text("錯誤"), e);
            has_error = true;
            current_dir
        }
    };
    unified.note_dir = Some(note_dir.to_string_lossy().into_owned());
    println!();

    // 2. GPG 金鑰（自動剝離 rsa3072/ 等演算法前綴並驗證本地公鑰存在）
    let existing_key_raw = GameConfig::get_gpg_user_id().unwrap_or_default();
    let existing_key = normalize_gpg_key_id(&existing_key_raw);
    let key_prompt_default = if existing_key.is_empty() {
        None
    } else {
        Some(existing_key.as_str())
    };

    let mut selected_key_id = String::new();
    loop {
        let raw_key = prompt_input("2/4 GPG 金鑰 ID/指紋", key_prompt_default);
        if raw_key.is_empty() {
            println!("    {}", dim_text("已略過"));
            break;
        }

        let clean_key = normalize_gpg_key_id(&raw_key);
        if let Err(err_msg) = validate_gpg_key_not_ssh(&clean_key) {
            println!("    {}  {}", err_text("無效"), err_msg);
            continue;
        }

        if clean_key != raw_key.trim() {
            println!("    {}  已自動去除前綴/空白 -> {}", dim_text("正規化"), clean_key);
        }

        if let Err(err_msg) = verify_gpg_public_key(&clean_key) {
            println!("    {}  {}", err_text("找不到"), err_msg);
            println!(
                "    {}",
                dim_text("請確認本機 keyring 存在該公鑰 (gpg --list-secret-keys --keyid-format=long)")
            );
            continue;
        }

        unified.key_id = Some(clean_key.clone());
        selected_key_id = clean_key;
        println!("    {}  {}", ok_text("已鎖定"), selected_key_id);
        break;
    }
    println!();

    // 3. Gist ID
    let existing_gist = GameConfig::get_gist_id().unwrap_or_default();
    let gist_prompt_default = if existing_gist.is_empty() {
        None
    } else {
        Some(existing_gist.as_str())
    };
    let raw_gist = prompt_input("3/4 Gist ID 或 URL", gist_prompt_default);
    let clean_gist_id = GameConfig::extract_clean_id(&raw_gist);
    if !clean_gist_id.is_empty() {
        unified.gist_id = Some(clean_gist_id.clone());
        println!("    {}  {}", ok_text("已保存"), clean_gist_id);
    } else {
        println!("    {}", dim_text("已略過"));
    }
    println!();

    // 4. GitHub Token（隱藏回顯，避免明文殘留於終端與截圖）
    let secrets_dir = GameConfig::get_secrets_dir();
    let secret_token_file = secrets_dir.join("token.gpg");
    let legacy_token_file = note_dir.join("token.gpg");
    let has_token = secret_token_file.exists() || legacy_token_file.exists();
    let token_default = if has_token { Some("保留現有") } else { None };
    let token_input = prompt_secret("4/4 GitHub Token (輸入已隱藏)", token_default);

    if !token_input.is_empty() && token_input != "保留現有" {
        if selected_key_id.is_empty() {
            println!("    {}  尚未設定有效的 GPG 金鑰，無法加密 Token", err_text("失敗"));
            has_error = true;
        } else {
            match encrypt_with_gpg(token_input.as_bytes(), &selected_key_id) {
                Ok(encrypted_token) => {
                    if let Err(e) = fs::write(&secret_token_file, encrypted_token.as_bytes()) {
                        println!("    {}  無法寫入 {}: {}", err_text("失敗"), secret_token_file.display(), e);
                        has_error = true;
                    } else {
                        #[cfg(unix)]
                        {
                            use std::os::unix::fs::PermissionsExt;
                            let _ = fs::set_permissions(
                                &secret_token_file,
                                fs::Permissions::from_mode(0o600),
                            );
                        }
                        let _ = record_ledger_entry(
                            "token.gpg",
                            secret_token_file.to_str().unwrap_or("token.gpg"),
                            &selected_key_id,
                            "GPG_PUBLIC_KEY",
                            0,
                            1,
                            encrypted_token.as_bytes(),
                            "系統存取憑證密文封裝 (權限 0600)",
                        );
                        println!(
                            "    {}  {} {}",
                            ok_text("已加密"),
                            secret_token_file.display(),
                            dim_text("(0600)")
                        );
                    }
                }
                Err(e) => {
                    let single_line = e
                        .lines()
                        .map(str::trim)
                        .filter(|l| !l.is_empty())
                        .collect::<Vec<_>>()
                        .join(" / ");
                    println!("    {}  {}", err_text("失敗"), single_line);
                    has_error = true;
                }
            }
        }
    } else if has_token {
        println!("    {}", dim_text("保留現有加密憑證"));
    } else {
        println!("    {}", dim_text("已略過"));
    }

    // 同步寫入統一設定檔
    unified.token_path = Some(secret_token_file.to_string_lossy().into_owned());
    unified.last_updated = Some(Local::now().to_rfc3339());
    let config_path = GameConfig::get_unified_config_path();
    if let Err(e) = GameConfig::write_unified_config(&unified) {
        println!();
        println!("{}  無法寫入設定檔 {}: {}", err_text("錯誤"), config_path.display(), e);
        return;
    }

    println!();
    if has_error {
        println!(
            "{}  設定檔已保存 ({})，但部分步驟未完成，請依上方提示修正後重試。",
            err_text("配置未完全完成"),
            config_path.display()
        );
    } else {
        println!("{}  {}", ok_text("配置完成"), dim_text(&config_path.display().to_string()));
    }
    println!();
}

fn get_github_token(verbose: bool) -> Result<String, String> {
    // 1. 優先支援 NixOS sops-nix / agenix / systemd LoadCredential (A_TOKEN_FILE)
    if let Ok(token_file_env) = env::var("A_TOKEN_FILE") {
        let p = GameConfig::expand_tilde(token_file_env.trim());
        if p.exists() {
            if verbose {
                println!("  [憑證] 讀取外部聲明式憑證 (A_TOKEN_FILE): {}", p.display());
            }
            let raw = fs::read_to_string(&p)
                .map_err(|e| format!("無法讀取 A_TOKEN_FILE ({}): {}", p.display(), e))?;
            let token = raw.trim().to_string();
            if token.is_empty() {
                return Err("A_TOKEN_FILE 內容為空".to_string());
            }
            return Ok(token);
        }
    }

    // 2. 讀取安全隔離目錄: $XDG_DATA_HOME/cyber-note/secrets/token.gpg
    let secrets_dir = GameConfig::get_secrets_dir();
    let secret_token = secrets_dir.join("token.gpg");
    let note_dir = GameConfig::get_note_dir();
    let note_token = note_dir.join("token.gpg");
    let home = env::var("HOME").unwrap_or_else(|_| ".".to_string());
    let legacy_config_token = PathBuf::from(&home)
        .join(".config")
        .join("a")
        .join("secrets")
        .join("token.gpg");

    let token_path = if secret_token.exists() {
        secret_token
    } else if note_token.exists() {
        note_token
    } else if legacy_config_token.exists() {
        legacy_config_token
    } else {
        secret_token
    };

    if verbose {
        println!("  [憑證] 正在讀取並解密本地隔離 Token: {}", token_path.display());
    }

    let encrypted_token = fs::read_to_string(&token_path).map_err(|e| {
        format!(
            "無法讀取加密 Token 檔 ({}): 請先執行 'a --init' 或設定 A_TOKEN_FILE (錯誤: {})",
            token_path.display(),
            e
        )
    })?;

    let decrypted_token = decrypt_with_gpg(&encrypted_token)
        .map_err(|e| format!("解密 Token 失敗（請確認已解鎖 GPG 私鑰且 GPG_TTY 正確）: {}", e))?;

    let token = decrypted_token.trim().to_string();
    if token.is_empty() {
        Err("解密後的 Token 內容為空".to_string())
    } else {
        if verbose {
            println!("  [憑證] Token 解密驗證通過 (長度: {} 字元)", token.len());
        }
        Ok(token)
    }
}

fn print_content_colored(raw_content: &str) {
    let printable_content = if raw_content.contains("-----BEGIN PGP MESSAGE-----") {
        match decrypt_with_gpg(raw_content) {
            Ok(dec) => dec,
            Err(e) => {
                println!("⚠️  [解密異常] 無法解密文檔內容: {}", e);
                return;
            }
        }
    } else {
        raw_content.to_string()
    };

    for (index, line) in printable_content.lines().enumerate() {
        if index % 2 == 0 {
            paint_line(line, TerminalColor::Green);
        } else {
            paint_line(line, TerminalColor::Cyan);
        }
    }
}

// 🚀 完全刪除/抹除倉庫修改歷史記錄：創建全新 Gist 倉庫並遷移
fn handle_migrate_repo_command(args: &[String], verbose: bool) {
    println!("\n╔══════════════════════════════════════════════════════════════╗");
    println!("║       🚀 Cyber-NOte · 無痕抹除歷史與新倉庫無縫遷移           ║");
    println!("╚══════════════════════════════════════════════════════════════╝");
    println!("⚠️  【安全審查說明】");
    println!("   GitHub Gist 會保留每一次編輯修訂的完整歷史紀錄。");
    println!("   若要徹底銷毀、抹除以往所有版本的修訂歷史，必須建立全新 Gist，");
    println!("   將本地所有機密文檔遷移後，重定向本地倉庫 ID 並銷毀舊倉庫！\n");

    let delete_old = args.iter().any(|a| a == "--delete-old" || a == "-d");

    let token = match get_github_token(verbose) {
        Ok(t) => t,
        Err(e) => {
            println!("❌ 無法取得 GitHub Token: {}", e);
            println!("💡 請先執行 'a --init' 配置並封裝 GPG 憑證。");
            return;
        }
    };

    let note_dir = GameConfig::get_note_dir();
    let old_gist_id = GameConfig::get_gist_url().ok().and_then(|url| {
        url.split('/').last().map(|s| s.to_string())
    }).unwrap_or_default();

    println!("📂 正在掃描本地加密倉庫目錄: {:?}", note_dir);
    let mut files_to_migrate = std::collections::HashMap::new();

    if let Ok(entries) = fs::read_dir(&note_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_file() {
                let fname = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
                // 排除本地設定與敏感憑證檔，只遷移加密筆記與文檔
                if fname != "gist_id" && fname != "key_id" && fname != "token.gpg" && fname != "dir" {
                    if let Ok(content) = fs::read_to_string(&path) {
                        files_to_migrate.insert(fname.to_string(), content);
                        println!(
                            "  📦 已裝箱待遷移檔案: {} ({:.2} KB)",
                            fname,
                            path.metadata().map(|m| m.len()).unwrap_or(0) as f64 / 1024.0
                        );
                    }
                }
            }
        }
    }

    if files_to_migrate.is_empty() {
        println!("ℹ️  本地倉庫暫無額外文檔，將初始化乾淨保險庫基準檔。");
    }

    println!("\n🚀 正在向 GitHub 發起乾淨新倉庫建立請求 (歷史版本計數將徹底歸零)...");
    let desc = format!("Cyber-NOte Vault [Clean Slate - Purged History @ {}]", Local::now().format("%Y-%m-%d %H:%M:%S"));
    match create_clean_slate_gist(&files_to_migrate, &desc, &token, false, verbose) {
        Ok(new_gist_id) => {
            println!("✅ 全新 Gist 倉庫創建成功！");
            println!("  🆕 新倉庫 ID : {}", new_gist_id);
            if !old_gist_id.is_empty() {
                println!("  🏛️  舊倉庫 ID : {}", old_gist_id);
            }

            // 統一寫入 XDG config.json（保留既有使用者偏好與其他設定）
            let mut unified = GameConfig::read_unified_config();
            unified.gist_id = Some(new_gist_id.clone());
            unified.last_updated = Some(Local::now().to_rfc3339());
            let _ = GameConfig::write_unified_config(&unified);
            println!("  🎯 本地同步管道已自動重新錨定至新倉庫！");

            if delete_old && !old_gist_id.is_empty() && old_gist_id != new_gist_id {
                println!("🗑️  正在銷毀帶有舊修改歷史記錄的舊倉庫: {}...", old_gist_id);
                match delete_gist(&old_gist_id, &token, verbose) {
                    Ok(_) => println!("  💥 舊倉庫已在 GitHub 上徹底銷毀，歷史編輯紀錄完全抹除！"),
                    Err(e) => println!("  ⚠️  舊倉庫刪除失敗 (請確認 Token 具備 gist 刪除權限): {}", e),
                }
            } else if !old_gist_id.is_empty() {
                println!("💡 提示：若需在 GitHub 上徹底刪除舊倉庫，可加上 --delete-old 參數。");
            }

            println!("\n✨ 遷移完成！歷史修訂痕跡已完全抹除切斷。");
        }
        Err(e) => {
            println!("❌ 創建新倉庫失敗: {}", e);
        }
    }
}

// 🛡️ 遠端檔案在位套殼加密控制邏輯 (Remote In-Place Encapsulate & Clean Original)
fn handle_remote_encrypt_command(args: &[String], verbose: bool) {
    let delete_original = !args.iter().any(|a| a == "--keep-raw" || a == "--keep-original");
    let mut filename_opt: Option<&str> = None;
    let mut pass_opt: Option<String> = None;
    let mut iter_opt: Option<u64> = None;

    let mut skip_next = false;
    for (i, arg) in args.iter().enumerate() {
        if i == 0 || i == 1 {
            continue;
        }
        if skip_next {
            skip_next = false;
            continue;
        }
        if arg == "--pass" || arg == "-P" || arg == "--password" {
            if i + 1 < args.len() {
                pass_opt = Some(args[i + 1].clone());
                skip_next = true;
            }
        } else if arg == "--iter" || arg == "--iterations" {
            if i + 1 < args.len() {
                iter_opt = args[i + 1].parse::<u64>().ok();
                skip_next = true;
            }
        } else if arg == "--remote" || arg == "--delete-original" || arg == "--keep-raw" || arg == "-v" || arg == "--verbose" {
            // flag
        } else if !arg.starts_with('-') && filename_opt.is_none() {
            filename_opt = Some(arg);
        }
    }

    let target_file = match filename_opt {
        Some(f) => f,
        None => {
            println!("❌ 錯誤：請指定欲在遠端套殼加密之檔案名稱。");
            println!("   範例 1: a --remote-encrypt config.dae");
            println!("   範例 2 (保留遠端原始檔案): a --remote-encrypt config.dae --keep-raw");
            println!("   範例 3 (對稱密碼防窮舉): a --remote-encrypt config.dae --pass 自訂密碼");
            return;
        }
    };

    println!("\n╔══════════════════════════════════════════════════════════════╗");
    println!("║       🛡️  Cyber-NOte 遠端檔案在位套殼加密 (In-Place Encapsulate)║");
    println!("╚══════════════════════════════════════════════════════════════╝");
    println!("目標遠端檔案: {}", target_file);
    if delete_original {
        println!("策略：原明文檔案將在遠端徹底刪除銷毀，僅留存加密密文殼！");
    } else {
        println!("策略：保留遠端原始明文檔案。");
    }

    let token = match get_github_token(verbose) {
        Ok(t) => t,
        Err(e) => {
            println!("❌ 錯誤：{}", e);
            return;
        }
    };

    println!("📡 [1/3 檢索] 正在從 GitHub Gist 讀取【{}】原始內容...", target_file);
    let raw_content = match fetch_from_gist(target_file, &token, verbose) {
        Ok(c) => c,
        Err(e) => {
            println!("❌ 錯誤：無法從遠端 Gist 檢索檔案 ({}): {}", target_file, e);
            return;
        }
    };

    let new_encrypted_name = format!("{}.gpg", target_file);
    let note_dir = GameConfig::get_note_dir();
    let local_output_path = note_dir.join(&new_encrypted_name);

    println!("🔐 [2/3 加密] 正在為檔案封裝 GPG 加密外殼...");
    let (ciphertext, cipher_mode, key_id_used, iterations_used) = if let Some(pass) = pass_opt {
        let iters = iter_opt.unwrap_or(DEFAULT_S2K_COUNT);
        match encrypt_symmetric_s2k(raw_content.as_bytes(), &pass, iters) {
            Ok(c) => (c, "GPG_SYMMETRIC_S2K", format!("SYMMETRIC-S2K ({} 輪)", iters), iters),
            Err(e) => {
                println!("❌ 對稱防窮舉加密失敗: {}", e);
                return;
            }
        }
    } else {
        let gpg_user_id = match GameConfig::get_gpg_user_id() {
            Ok(id) if !id.trim().is_empty() => id,
            _ => "CyberNOte-Key".to_string(),
        };
        match encrypt_with_gpg(raw_content.as_bytes(), &gpg_user_id) {
            Ok(c) => (c, "GPG_PUBLIC_KEY", gpg_user_id, 0),
            Err(e) => {
                println!("❌ GPG 公鑰加密失敗: {}", e);
                println!("💡 提示：若金鑰尚未匯入，可指定 '--pass 密碼' 啟用對稱防窮舉加密。");
                return;
            }
        }
    };

    // 寫入本地副本與金鑰審計歸檔簿
    let _ = fs::write(&local_output_path, &ciphertext);
    let layer = calculate_gpg_layer(&new_encrypted_name);
    let _ = record_ledger_entry(
        &new_encrypted_name,
        local_output_path.to_str().unwrap_or(&new_encrypted_name),
        &key_id_used,
        cipher_mode,
        iterations_used,
        layer,
        ciphertext.as_bytes(),
        &format!("遠端在位套殼加密 (原明文檔: {}{})", target_file, if delete_original { "，已在遠端銷毀" } else { "" }),
    );

    println!("🚀 [3/3 原子發佈] 正在更新遠端 Gist 倉庫並執行原子替換...");
    match atomic_replace_gist_file(
        if delete_original { Some(target_file) } else { None },
        &new_encrypted_name,
        &ciphertext,
        &token,
        verbose,
    ) {
        Ok(_) => {
            println!("\n✨ 遠端套殼加密完成！");
            paint_line(&format!("  🔒 遠端已發佈密文殼: {}", new_encrypted_name), TerminalColor::Green);
            if delete_original {
                paint_line(&format!("  🗑️  遠端原明文檔案已徹底刪除: {}", target_file), TerminalColor::Cyan);
            }
            println!("  🛡️  加密層級: 第 {} 層 | 金鑰/模式: {}", layer, cipher_mode);
            println!("  📂 本地安全副本已存入: {:?}", local_output_path);
        }
        Err(e) => {
            println!("❌ 遠端替換失敗: {}", e);
        }
    }
}

// 偵測是否具備圖形桌面環境 (避免 NixOS headless systemd 服務觸發 xdg-open)
fn has_gui_session() -> bool {
    let has_display = env::var("DISPLAY").map(|v| !v.trim().is_empty()).unwrap_or(false);
    let has_wayland = env::var("WAYLAND_DISPLAY").map(|v| !v.trim().is_empty()).unwrap_or(false);
    has_display || has_wayland
}

// 網頁端管理引擎控制邏輯 (Rust 原生零依賴伺服器，遵循 XDG runtime/state 規範)
fn handle_web_command(sub_action: Option<&str>, port_opt: Option<&str>, no_open: bool) {
    let cfg = GameConfig::read_unified_config();
    let env_port = env::var("PORT").ok();
    let port: u16 = port_opt
        .and_then(|s| s.parse::<u16>().ok())
        .or_else(|| env_port.as_deref().and_then(|s| s.parse::<u16>().ok()))
        .or(cfg.preferences.default_web_port)
        .or(cfg.web_port)
        .unwrap_or(3000);
    let runtime_dir = GameConfig::get_runtime_dir();
    let state_dir = GameConfig::get_state_dir();
    let pid_file = runtime_dir.join("web.pid");
    let state_file = state_dir.join("web.state");
    let auto_open = !no_open && cfg.preferences.default_auto_open_browser.unwrap_or(true);

    match sub_action {
        Some("stop") => {
            let _ = fs::write(&state_file, "standby");
            let mut stopped = false;
            if pid_file.exists() {
                if let Ok(pid_str) = fs::read_to_string(&pid_file) {
                    if let Ok(pid_num) = pid_str.trim().parse::<i32>() {
                        if pid_num > 0 {
                            println!("正在停止 Web 管理引擎 (PID: {})...", pid_num);
                            #[cfg(unix)]
                            unsafe {
                                libc::kill(pid_num as libc::pid_t, libc::SIGTERM);
                            }
                            stopped = true;
                        }
                    }
                }
                let _ = fs::remove_file(&pid_file);
            }
            if stopped {
                println!("Web 管理引擎已進入待機 (STANDBY)。");
            } else {
                println!("Web 管理引擎已切換為待機模式 (STANDBY)。");
            }
        }
        Some("status") => {
            let is_active = std::net::TcpStream::connect(format!("127.0.0.1:{}", port)).is_ok();
            println!(
                "狀態: {}  埠號: {}  位址: http://127.0.0.1:{}",
                if is_active { "運行中 (ACTIVE)" } else { "待機中 (STANDBY)" },
                port,
                port
            );
            println!("設定: {}", GameConfig::get_unified_config_path().display());
        }
        _ => {
            let is_already_running = std::net::TcpStream::connect(format!("127.0.0.1:{}", port)).is_ok();
            if is_already_running {
                let _ = fs::write(&state_file, "active");
                println!("Cyber-NOte Web 管理引擎已在 http://127.0.0.1:{} 運行中。", port);
                if auto_open && has_gui_session() {
                    let _ = std::process::Command::new("xdg-open")
                        .arg(format!("http://127.0.0.1:{}", port))
                        .stdout(std::process::Stdio::null())
                        .stderr(std::process::Stdio::null())
                        .spawn();
                }
                return;
            }

            println!("Cyber-NOte Web 管理引擎啟動中  http://127.0.0.1:{}", port);
            println!("設定檔: {}", GameConfig::get_unified_config_path().display());
            start_rust_native_web_server(port, &pid_file, &state_file, auto_open);
        }
    }
}

// 啟動 Rust 原生獨立 Web 伺服器（預設僅綁定 127.0.0.1，可由 CYBER_NOTE_BIND 或偏好設定覆蓋）
fn start_rust_native_web_server(port: u16, pid_file: &Path, state_file: &Path, auto_open: bool) {
    let pid = std::process::id();
    let _ = fs::write(pid_file, pid.to_string());
    let _ = fs::write(state_file, "active");

    let cfg = GameConfig::read_unified_config();
    let bind_host = env::var("CYBER_NOTE_BIND")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .or(cfg.preferences.default_web_host)
        .unwrap_or_else(|| "127.0.0.1".to_string());
    let listener = match TcpListener::bind(format!("{}:{}", bind_host, port)) {
        Ok(l) => l,
        Err(e) => {
            println!("伺服器綁定 {}:{} 失敗: {}", bind_host, port, e);
            let _ = fs::remove_file(pid_file);
            return;
        }
    };

    println!("Web 伺服器已就緒 (PID: {}) -> http://{}:{}", pid, bind_host, port);

    if auto_open && has_gui_session() {
        let _ = std::process::Command::new("xdg-open")
            .arg(format!("http://127.0.0.1:{}", port))
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
    }

    for stream in listener.incoming() {
        match stream {
            Ok(stream) => {
                std::thread::spawn(move || {
                    handle_http_connection(stream);
                });
            }
            Err(e) => {
                eprintln!("連線錯誤: {}", e);
            }
        }
    }

    let _ = fs::remove_file(pid_file);
}

// 🌐 處理 HTTP 請求連線
fn handle_http_connection(mut stream: TcpStream) {
    let mut reader = BufReader::new(&stream);
    let mut req_line = String::new();
    if reader.read_line(&mut req_line).is_err() || req_line.trim().is_empty() {
        return;
    }

    let parts: Vec<&str> = req_line.split_whitespace().collect();
    if parts.len() < 2 {
        return;
    }
    let method = parts[0];
    let raw_path = parts[1];
    let path = raw_path.split('?').next().unwrap_or(raw_path);

    let mut content_length: usize = 0;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).is_err() || line.trim().is_empty() {
            break;
        }
        let lower = line.to_lowercase();
        if lower.starts_with("content-length:") {
            if let Some(val) = line.split(':').nth(1) {
                content_length = val.trim().parse().unwrap_or(0);
            }
        }
    }

    let mut body = vec![0u8; content_length];
    if content_length > 0 {
        let _ = reader.read_exact(&mut body);
    }

    if method == "OPTIONS" {
        let response = "HTTP/1.1 200 OK\r\nAccess-Control-Allow-Origin: *\r\nAccess-Control-Allow-Methods: GET, POST, OPTIONS\r\nAccess-Control-Allow-Headers: *\r\nContent-Length: 0\r\n\r\n";
        let _ = stream.write_all(response.as_bytes());
        return;
    }

    if path == "/api/health" {
        let json = r#"{"status":"ok","webEngine":"active","core":"Rust Native Web Engine (Zero-Dependency)"}"#;
        send_json_response(&mut stream, 200, json);
        return;
    }

    if path == "/api/rust/status" {
        let _cfg = GameConfig::read_unified_config();
        let note_dir = GameConfig::get_note_dir();
        let config_dir = GameConfig::get_config_dir();
        let state_dir = GameConfig::get_state_dir();
        let key_id = GameConfig::get_gpg_user_id().unwrap_or_else(|_| "未配置".to_string());
        let gist_id = GameConfig::get_gist_id().unwrap_or_else(|_| "未配置".to_string());
        let token_path = GameConfig::get_secrets_dir().join("token.gpg");
        let has_token = token_path.exists()
            || env::var("A_TOKEN_FILE")
                .ok()
                .map(|p| PathBuf::from(p.trim()).exists())
                .unwrap_or(false);
        let state_file = state_dir.join("web.state");
        let web_state = fs::read_to_string(&state_file).unwrap_or_else(|_| "active".to_string());

        let res_obj = serde_json::json!({
            "rustAvailable": true,
            "binaryPath": "a",
            "version": "0.0.4",
            "engine": "Rust-Native-Zero-Dependency",
            "noteDir": note_dir.to_str().unwrap_or(""),
            "defaultDirStandard": "~/.local/share/cyber-note/notes",
            "configDir": config_dir.to_str().unwrap_or(""),
            "unifiedConfigFile": GameConfig::get_unified_config_path().to_str().unwrap_or(""),
            "secretsDir": GameConfig::get_secrets_dir().to_str().unwrap_or(""),
            "tokenPath": token_path.to_str().unwrap_or(""),
            "keyId": key_id,
            "gistId": gist_id,
            "hasToken": has_token,
            "webState": web_state.trim(),
            "notes": []
        });
        send_json_response(&mut stream, 200, &res_obj.to_string());
        return;
    }

    if path == "/api/rust/config" && method == "POST" {
        if let Ok(body_str) = String::from_utf8(body) {
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(&body_str) {
                let mut unified = GameConfig::read_unified_config();
                if let Some(nd) = val.get("noteDir").and_then(|v| v.as_str()) {
                    if !nd.trim().is_empty() {
                        let p = GameConfig::expand_tilde(nd.trim());
                        let _ = fs::create_dir_all(&p);
                        unified.note_dir = Some(p.to_str().unwrap_or(nd).to_string());
                    }
                }
                if let Some(k) = val.get("keyId").and_then(|v| v.as_str()) {
                    let clean = normalize_gpg_key_id(k);
                    if !clean.is_empty() {
                        if let Err(err_msg) = validate_gpg_key_not_ssh(&clean) {
                            let err = serde_json::json!({ "success": false, "message": err_msg });
                            send_json_response(&mut stream, 400, &err.to_string());
                            return;
                        }
                        unified.key_id = Some(clean);
                    }
                }
                if let Some(g) = val.get("gistId").and_then(|v| v.as_str()) {
                    if !g.trim().is_empty() {
                        unified.gist_id = Some(GameConfig::extract_clean_id(g));
                    }
                }
                if let Some(t) = val.get("token").and_then(|v| v.as_str()) {
                    if !t.trim().is_empty() {
                        let active_key = unified
                            .key_id
                            .clone()
                            .or_else(|| GameConfig::get_gpg_user_id().ok())
                            .unwrap_or_default();
                        if active_key.is_empty() {
                            send_json_response(
                                &mut stream,
                                400,
                                r#"{"success":false,"message":"尚未配置 GPG 金鑰，拒絕以明文寫入 token.gpg"}"#,
                            );
                            return;
                        }
                        match encrypt_with_gpg(t.trim().as_bytes(), &active_key) {
                            Ok(encrypted) => {
                                let sec_file = GameConfig::get_secrets_dir().join("token.gpg");
                                if let Err(e) = fs::write(&sec_file, encrypted.as_bytes()) {
                                    let err = serde_json::json!({ "success": false, "message": format!("寫入 token.gpg 失敗: {}", e) });
                                    send_json_response(&mut stream, 500, &err.to_string());
                                    return;
                                }
                                #[cfg(unix)]
                                {
                                    use std::os::unix::fs::PermissionsExt;
                                    let _ = fs::set_permissions(&sec_file, fs::Permissions::from_mode(0o600));
                                }
                                unified.token_path = Some(sec_file.to_string_lossy().into_owned());
                            }
                            Err(e) => {
                                let err = serde_json::json!({ "success": false, "message": format!("GPG 加密 Token 失敗: {}", e.trim()) });
                                send_json_response(&mut stream, 400, &err.to_string());
                                return;
                            }
                        }
                    }
                }
                unified.last_updated = Some(Local::now().to_rfc3339());
                if let Err(e) = GameConfig::write_unified_config(&unified) {
                    let err = serde_json::json!({ "success": false, "message": e.to_string() });
                    send_json_response(&mut stream, 500, &err.to_string());
                    return;
                }

                let res = serde_json::json!({
                    "success": true,
                    "message": format!("配置已合併保存至 {}", GameConfig::get_unified_config_path().display())
                });
                send_json_response(&mut stream, 200, &res.to_string());
                return;
            }
        }
        send_json_response(&mut stream, 400, r#"{"success":false,"message":"無效的 JSON 格式"}"#);
        return;
    }

    if path == "/api/ledger" {
        let ledger_path = GameConfig::get_app_config_dir().join("key_ledger.json");
        if ledger_path.exists() {
            if let Ok(content) = fs::read_to_string(&ledger_path) {
                send_json_response(&mut stream, 200, &content);
                return;
            }
        }
        send_json_response(&mut stream, 200, "[]");
        return;
    }

    if path == "/api/web/state" && method == "POST" {
        if let Ok(body_str) = String::from_utf8(body) {
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(&body_str) {
                let state = val.get("state").and_then(|s| s.as_str()).unwrap_or("active");
                let state_file = GameConfig::get_state_dir().join("web.state");
                let _ = fs::write(&state_file, state);
                let res = serde_json::json!({
                    "state": state,
                    "message": if state == "active" { "Web 網頁端管理引擎已啟動 (ACTIVE)" } else { "Web 網頁端管理引擎已切換為待機模式 (STANDBY)" }
                });
                send_json_response(&mut stream, 200, &res.to_string());
                return;
            }
        }
        send_json_response(&mut stream, 200, r#"{"state":"active"}"#);
        return;
    }

    serve_static_or_embedded(&mut stream, path);
}

fn send_json_response(stream: &mut TcpStream, code: u16, json: &str) {
    let header = format!(
        "HTTP/1.1 {} OK\r\nContent-Type: application/json; charset=utf-8\r\nAccess-Control-Allow-Origin: *\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        code,
        json.as_bytes().len(),
        json
    );
    let _ = stream.write_all(header.as_bytes());
}

fn get_mime_type(file_path: &str) -> &'static str {
    if file_path.ends_with(".html") {
        "text/html; charset=utf-8"
    } else if file_path.ends_with(".js") || file_path.ends_with(".mjs") {
        "application/javascript; charset=utf-8"
    } else if file_path.ends_with(".css") {
        "text/css; charset=utf-8"
    } else if file_path.ends_with(".json") {
        "application/json; charset=utf-8"
    } else if file_path.ends_with(".svg") {
        "image/svg+xml"
    } else if file_path.ends_with(".png") {
        "image/png"
    } else if file_path.ends_with(".ico") {
        "image/x-icon"
    } else {
        "application/octet-stream"
    }
}

fn serve_static_or_embedded(stream: &mut TcpStream, req_path: &str) {
    let mut rel_path = req_path.trim_start_matches('/');
    if rel_path.is_empty() || rel_path == "index.html" {
        rel_path = "index.html";
    }

    let dist_dirs = [
        PathBuf::from("dist"),
        PathBuf::from("/app/applet/dist"),
        GameConfig::get_app_config_dir().join("web").join("dist"),
    ];

    for dist_dir in &dist_dirs {
        let candidate = dist_dir.join(rel_path);
        if candidate.exists() && candidate.is_file() {
            if let Ok(bytes) = fs::read(&candidate) {
                let mime = get_mime_type(rel_path);
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {}\r\nAccess-Control-Allow-Origin: *\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    mime,
                    bytes.len()
                );
                let _ = stream.write_all(header.as_bytes());
                let _ = stream.write_all(&bytes);
                return;
            }
        }
        let spa_index = dist_dir.join("index.html");
        if !rel_path.starts_with("assets/") && spa_index.exists() {
            if let Ok(bytes) = fs::read(&spa_index) {
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nAccess-Control-Allow-Origin: *\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    bytes.len()
                );
                let _ = stream.write_all(header.as_bytes());
                let _ = stream.write_all(&bytes);
                return;
            }
        }
    }

    let embedded_html = get_embedded_dashboard_html();
    let header = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nAccess-Control-Allow-Origin: *\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        embedded_html.as_bytes().len(),
        embedded_html
    );
    let _ = stream.write_all(header.as_bytes());
}

fn get_embedded_dashboard_html() -> &'static str {
    r#"<!DOCTYPE html>
<html lang="zh-TW" class="dark">
<head>
  <meta charset="UTF-8">
  <meta name="viewport" content="width=device-width, initial-scale=1.0">
  <title>Cyber-NOte · 原生 Web 管理引擎</title>
  <script src="https://cdn.tailwindcss.com"></script>
  <style>
    body { background-color: #0d1117; color: #c9d1d9; font-family: ui-sans-serif, system-ui, -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif; }
    .neon-border { border: 1px solid rgba(16, 185, 129, 0.2); box-shadow: 0 0 15px rgba(16, 185, 129, 0.05); }
    .neon-glow:hover { box-shadow: 0 0 20px rgba(16, 185, 129, 0.15); }
  </style>
</head>
<body class="min-h-screen flex flex-col p-4 md:p-8">
  <header class="max-w-6xl w-full mx-auto mb-8 flex flex-col md:flex-row md:items-center justify-between gap-4 border-b border-gray-800 pb-6">
    <div>
      <div class="flex items-center gap-3">
        <span class="text-3xl">🛡️</span>
        <div>
          <h1 class="text-2xl font-bold tracking-tight text-white flex items-center gap-2">
            Cyber-NOte
            <span class="text-xs px-2.5 py-0.5 rounded-full bg-emerald-950 text-emerald-400 border border-emerald-800 font-mono">v0.0.4 · Rust 原生獨立引擎</span>
          </h1>
          <p class="text-sm text-gray-400 mt-0.5">統一設定管理 · GPG 非對稱金鑰加密隔離 · 零外掛免裝套件</p>
        </div>
      </div>
    </div>
    <div class="flex items-center gap-3">
      <span class="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-md text-xs font-medium bg-emerald-900/40 text-emerald-300 border border-emerald-700/50">
        <span class="w-2 h-2 rounded-full bg-emerald-400 animate-pulse"></span>
        Web 服務運行中 (ACTIVE)
      </span>
      <button onclick="fetchStatus()" class="px-3 py-1.5 rounded-md text-xs font-medium bg-gray-800 hover:bg-gray-700 text-gray-200 border border-gray-700 transition">
        🔄 重新整理狀態
      </button>
    </div>
  </header>

  <main class="max-w-6xl w-full mx-auto grid grid-cols-1 lg:grid-cols-3 gap-6 flex-1">
    <!-- 左側與中欄：狀態卡與統一設定 -->
    <div class="lg:col-span-2 space-y-6">
      <!-- 統一設定檔狀態提示卡 -->
      <div class="bg-gray-900/70 rounded-xl p-5 neon-border">
        <div class="flex items-center justify-between mb-4">
          <h2 class="text-base font-semibold text-white flex items-center gap-2">
            <span>📄</span> 全域統一設定檔 (Unified Configuration)
          </h2>
          <span class="text-xs font-mono text-emerald-400 bg-emerald-950/60 px-2 py-0.5 rounded border border-emerald-900">
            CLI & Web 共用
          </span>
        </div>
        <p class="text-xs text-gray-400 mb-4">
          命令列 (<code class="text-gray-200 bg-gray-800 px-1 py-0.5 rounded">a</code>) 與 Web 管理介面已完全收斂至相同的單一設定檔，變更將全域即時生效。
        </p>
        <div class="bg-black/60 rounded-lg p-3 font-mono text-xs text-emerald-300 border border-gray-800 break-all select-all" id="cfgPath">
          ~/.local/share/cyber-note/config.json
        </div>
      </div>

      <!-- 四宮格狀態卡 -->
      <div class="grid grid-cols-1 sm:grid-cols-2 gap-4">
        <div class="bg-gray-900/60 rounded-xl p-4 border border-gray-800">
          <div class="text-xs text-gray-400 mb-1 flex items-center gap-1.5">
            <span>📂</span> 筆記資料目錄 (Note Dir)
          </div>
          <div class="font-mono text-xs text-gray-200 font-semibold truncate" id="noteDirDisplay">載入中...</div>
        </div>
        <div class="bg-gray-900/60 rounded-xl p-4 border border-gray-800">
          <div class="text-xs text-gray-400 mb-1 flex items-center gap-1.5">
            <span>🔑</span> GPG 金鑰 ID (Key ID)
          </div>
          <div class="font-mono text-xs text-cyan-300 font-semibold truncate" id="keyIdDisplay">載入中...</div>
        </div>
        <div class="bg-gray-900/60 rounded-xl p-4 border border-gray-800">
          <div class="text-xs text-gray-400 mb-1 flex items-center gap-1.5">
            <span>🌐</span> GitHub Gist ID
          </div>
          <div class="font-mono text-xs text-indigo-300 font-semibold truncate" id="gistIdDisplay">載入中...</div>
        </div>
        <div class="bg-gray-900/60 rounded-xl p-4 border border-gray-800">
          <div class="text-xs text-gray-400 mb-1 flex items-center gap-1.5">
            <span>🔒</span> Token 憑證隔離 (POSIX 0600)
          </div>
          <div class="font-mono text-xs font-semibold" id="tokenDisplay">載入中...</div>
        </div>
      </div>

      <!-- 統一設定配置表單 -->
      <div class="bg-gray-900/80 rounded-xl p-6 neon-border">
        <h2 class="text-base font-semibold text-white mb-4 flex items-center gap-2">
          <span>⚙️</span> 即時設定編輯與保存
        </h2>
        <form id="configForm" onsubmit="handleSave(event)" class="space-y-4">
          <div>
            <label class="block text-xs font-medium text-gray-300 mb-1">筆記工作目錄 (Note Directory)</label>
            <input type="text" id="inputNoteDir" placeholder="例: ~/.local/share/cyber-note/notes 或 ~/BOok/NOte"
              class="w-full bg-black/60 border border-gray-700 rounded-lg px-3 py-2 text-sm text-gray-100 focus:outline-none focus:border-emerald-500 font-mono">
          </div>
          <div class="grid grid-cols-1 sm:grid-cols-2 gap-4">
            <div>
              <label class="block text-xs font-medium text-gray-300 mb-1">GPG 公鑰使用者 ID / 指紋</label>
              <input type="text" id="inputKeyId" placeholder="例: CyberNOte 或 16 位金鑰指紋"
                class="w-full bg-black/60 border border-gray-700 rounded-lg px-3 py-2 text-sm text-gray-100 focus:outline-none focus:border-emerald-500 font-mono">
            </div>
            <div>
              <label class="block text-xs font-medium text-gray-300 mb-1">GitHub Gist ID</label>
              <input type="text" id="inputGistId" placeholder="例: e81d7f6b0f9c4263a..."
                class="w-full bg-black/60 border border-gray-700 rounded-lg px-3 py-2 text-sm text-gray-100 focus:outline-none focus:border-emerald-500 font-mono">
            </div>
          </div>
          <div>
            <label class="block text-xs font-medium text-gray-300 mb-1">GitHub Personal Access Token (將經 GPG 加密隔離)</label>
            <input type="password" id="inputToken" placeholder="若保留現有 token.gpg 密文憑證請留空"
              class="w-full bg-black/60 border border-gray-700 rounded-lg px-3 py-2 text-sm text-gray-100 focus:outline-none focus:border-emerald-500 font-mono">
          </div>
          <div class="pt-2 flex items-center justify-between">
            <span id="saveStatus" class="text-xs"></span>
            <button type="submit" class="px-5 py-2 rounded-lg text-sm font-medium bg-emerald-600 hover:bg-emerald-500 text-white shadow-lg transition">
              💾 保存並同步統一設定檔
            </button>
          </div>
        </form>
      </div>
    </div>

    <!-- 右側欄：CLI 快速指引與原生 Web 說明 -->
    <div class="space-y-6">
      <div class="bg-gray-900/60 rounded-xl p-5 border border-gray-800">
        <h3 class="text-sm font-semibold text-white mb-3 flex items-center gap-2">
          <span>⚡</span> 終端常用指令速查
        </h3>
        <div class="space-y-2.5 font-mono text-xs">
          <div class="bg-black/50 p-2.5 rounded border border-gray-800">
            <span class="text-emerald-400">a -w</span>
            <div class="text-gray-400 text-[11px] mt-0.5 font-sans">喚醒 Rust 原生 Web 伺服器</div>
          </div>
          <div class="bg-black/50 p-2.5 rounded border border-gray-800">
            <span class="text-emerald-400">a -w stop</span>
            <div class="text-gray-400 text-[11px] mt-0.5 font-sans">關閉 Web 伺服器並切換待機</div>
          </div>
          <div class="bg-black/50 p-2.5 rounded border border-gray-800">
            <span class="text-emerald-400">a -d --all</span>
            <div class="text-gray-400 text-[11px] mt-0.5 font-sans">批量下載雲端 Gist 全部檔案</div>
          </div>
          <div class="bg-black/50 p-2.5 rounded border border-gray-800">
            <span class="text-emerald-400">a -d 1.txt -o ./1.txt</span>
            <div class="text-gray-400 text-[11px] mt-0.5 font-sans">下載並精確儲存至當前工作目錄</div>
          </div>
          <div class="bg-black/50 p-2.5 rounded border border-gray-800">
            <span class="text-emerald-400">a -k</span>
            <div class="text-gray-400 text-[11px] mt-0.5 font-sans">查看金鑰審計與歸檔簿</div>
          </div>
        </div>
      </div>

      <div class="bg-gray-900/40 rounded-xl p-5 border border-gray-800 text-xs space-y-3">
        <h3 class="font-semibold text-gray-200 flex items-center gap-1.5">
          <span>🛡️</span> 架構安全特色
        </h3>
        <ul class="space-y-2 text-gray-400 list-disc list-inside">
          <li><strong>零套件外掛依賴：</strong>完全由 Rust 原生編譯運行，無需 Node.js、npm 或任何外部環境。</li>
          <li><strong>目錄嚴格收斂：</strong>統一存檔於 <code class="text-gray-300">~/.local/share/cyber-note/</code>。</li>
          <li><strong>金鑰隱私隔離：</strong>Token 憑證一律透過 GPG 封裝並設為 0600 許可權。</li>
        </ul>
      </div>
    </div>
  </main>

  <script>
    async function fetchStatus() {
      try {
        const res = await fetch('/api/rust/status');
        const data = await res.json();
        document.getElementById('noteDirDisplay').textContent = data.noteDir || '未配置';
        document.getElementById('keyIdDisplay').textContent = data.keyId || '未配置';
        document.getElementById('gistIdDisplay').textContent = data.gistId || '未配置';
        
        const tokenEl = document.getElementById('tokenDisplay');
        if (data.hasToken) {
          tokenEl.textContent = '🟢 已封裝隔離 (token.gpg)';
          tokenEl.className = 'font-mono text-xs font-semibold text-emerald-400';
        } else {
          tokenEl.textContent = '⚪ 尚未配置';
          tokenEl.className = 'font-mono text-xs font-semibold text-yellow-400';
        }

        if (data.unifiedConfigFile) {
          document.getElementById('cfgPath').textContent = data.unifiedConfigFile;
        }
        if (!document.getElementById('inputNoteDir').value) {
          document.getElementById('inputNoteDir').value = data.noteDir || '';
        }
        if (!document.getElementById('inputKeyId').value) {
          document.getElementById('inputKeyId').value = data.keyId === '未配置' ? '' : data.keyId;
        }
        if (!document.getElementById('inputGistId').value) {
          document.getElementById('inputGistId').value = data.gistId === '未配置' ? '' : data.gistId;
        }
      } catch (err) {
        console.error('無法取得狀態:', err);
      }
    }

    async function handleSave(e) {
      e.preventDefault();
      const statusEl = document.getElementById('saveStatus');
      statusEl.textContent = '⏳ 正在寫入統一設定檔...';
      statusEl.className = 'text-xs text-yellow-400';

      const payload = {
        noteDir: document.getElementById('inputNoteDir').value.trim(),
        keyId: document.getElementById('inputKeyId').value.trim(),
        gistId: document.getElementById('inputGistId').value.trim(),
      };
      const token = document.getElementById('inputToken').value.trim();
      if (token) payload.token = token;

      try {
        const res = await fetch('/api/rust/config', {
          method: 'POST',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify(payload)
        });
        const result = await res.json();
        if (result.success) {
          statusEl.textContent = '✨ ' + result.message;
          statusEl.className = 'text-xs text-emerald-400';
          fetchStatus();
        } else {
          statusEl.textContent = '❌ 保存失敗: ' + (result.message || '未知錯誤');
          statusEl.className = 'text-xs text-red-400';
        }
      } catch (err) {
        statusEl.textContent = '❌ 網路通信錯誤: ' + err.message;
        statusEl.className = 'text-xs text-red-400';
      }
    }

    fetchStatus();
  </script>
</body>
</html>
"#
}


// 統一用法說明：可組合參數置頂，固定功能置底
fn print_usage() {
    println!("用法:");
    println!("  [可組合參數]  以下旗標可自由搭配或合併書寫 (如 -eu / -dx / -dxp / -ex)");
    println!("    -e, --encrypt        加密 (公鑰或 --pass S2K 65,011,712 輪，可巢狀疊加 .gpg)");
    println!("    -x, --decrypt        解密 (剝離一層 .gpg，支援 --pass；與 -e 同用會先加密再解密)");
    println!("    -u, --upload         上傳至雲端 Gist (無目標時預設本年度主筆記)");
    println!("    -d, --download       自雲端 Gist 下載 (無目標時預設本年度主筆記)");
    println!("    -p, --print          打印內容至終端 (可搭配 -x / -d / -e / -a)");
    println!("    -a, --all            全部 (搭配 -d 下載全部；搭配 -p / -u 指向本年度主筆記)");
    println!();
    println!("  [輔助選項]");
    println!("    -o, --out <路徑>     自訂輸出檔案或目錄 (預設: 本地/筆記目錄)");
    println!("    --pass <密碼>        對稱加密/解密密碼 (亦可指定 --iter <輪數>)");
    println!("    -v, --verbose        顯示詳細除錯資訊");
    println!();
    println!("  [組合範例]");
    println!("    a -e 1.txt                  # 加密本地檔案為 1.txt.gpg");
    println!("    a -eu 1.txt                 # 加密並上傳至雲端 Gist");
    println!("    a -ex 1.txt                 # 先加密再解密 (結果與原文一致)");
    println!("    a -exp 1.txt                # 先加密再解密並打印");
    println!("    a -x 1.txt.gpg              # 解密還原一層封裝");
    println!("    a -xp 1.txt.gpg             # 解密並打印至終端 (不落盤)");
    println!("    a -dx 1.txt.gpg             # 下載並解密還原");
    println!("    a -dxp 1.txt.gpg            # 下載、解密並打印 (加 -o 可同時存檔)");
    println!("    a -da -o ./                 # 批量下載 Gist 全部檔案至目前目錄");
    println!("    a -dax -o ./                # 批量下載並解密全部檔案");
    println!("    a -deu config.txt           # 下載、加密並重新上傳");
    println!("    a -p                        # 解密並列印今年度主筆記 (-p 2025 讀雲端年份)");
    println!("    a -u                        # 上傳今年度主筆記至 Gist (-u 1.txt 直接上傳)");
    println!();
    println!("  [固定功能]");
    println!("    a <筆記內容>                # 追加寫入並以 GPG 公鑰加密今年度主筆記");
    println!("    cat 檔案 | a                # 管道串流加密追加");
    println!("    a -r1 / a -r 1-100          # 刪除倒數第 N 行或區間行");
    println!("    a -r <關鍵字>               # 刪除包含該關鍵字的所有行");
    println!("    a -l, --list                # 列出雲端 Gist 全部檔案");
    println!("    a -k, --ledger              # 查看金鑰歸檔簿審計清單");
    println!("    a -w, --web [stop|status]   # 啟動/管理原生 Web 後台 (--port / --no-open)");
    println!("    a --migrate-repo            # 建立全新 Gist 抹除歷史 (--delete-old)");
    println!("    a --rm-remote <檔名>        # 自遠端 Gist 刪除指定檔案");
    println!("    a --set-dir <路徑>          # 修改筆記本地存儲目錄");
    println!("    a -i, --init                # 系統配置精靈");
    println!("    a -h, --help                # 顯示本說明");
}

#[derive(Default, Debug)]
struct PipelineOpts {
    encrypt: bool,
    decrypt: bool,
    upload: bool,
    download: bool,
    print: bool,
    all: bool,
    verbose: bool,
    pass: Option<String>,
    iter: Option<u64>,
    out: Option<String>,
    targets: Vec<String>,
}

impl PipelineOpts {
    fn has_action(&self) -> bool {
        self.encrypt || self.decrypt || self.upload || self.download || self.print || self.all
    }
}

fn is_composable_short_bundle(arg: &str) -> bool {
    if !arg.starts_with('-') || arg.starts_with("--") || arg.len() < 2 {
        return false;
    }
    arg[1..]
        .chars()
        .all(|c| matches!(c, 'e' | 'x' | 'u' | 'd' | 'p' | 'a' | 'v' | 's'))
}

fn is_composable_long_flag(arg: &str) -> bool {
    matches!(
        arg,
        "--encrypt"
            | "--protect"
            | "--decrypt"
            | "--upload"
            | "--sync"
            | "--download"
            | "--print"
            | "--all"
            | "--out"
            | "--output"
            | "--pass"
            | "--password"
            | "--iter"
            | "--iterations"
            | "--verbose"
    ) || arg.starts_with("--out=")
        || arg.starts_with("--output=")
        || arg.starts_with("--pass=")
        || arg.starts_with("--password=")
        || arg.starts_with("--iter=")
        || arg.starts_with("--iterations=")
}

fn looks_like_pipeline_invocation(args: &[String]) -> bool {
    if args.len() < 2 {
        return false;
    }
    let first = args[1].as_str();
    is_composable_short_bundle(first)
        || is_composable_long_flag(first)
        || first == "-o"
        || first == "-P"
}

fn parse_pipeline_args(args: &[String]) -> Result<PipelineOpts, String> {
    let mut opts = PipelineOpts::default();
    let mut after_double_dash = false;
    let mut i = 1;

    while i < args.len() {
        let arg = args[i].as_str();
        if after_double_dash {
            opts.targets.push(arg.to_string());
            i += 1;
            continue;
        }
        if arg == "--" {
            after_double_dash = true;
            i += 1;
            continue;
        }
        if arg == "-o" || arg == "--out" || arg == "--output" {
            if i + 1 >= args.len() {
                return Err(format!("參數 {} 需要提供路徑值", arg));
            }
            opts.out = Some(args[i + 1].clone());
            i += 2;
            continue;
        }
        if let Some(val) = arg
            .strip_prefix("--out=")
            .or_else(|| arg.strip_prefix("--output="))
        {
            opts.out = Some(val.to_string());
            i += 1;
            continue;
        }
        if arg == "--pass" || arg == "-P" || arg == "--password" {
            if i + 1 >= args.len() {
                return Err(format!("參數 {} 需要提供密碼值", arg));
            }
            opts.pass = Some(args[i + 1].clone());
            i += 2;
            continue;
        }
        if let Some(val) = arg
            .strip_prefix("--pass=")
            .or_else(|| arg.strip_prefix("--password="))
        {
            opts.pass = Some(val.to_string());
            i += 1;
            continue;
        }
        if arg == "--iter" || arg == "--iterations" {
            if i + 1 >= args.len() {
                return Err(format!("參數 {} 需要提供迭代輪數", arg));
            }
            let n = args[i + 1]
                .parse::<u64>()
                .map_err(|_| format!("無效的迭代輪數: {}", args[i + 1]))?;
            opts.iter = Some(n);
            i += 2;
            continue;
        }
        if let Some(val) = arg
            .strip_prefix("--iter=")
            .or_else(|| arg.strip_prefix("--iterations="))
        {
            let n = val
                .parse::<u64>()
                .map_err(|_| format!("無效的迭代輪數: {}", val))?;
            opts.iter = Some(n);
            i += 1;
            continue;
        }
        match arg {
            "--encrypt" | "--protect" => opts.encrypt = true,
            "--decrypt" => opts.decrypt = true,
            "--upload" | "--sync" => opts.upload = true,
            "--download" => opts.download = true,
            "--print" => opts.print = true,
            "--all" => opts.all = true,
            "--verbose" => opts.verbose = true,
            _ if is_composable_short_bundle(arg) => {
                for ch in arg[1..].chars() {
                    match ch {
                        'e' => opts.encrypt = true,
                        'x' => opts.decrypt = true,
                        'u' | 's' => opts.upload = true,
                        'd' => opts.download = true,
                        'p' => opts.print = true,
                        'a' => opts.all = true,
                        'v' => opts.verbose = true,
                        _ => {}
                    }
                }
            }
            _ if arg.starts_with('-') => {
                return Err(format!("未知參數: {} (執行 a -h 查看用法)", arg));
            }
            _ => opts.targets.push(arg.to_string()),
        }
        i += 1;
    }

    Ok(opts)
}

fn encrypt_bytes_for_pipeline(
    raw_bytes: &[u8],
    pass_opt: Option<&str>,
    iter_opt: Option<u64>,
) -> Result<(String, String, String, u64), String> {
    let s2k_count = iter_opt.unwrap_or(DEFAULT_S2K_COUNT);
    if let Some(pass) = pass_opt {
        let c = encrypt_symmetric_s2k(raw_bytes, pass, s2k_count)?;
        Ok((
            c,
            "GPG_SYMMETRIC_S2K".to_string(),
            format!("SYMMETRIC-S2K ({} 輪)", s2k_count),
            s2k_count,
        ))
    } else if let Ok(gpg_key) = GameConfig::get_gpg_user_id() {
        let c = encrypt_with_gpg(raw_bytes, &gpg_key)?;
        Ok((c, "GPG_PUBLIC_KEY".to_string(), gpg_key, 0))
    } else {
        let pass = prompt_secret("未配置 GPG 公鑰，請輸入對稱加密密碼 (S2K 加固)", None);
        if pass.is_empty() {
            return Err("密碼不得為空".to_string());
        }
        let c = encrypt_symmetric_s2k(raw_bytes, &pass, s2k_count)?;
        Ok((
            c,
            "GPG_SYMMETRIC_S2K".to_string(),
            format!("SYMMETRIC-S2K ({} 輪)", s2k_count),
            s2k_count,
        ))
    }
}

fn resolve_pipeline_output_path(
    opts: &PipelineOpts,
    active_name: &str,
    source_target: Option<&str>,
    is_from_remote: bool,
    is_batch: bool,
    note_dir: &Path,
) -> PathBuf {
    if let Some(ref out_str) = opts.out {
        let p = Path::new(out_str);
        if is_batch || out_str.ends_with('/') || p.is_dir() {
            return p.join(active_name);
        }
        return PathBuf::from(out_str);
    }

    if is_from_remote {
        if !is_batch {
            if let Some(orig) = source_target {
                if orig.starts_with("./") || orig.starts_with("../") || orig.starts_with('/') {
                    let orig_path = Path::new(orig);
                    if let Some(parent) = orig_path.parent() {
                        if !parent.as_os_str().is_empty() {
                            return parent.join(active_name);
                        }
                    }
                    return PathBuf::from(active_name);
                }
            }
        }
        return note_dir.join(active_name);
    }

    if let Some(orig) = source_target {
        let orig_path = Path::new(orig);
        if let Some(parent) = orig_path.parent() {
            if !parent.as_os_str().is_empty() {
                return parent.join(active_name);
            }
        }
    }

    PathBuf::from(active_name)
}

fn run_pipeline_item(
    opts: &PipelineOpts,
    initial_bytes: Vec<u8>,
    initial_name: String,
    source_target: Option<&str>,
    is_from_remote: bool,
    is_batch: bool,
    has_explicit_target: bool,
    note_dir: &Path,
    token_opt: Option<&str>,
) -> bool {
    let original_sha = compute_sha256(&initial_bytes);
    let mut bytes = initial_bytes;
    let mut active_name = initial_name;
    let mut encrypted_in_pipeline = false;

    // 1. 加密（始終先於解密，確保 -ex 為「先加密再解密，結果不變」）
    if opts.encrypt {
        match encrypt_bytes_for_pipeline(&bytes, opts.pass.as_deref(), opts.iter) {
            Ok((ciphertext, cipher_mode, key_id_used, iterations_used)) => {
                bytes = ciphertext.into_bytes();
                active_name = format!("{}.gpg", active_name);
                encrypted_in_pipeline = true;
                let layer = calculate_gpg_layer(&active_name);
                let ledger_path = resolve_pipeline_output_path(
                    opts,
                    &active_name,
                    source_target,
                    is_from_remote,
                    is_batch,
                    note_dir,
                );
                let _ = record_ledger_entry(
                    &active_name,
                    ledger_path.to_str().unwrap_or(&active_name),
                    &key_id_used,
                    &cipher_mode,
                    iterations_used,
                    layer,
                    &bytes,
                    if layer > 1 {
                        "巢狀多重加密封裝"
                    } else {
                        "組合管線加密封裝"
                    },
                );
                let sha = compute_sha256(&bytes);
                if opts.decrypt {
                    println!(
                        "  {}  已先加密 -> {} (第 {} 層, {:.2} KB)",
                        dim_text("加密"),
                        active_name,
                        layer,
                        bytes.len() as f64 / 1024.0
                    );
                } else if !opts.print || is_batch {
                    println!(
                        "  {}  {} (第 {} 層, {:.2} KB, SHA-256: {})",
                        ok_text("已加密"),
                        active_name,
                        layer,
                        bytes.len() as f64 / 1024.0,
                        &sha[..16]
                    );
                }
            }
            Err(e) => {
                println!("  {}  加密失敗 ({}): {}", err_text("錯誤"), active_name, e);
                return false;
            }
        }
    }

    // 2. 解密（位於加密之後）
    if opts.decrypt {
        let enc_str = match String::from_utf8(bytes) {
            Ok(s) => s,
            Err(_) => {
                println!(
                    "  {}  解密失敗 ({}): 內容非 ASCII/UTF-8 密文",
                    err_text("錯誤"),
                    active_name
                );
                return false;
            }
        };
        match decrypt_bytes_with_gpg(&enc_str, opts.pass.as_deref()) {
            Ok(decrypted) => {
                bytes = decrypted;
                if let Some(stripped) = active_name.strip_suffix(".gpg") {
                    active_name = stripped.to_string();
                } else if !encrypted_in_pipeline && opts.out.is_none() {
                    active_name = format!("{}.decrypted", active_name);
                }
                if opts.encrypt {
                    let unchanged = compute_sha256(&bytes) == original_sha;
                    println!(
                        "  {}  已解密還原 -> {} ({})",
                        ok_text("完成"),
                        active_name,
                        if unchanged {
                            "內容與輸入完全一致"
                        } else {
                            "已完成先加密再解密"
                        }
                    );
                } else if !opts.print || is_batch {
                    println!(
                        "  {}  {} ({:.2} KB)",
                        ok_text("已解密"),
                        active_name,
                        bytes.len() as f64 / 1024.0
                    );
                }
            }
            Err(e) => {
                println!("  {}  解密失敗 ({}): {}", err_text("錯誤"), active_name, e);
                if opts.pass.is_none() {
                    println!("  {}", dim_text("若為密碼加密檔案，請加上 --pass <密碼>"));
                }
                return false;
            }
        }
    }

    // 3. 寫入磁碟（依組合意圖決定，避免單純 -p/-xp/-dxp/-ep 意外落盤）
    let should_write = if opts.out.is_some() {
        true
    } else if opts.encrypt && opts.decrypt {
        false
    } else if opts.print && !opts.upload && !(opts.download && opts.all) {
        false
    } else {
        opts.encrypt || opts.decrypt || opts.download
    };

    if should_write {
        let out_path = resolve_pipeline_output_path(
            opts,
            &active_name,
            source_target,
            is_from_remote,
            is_batch,
            note_dir,
        );
        if let Some(parent) = out_path.parent() {
            if !parent.as_os_str().is_empty() {
                let _ = fs::create_dir_all(parent);
            }
        }
        match fs::write(&out_path, &bytes) {
            Ok(_) => {
                println!(
                    "  {}  {} ({:.2} KB)",
                    ok_text("已寫入"),
                    out_path.display(),
                    bytes.len() as f64 / 1024.0
                );
            }
            Err(e) => {
                println!("  {}  寫入失敗 ({}): {}", err_text("錯誤"), out_path.display(), e);
                return false;
            }
        }
    }

    // 4. 上傳至雲端 Gist
    if opts.upload {
        let token = match token_opt {
            Some(t) => t,
            None => {
                println!("  {}  缺少 GitHub Token，無法上傳", err_text("錯誤"));
                return false;
            }
        };
        if !opts.encrypt && !opts.decrypt && has_explicit_target && !active_name.ends_with(".gpg") {
            println!(
                "  {}",
                dim_text("提示: 目前未帶 -e，將以明文上傳；如需加密上傳請使用 a -eu <檔案>")
            );
        }
        let payload = match String::from_utf8(bytes.clone()) {
            Ok(s) => s,
            Err(_) => {
                println!(
                    "  {}  二進位檔案無法直接以明文上傳，請加上 -e (例如 a -eu <檔案>)",
                    err_text("錯誤")
                );
                return false;
            }
        };
        match sync_to_gist(&payload, &active_name, token, opts.verbose) {
            Ok(_) => println!("  {}  {}", ok_text("已上傳"), active_name),
            Err(e) => {
                println!("  {}  上傳失敗 ({}): {}", err_text("錯誤"), active_name, e);
                return false;
            }
        }
    }

    // 5. 打印至終端
    if opts.print {
        if is_batch {
            println!("\n{}", dim_text(&format!("--- {} ---", active_name)));
        }
        match String::from_utf8(bytes) {
            Ok(text) => {
                if opts.encrypt && !opts.decrypt {
                    print!("{}", text);
                    if !text.ends_with('\n') {
                        println!();
                    }
                } else {
                    print_content_colored(&text);
                }
            }
            Err(e) => {
                let len = e.into_bytes().len();
                println!(
                    "  {}",
                    dim_text(&format!("(二進位內容，共 {} Bytes，無法直接打印)", len))
                );
            }
        }
    }

    true
}

fn run_pipeline(opts: &PipelineOpts, current_year: &str, note_dir: &Path, default_file_str: &str) {
    // 僅帶 -a / -v 等無實質動作時，等同打印本年度主筆記
    let mut effective_print = opts.print;
    if !opts.encrypt && !opts.decrypt && !opts.upload && !opts.download && !opts.print && opts.all {
        effective_print = true;
    }

    let eff = PipelineOpts {
        encrypt: opts.encrypt,
        decrypt: opts.decrypt,
        upload: opts.upload,
        download: opts.download,
        print: effective_print,
        all: opts.all,
        verbose: opts.verbose,
        pass: opts.pass.clone(),
        iter: opts.iter,
        out: opts.out.clone(),
        targets: opts.targets.clone(),
    };

    if !eff.has_action() {
        print_usage();
        return;
    }

    let token_owned = if eff.download || eff.upload {
        match get_github_token(eff.verbose) {
            Ok(t) => Some(t),
            Err(e) => {
                println!("{}  {}", err_text("錯誤"), e);
                return;
            }
        }
    } else {
        None
    };

    // 模式 A：下載全部雲端檔案 (a -da / a -dax / a -dap / a -deau ...)
    if eff.download && eff.all {
        let token = token_owned.as_deref().unwrap();
        let files = match list_gist_files(token, eff.verbose) {
            Ok(f) => f,
            Err(e) => {
                println!("{}  獲取清單失敗: {}", err_text("錯誤"), e);
                return;
            }
        };
        if files.is_empty() {
            println!("雲端 Gist 倉庫目前無任何檔案。");
            return;
        }
        let mut ok_count = 0usize;
        let total = files.len();
        for (idx, file_name) in files.iter().enumerate() {
            println!("[{}/{}] {}", idx + 1, total, file_name);
            match fetch_from_gist(file_name, token, eff.verbose) {
                Ok(content) => {
                    if run_pipeline_item(
                        &eff,
                        content.into_bytes(),
                        file_name.clone(),
                        Some(file_name.as_str()),
                        true,
                        true,
                        true,
                        note_dir,
                        token_owned.as_deref(),
                    ) {
                        ok_count += 1;
                    }
                }
                Err(e) => println!("  {}  下載失敗: {}", err_text("錯誤"), e),
            }
        }
        println!();
        println!("{}  共處理 {}/{} 個檔案", ok_text("完成"), ok_count, total);
        return;
    }

    // 決定目標清單（未指定時預設本年度主筆記）
    let has_explicit_target = !eff.targets.is_empty();
    let targets: Vec<String> = if has_explicit_target {
        eff.targets.clone()
    } else {
        vec![format!("{}.note.gpg", current_year)]
    };

    for raw_target in &targets {
        // 4 位數年份自動視為 <YYYY>.note.gpg
        let is_year = raw_target.len() == 4 && raw_target.chars().all(|c| c.is_ascii_digit());
        let resolved_remote_name = if is_year {
            format!("{}.note.gpg", raw_target)
        } else {
            raw_target.clone()
        };

        // 未顯式帶 -d，但只帶 -p 且目標為非本地路徑名稱（如年份 2025 或遠端檔名）時自動自雲端讀取
        let is_local_path_syntax = raw_target.starts_with("./")
            || raw_target.starts_with("../")
            || raw_target.starts_with('/');
        let auto_remote_for_print = !eff.download
            && eff.print
            && !eff.encrypt
            && !eff.decrypt
            && !eff.upload
            && has_explicit_target
            && !is_local_path_syntax
            && !Path::new(raw_target).exists();

        let (initial_bytes, initial_name, is_from_remote, item_token_owned) =
            if eff.download || auto_remote_for_print {
                let tok_holder = if token_owned.is_none() {
                    match get_github_token(eff.verbose) {
                        Ok(t) => Some(t),
                        Err(e) => {
                            println!("{}  {}", err_text("錯誤"), e);
                            return;
                        }
                    }
                } else {
                    None
                };
                let tok = token_owned
                    .as_deref()
                    .or(tok_holder.as_deref())
                    .unwrap();
                match fetch_from_gist(&resolved_remote_name, tok, eff.verbose) {
                    Ok(content) => (
                        content.into_bytes(),
                        resolved_remote_name.clone(),
                        true,
                        tok_holder,
                    ),
                    Err(e) => {
                        println!(
                            "{}  雲端獲取失敗 ({}): {}",
                            err_text("錯誤"),
                            resolved_remote_name,
                            e
                        );
                        continue;
                    }
                }
            } else {
                let local_path = if has_explicit_target {
                    PathBuf::from(raw_target)
                } else {
                    PathBuf::from(default_file_str)
                };
                if !local_path.exists() {
                    if !has_explicit_target {
                        println!("本地尚未檢測到本年度機密文檔記錄。");
                    } else {
                        println!("{}  找不到檔案: {}", err_text("錯誤"), local_path.display());
                    }
                    continue;
                }
                let bytes = match fs::read(&local_path) {
                    Ok(b) => b,
                    Err(e) => {
                        println!("{}  讀取失敗 ({}): {}", err_text("錯誤"), local_path.display(), e);
                        continue;
                    }
                };
                let fname = local_path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("file")
                    .to_string();
                (bytes, fname, false, None)
            };

        let active_token = token_owned
            .as_deref()
            .or(item_token_owned.as_deref());

        let _ = run_pipeline_item(
            &eff,
            initial_bytes,
            initial_name,
            if has_explicit_target {
                Some(raw_target.as_str())
            } else {
                Some(default_file_str)
            },
            is_from_remote,
            false,
            has_explicit_target,
            note_dir,
            active_token,
        );
    }
}


fn main() {
    let args: Vec<String> = env::args().collect();
    let current_year = Local::now().format("%Y").to_string();
    let note_dir = GameConfig::get_note_dir();
    let default_file_path = note_dir.join(format!("{}.note.gpg", current_year));
    let default_file_str = default_file_path.to_str().unwrap();
    let verbose = args
        .iter()
        .any(|arg| arg == "-v" || arg == "-vv" || arg == "--verbose");

    // ✨ 0. Web 網頁端管理引擎 (-w / --web / web)
    if args.len() > 1 && (args[1] == "-w" || args[1] == "--web" || args[1] == "web") {
        let mut sub_action: Option<&str> = None;
        let mut port_opt: Option<&str> = None;
        let mut no_open = false;
        let mut i = 2;
        while i < args.len() {
            let arg = args[i].as_str();
            if arg == "--no-open" {
                no_open = true;
            } else if arg == "--port" || arg == "-P" {
                if i + 1 < args.len() {
                    port_opt = Some(args[i + 1].as_str());
                    i += 1;
                }
            } else if let Some(val) = arg.strip_prefix("--port=") {
                port_opt = Some(val);
            } else if arg == "stop" || arg == "status" || arg == "start" {
                sub_action = Some(arg);
            } else if arg.chars().all(|c| c.is_ascii_digit()) && !arg.is_empty() {
                port_opt = Some(arg);
            }
            i += 1;
        }
        handle_web_command(sub_action, port_opt, no_open);
        return;
    }

    // ✨ 0.5 說明頁 (-h / --help / help)
    if args.len() > 1 && (args[1] == "-h" || args[1] == "--help" || args[1] == "help") {
        print_usage();
        return;
    }

    // ✨ 2.5 倉庫修改歷史記錄抹除與全新遷移 (--migrate-repo / --clean-slate / --new-repo)
    if args.len() > 1
        && (args[1] == "--migrate-repo"
            || args[1] == "--clean-slate"
            || args[1] == "--new-repo")
    {
        handle_migrate_repo_command(&args, verbose);
        return;
    }

    // ✨ 2.6 遠端檔案在位套殼加密 (--remote-encrypt / --encapsulate-remote)
    if args.len() > 1
        && (args[1] == "--remote-encrypt" || args[1] == "--encapsulate-remote")
    {
        handle_remote_encrypt_command(&args, verbose);
        return;
    }

    // ✨ 2.7 刪除遠端 Gist 檔案 (--rm-remote / --delete-remote)
    if args.len() > 1 && (args[1] == "--rm-remote" || args[1] == "--delete-remote") {
        if args.len() < 3 {
            println!("❌ 錯誤：請指定欲自遠端刪除之檔案名稱。範例: a --rm-remote config.dae");
            return;
        }
        let target_file = &args[2];
        let token = match get_github_token(verbose) {
            Ok(t) => t,
            Err(e) => {
                println!("❌ 錯誤：{}", e);
                return;
            }
        };
        match delete_gist_file(target_file, &token, verbose) {
            Ok(_) => paint_line(&format!("🗑️ 已成功自遠端 Gist 刪除檔案: {}", target_file), TerminalColor::Green),
            Err(e) => println!("{}", e),
        }
        return;
    }

    // ✨ 3. 金鑰審計記錄簿：a -k / a --ledger / a --keys / a --key-ledger
    if args.len() > 1
        && (args[1] == "-k"
            || args[1] == "--ledger"
            || args[1] == "--keys"
            || args[1] == "--key-ledger")
    {
        print_ledger_table();
        return;
    }

    // ✨ 4. 單獨修改目錄：a --set-dir [路徑]
    if args.len() > 1 && (args[1] == "--set-dir" || args[1] == "-dir" || args[1] == "--dir") {
        if args.len() < 3 {
            println!("❌ 錯誤：請提供目標目錄路徑。範例: a --set-dir ~/MyNotes");
            return;
        }
        let target_dir = &args[2];
        match GameConfig::set_persistent_dir(target_dir) {
            Ok(p) => println!("✨ 機密文檔存儲目錄已切換為: {:?}", p),
            Err(e) => println!("❌ 切換目錄失敗: {}", e),
        }
        return;
    }

    // ✨ 5. 手動觸發系統配置精靈
    if args.len() > 1 && (args[1] == "--init" || args[1] == "-i" || args[1] == "init") {
        run_init_wizard();
        return;
    }

    // ✨ 6. 可組合管線：加密(-e) / 解密(-x) / 上傳(-u) / 下載(-d) / 打印(-p) / 全部(-a)
    if looks_like_pipeline_invocation(&args) {
        match parse_pipeline_args(&args) {
            Ok(opts) => run_pipeline(&opts, &current_year, &note_dir, default_file_str),
            Err(e) => println!("{}  {}", err_text("錯誤"), e),
        }
        return;
    }

    // ✨ 8. 列出雲端檔案 (-l / --list)：以持久化圖示綁定對應 GPG 金鑰，底部顯示圖例
    if args.len() > 1 && (args[1] == "-l" || args[1] == "--list") {
        const KEY_ICON_PALETTE: &[&str] = &[
            "🔑", "💎", "🔷", "🟢", "🟠", "🟣", "🔺", "⭐",
            "🌙", "🔥", "❄️", "⚡", "🎯", "🧭", "🛡️", "🍀",
        ];

        match get_github_token(verbose) {
            Ok(token) => {
                match list_gist_files_with_content(&token, verbose) {
                    Ok(entries) => {
                        let key_map = load_local_key_map();
                        let mut unified = GameConfig::read_unified_config();
                        let mut icons_dirty = false;

                        // 圖例項目：(群組ID, 顯示圖示, 標籤, 檔案數, 排序權重)
                        let mut legend: std::collections::BTreeMap<
                            String,
                            (String, String, usize, u8),
                        > = std::collections::BTreeMap::new();

                        let mut assign_key_icon = |canonical_id: &str| -> String {
                            if let Some(existing) = unified.preferences.key_icons.get(canonical_id)
                            {
                                return existing.clone();
                            }
                            let used: std::collections::HashSet<&str> = unified
                                .preferences
                                .key_icons
                                .values()
                                .map(String::as_str)
                                .collect();
                            let chosen = KEY_ICON_PALETTE
                                .iter()
                                .copied()
                                .find(|icon| !used.contains(*icon))
                                .unwrap_or_else(|| {
                                    let idx = canonical_id
                                        .bytes()
                                        .fold(0usize, |acc, b| acc.wrapping_add(b as usize))
                                        % KEY_ICON_PALETTE.len();
                                    KEY_ICON_PALETTE[idx]
                                })
                                .to_string();
                            unified
                                .preferences
                                .key_icons
                                .insert(canonical_id.to_string(), chosen.clone());
                            icons_dirty = true;
                            chosen
                        };

                        println!("雲端檔案清單 (共 {} 個)：", entries.len());
                        println!("------------------------------------------------------------");
                        for (idx, entry) in entries.iter().enumerate() {
                            let enc = match &entry.content {
                                Some(c) => detect_content_encryption(c),
                                None => DetectedEncryption::Unknown,
                            };

                            let (group_id, icon, label, sort_rank) = match enc {
                                DetectedEncryption::PublicKey(packet_key_id) => {
                                    if let Some(info) = key_map.get(&packet_key_id) {
                                        let icon = assign_key_icon(&info.primary_id);
                                        let lbl = match info.uid {
                                            Some(ref u) => format!("{}  {}", info.primary_id, u),
                                            None => info.primary_id.clone(),
                                        };
                                        (info.primary_id.clone(), icon, lbl, 0u8)
                                    } else {
                                        let icon = assign_key_icon(&packet_key_id);
                                        let lbl = format!("{}  (未在本機匯入)", packet_key_id);
                                        (packet_key_id, icon, lbl, 1u8)
                                    }
                                }
                                DetectedEncryption::HiddenRecipient => (
                                    "__hidden__".to_string(),
                                    "🕵️".to_string(),
                                    "匿名/隱藏接收者".to_string(),
                                    2u8,
                                ),
                                DetectedEncryption::SymmetricS2k => (
                                    "__s2k__".to_string(),
                                    "🔒".to_string(),
                                    "對稱密碼 (S2K)".to_string(),
                                    3u8,
                                ),
                                DetectedEncryption::Plaintext => (
                                    "__plain__".to_string(),
                                    "📄".to_string(),
                                    "明文未加密".to_string(),
                                    4u8,
                                ),
                                DetectedEncryption::Unknown => (
                                    "__unknown__".to_string(),
                                    "❔".to_string(),
                                    "無法識別加密資訊".to_string(),
                                    5u8,
                                ),
                            };

                            let item = legend
                                .entry(group_id)
                                .or_insert_with(|| (icon.clone(), label, 0, sort_rank));
                            item.2 += 1;

                            paint_line(
                                &format!("{:02} {} {}", idx + 1, icon, entry.name),
                                TerminalColor::Cyan,
                            );
                        }

                        if icons_dirty
                            && !GameConfig::is_readonly_config(
                                &GameConfig::get_unified_config_path(),
                            )
                        {
                            let _ = GameConfig::write_unified_config(&unified);
                        }

                        println!("------------------------------------------------------------");
                        let mut legend_rows: Vec<(u8, String, String, usize)> = legend
                            .into_values()
                            .map(|(icon, label, count, rank)| (rank, icon, label, count))
                            .collect();
                        legend_rows.sort_by(|a, b| a.0.cmp(&b.0).then(b.3.cmp(&a.3)).then(a.2.cmp(&b.2)));
                        for (_, icon, label, count) in legend_rows {
                            println!("{} {} {}", icon, label, dim_text(&format!("({})", count)));
                        }
                    }
                    Err(e) => println!("{}  獲取清單失敗: {}", err_text("錯誤"), e),
                }
            }
            Err(e) => println!("{}  {}", err_text("錯誤"), e),
        }
        return;
    }

    // (原 -d 邏輯已整合進上方可組合管線 run_pipeline)

    // ✨ 10. 刪除特定行數或關鍵字 (-r)
    if args.len() > 1 && (args[1].starts_with("-r") || args[1] == "--remove") {
        let target_expr = if args[1] == "-r" || args[1] == "--remove" {
            if args.len() < 3 {
                println!("❌ 錯誤：請提供欲刪除的行號或關鍵字。");
                return;
            }
            args[2].clone()
        } else {
            args[1][2..].to_string()
        };

        let encrypted_old = match read_note(default_file_str) {
            Ok(content) => content,
            Err(_) => {
                println!("📂 本地尚無機密筆記檔案。");
                return;
            }
        };

        let decrypted_old = match decrypt_with_gpg(&encrypted_old) {
            Ok(content) => content,
            Err(e) => {
                println!("⚠️  [解密異常] 無法解密文檔: {}", e);
                return;
            }
        };

        let mut lines: Vec<String> = decrypted_old.lines().map(|s| s.to_string()).collect();
        let total_lines = lines.len();

        if total_lines == 0 {
            println!("📂 文檔內容為空，無可刪除行。");
            return;
        }

        let is_range = target_expr.contains('-') && {
            let parts: Vec<&str> = target_expr.split('-').collect();
            parts.len() == 2
                && parts[0].parse::<usize>().is_ok()
                && parts[1].parse::<usize>().is_ok()
        };

        let single_num_opt = target_expr.parse::<usize>().ok();

        if is_range {
            let parts: Vec<&str> = target_expr.split('-').collect();
            let start = parts[0].parse::<usize>().unwrap();
            let end = parts[1].parse::<usize>().unwrap();
            let (min_k, max_k) = if start <= end {
                (start, end)
            } else {
                (end, start)
            };

            if min_k == 0 {
                println!("❌ 錯誤：倒數行號自 1 起算。");
                return;
            }

            let start_idx = if max_k >= total_lines {
                0
            } else {
                total_lines - max_k
            };

            let end_idx = if min_k > total_lines {
                0
            } else {
                total_lines - min_k
            };

            if start_idx <= end_idx && start_idx < total_lines {
                let remove_count = (end_idx - start_idx + 1).min(total_lines);
                lines.drain(start_idx..=end_idx);
                println!(
                    "✨ 已刪除倒數 {} 至 {} 行（共 {} 行）",
                    min_k, max_k, remove_count
                );
            } else {
                println!(
                    "⚠️ 指定區間超出文檔總行數（目前共 {} 行）。",
                    total_lines
                );
                return;
            }
        } else if let Some(k) = single_num_opt {
            if k == 0 {
                println!("❌ 錯誤：倒數行號自 1 起算。");
                return;
            }
            if k > total_lines {
                println!("⚠️ 文檔僅 {} 行，無法刪除倒數第 {} 行。", total_lines, k);
                return;
            }
            let target_idx = total_lines - k;
            let removed_text = lines.remove(target_idx);
            println!("✨ 已刪除倒數第 {} 行：{}", k, removed_text);
        } else {
            let keyword = &target_expr;
            let mut new_lines = Vec::new();
            let mut removed_count = 0;
            for line in lines {
                if line.contains(keyword) {
                    removed_count += 1;
                } else {
                    new_lines.push(line);
                }
            }
            if removed_count == 0 {
                println!("🔍 未檢索到包含「{}」的行。", keyword);
                return;
            }
            lines = new_lines;
            println!(
                "✨ 已刪除 {} 行包含「{}」的記錄",
                removed_count, keyword
            );
        }

        let new_content = lines.join("\n");
        let gpg_user_id = match GameConfig::get_gpg_user_id() {
            Ok(id) => id,
            Err(e) => {
                println!("❌ {}", e);
                return;
            }
        };

        match encrypt_with_gpg(new_content.as_bytes(), &gpg_user_id) {
            Ok(new_encrypted_block) => {
                if write_encrypted_note(default_file_str, &new_encrypted_block).is_ok() {
                    let _ = record_ledger_entry(
                        &format!("{}.note.gpg", current_year),
                        default_file_str,
                        &gpg_user_id,
                        "GPG_PUBLIC_KEY",
                        0,
                        1,
                        new_encrypted_block.as_bytes(),
                        "年度主機密文檔行刪除更新",
                    );
                    println!("🔒 已完成本年度主機密文檔更新存檔。");
                }
            }
            Err(e) => println!("⚠️ GPG 加密失敗: {}", e),
        }
        return;
    }

    // 🌟 偵測標準輸入是否有「管道（Pipe）」串流注入資料 (如 cat file | a)
    let mut piped_input = String::new();
    let has_pipe = if io::stdin().is_terminal() {
        false
    } else {
        use std::os::unix::io::AsRawFd;
        let fd = io::stdin().as_raw_fd();
        let mut pfd = libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        };
        let ret = unsafe { libc::poll(&mut pfd, 1, 0) };
        if ret > 0 && (pfd.revents & libc::POLLIN) != 0 {
            io::stdin().read_to_string(&mut piped_input).is_ok() && !piped_input.trim().is_empty()
        } else {
            false
        }
    };

    // ✨ 11. 無參數且無管道輸入：展示系統狀態儀表板
    if args.len() < 2 && !has_pipe {
        if !GameConfig::is_configured() && io::stdin().is_terminal() {
            println!("👋 檢測到系統尚未完成金鑰鎖定，正在啟動引導精靈...");
            run_init_wizard();
            return;
        }

        let current_key =
            GameConfig::get_gpg_user_id().unwrap_or_else(|_| "未配置".to_string());
        let current_gist = GameConfig::get_gist_id().unwrap_or_else(|_| "未配置".to_string());
        let config_path = GameConfig::get_unified_config_path();
        let secrets_dir = GameConfig::get_secrets_dir();
        let token_src = env::var("A_TOKEN_FILE")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .unwrap_or_else(|| secrets_dir.join("token.gpg").display().to_string());
        let ledger = a::ledger::load_ledger();

        println!();
        println!("Cyber-NOte  系統狀態");
        println!("  筆記目錄  {}", note_dir.display());
        println!("  設定檔    {}", config_path.display());
        println!("  憑證來源  {}", token_src);
        println!("  GPG 金鑰  {}", current_key);
        println!("  Gist ID   {}", current_gist);
        println!("  金鑰歸檔  {} 筆記錄", ledger.records.len());
        println!();
        print_usage();
        return;
    }

    // ✨ 12. 寫入新筆記（命令列參數與管道文字流）
    let new_note = if has_pipe {
        if args.len() > 1 {
            format!("{}\n{}", args[1..].join(" "), piped_input.trim_end())
        } else {
            piped_input.trim_end().to_string()
        }
    } else {
        args[1..].join(" ")
    };

    let mut existing_content = String::new();
    if let Ok(encrypted_old) = read_note(default_file_str) {
        if let Ok(decrypted_old) = decrypt_with_gpg(&encrypted_old) {
            existing_content = decrypted_old;
        } else {
            println!("⚠️  [解密異常] 無法解密舊文檔內容，終止操作以維護數據安全。");
            return;
        }
    }

    if !existing_content.is_empty() && !existing_content.ends_with('\n') {
        existing_content.push('\n');
    }
    existing_content.push_str(&new_note);

    let gpg_user_id = match GameConfig::get_gpg_user_id() {
        Ok(id) => id,
        Err(e) => {
            println!("❌ {}", e);
            return;
        }
    };

    match encrypt_with_gpg(existing_content.as_bytes(), &gpg_user_id) {
        Ok(new_encrypted_block) => {
            if write_encrypted_note(default_file_str, &new_encrypted_block).is_ok() {
                let _ = record_ledger_entry(
                    &format!("{}.note.gpg", current_year),
                    default_file_str,
                    &gpg_user_id,
                    "GPG_PUBLIC_KEY",
                    0,
                    1,
                    new_encrypted_block.as_bytes(),
                    "年度主機密文檔追加寫入",
                );
                if has_pipe {
                    println!(
                        "✨ 管道串流資料已成功以 GPG 鎖定公鑰加密追加至本地 {} 文檔！",
                        current_year
                    );
                } else {
                    println!(
                        "✨ 機密筆記已成功以 GPG 鎖定公鑰加密追加至本地 {} 文檔！",
                        current_year
                    );
                }
            }
        }
        Err(e) => println!("⚠️ GPG 鎖定公鑰加密失敗: {}", e),
    }
}

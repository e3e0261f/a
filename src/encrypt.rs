// src/encrypt.rs
// Cyber-NOte 密碼學加密核心模組
// 嚴格規範：僅限 GPG 金鑰體系，禁止任何 SSH 金鑰混用；支援多層巢狀加密與高迭代 S2K 防窮舉加固。

use std::io::Write;
use std::process::{Command, Stdio};
use std::thread;

pub const DEFAULT_S2K_COUNT: u64 = 65011712; // RFC 4880 最大標準迭代輪數 (防 GPU/字典窮舉)

/// 自動補齊 GPG_TTY（避免 NixOS 終端下 pinentry-curses 無法綁定終端而卡死）
fn apply_gpg_tty(cmd: &mut Command) {
    #[cfg(unix)]
    {
        let missing = std::env::var("GPG_TTY")
            .map(|v| v.trim().is_empty())
            .unwrap_or(true);
        if missing {
            use std::io::IsTerminal;
            use std::os::unix::io::AsRawFd;
            if std::io::stdin().is_terminal() {
                let fd = std::io::stdin().as_raw_fd();
                let ptr = unsafe { libc::ttyname(fd) };
                if !ptr.is_null() {
                    if let Ok(name) = unsafe { std::ffi::CStr::from_ptr(ptr) }.to_str() {
                        if !name.is_empty() {
                            cmd.env("GPG_TTY", name);
                        }
                    }
                }
            }
        }
    }
    #[cfg(not(unix))]
    let _ = cmd;
}

/// 透過匿名管道傳遞密碼給 GPG `--passphrase-fd`，避免密碼暴露於 /proc/<pid>/cmdline
#[cfg(unix)]
struct PassphrasePipe {
    read_fd: libc::c_int,
}

#[cfg(unix)]
impl PassphrasePipe {
    fn new(passphrase: &str) -> Result<Self, String> {
        let mut fds = [0 as libc::c_int; 2];
        if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
            return Err("無法建立 GPG 密碼安全管道".to_string());
        }
        let read_fd = fds[0];
        let write_fd = fds[1];

        // 確保子行程繼承 read_fd
        unsafe {
            libc::fcntl(read_fd, libc::F_SETFD, 0);
        }

        let mut payload = Vec::with_capacity(passphrase.len() + 1);
        payload.extend_from_slice(passphrase.as_bytes());
        payload.push(b'\n');

        let mut written: usize = 0;
        while written < payload.len() {
            let n = unsafe {
                libc::write(
                    write_fd,
                    payload[written..].as_ptr() as *const libc::c_void,
                    payload.len() - written,
                )
            };
            if n <= 0 {
                unsafe {
                    libc::close(write_fd);
                    libc::close(read_fd);
                }
                return Err("寫入 GPG 密碼安全管道失敗".to_string());
            }
            written += n as usize;
        }

        unsafe {
            libc::close(write_fd);
        }
        Ok(Self { read_fd })
    }

    fn fd(&self) -> libc::c_int {
        self.read_fd
    }
}

#[cfg(unix)]
impl Drop for PassphrasePipe {
    fn drop(&mut self) {
        unsafe {
            libc::close(self.read_fd);
        }
    }
}

// 安全合規檢查：嚴格拒絕 SSH 金鑰
pub fn validate_gpg_key_not_ssh(key_str: &str) -> Result<(), String> {
    let lower = key_str.trim().to_lowercase();
    if lower.starts_with("ssh-")
        || lower.starts_with("ecdsa-")
        || lower.contains("id_rsa")
        || lower.contains("id_ed25519")
        || lower.contains("id_ecdsa")
        || lower.contains(".ssh/")
        || lower.contains("begin openssh")
        || lower.contains("begin rsa private key")
    {
        return Err("安全合規違規：系統嚴格鎖定 GPG 金鑰，禁止使用 SSH 金鑰！".to_string());
    }
    Ok(())
}

// 正規化 GPG 金鑰標識：剝離演算法前綴（如 rsa3072/D7C2DF9FA0283056）與指紋內部空白
pub fn normalize_gpg_key_id(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }

    if let Some((prefix, rest)) = trimmed.split_once('/') {
        let rest_no_bang = rest.strip_suffix('!').unwrap_or(rest);
        let prefix_valid = !prefix.is_empty()
            && prefix
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
        let rest_is_hex_id =
            rest_no_bang.len() >= 8 && rest_no_bang.chars().all(|c| c.is_ascii_hexdigit());
        if prefix_valid && rest_is_hex_id {
            return rest.to_string();
        }
    }

    let compact: String = trimmed.chars().filter(|c| !c.is_whitespace()).collect();
    let compact_no_bang = compact.strip_suffix('!').unwrap_or(&compact);
    if compact_no_bang.len() >= 16 && compact_no_bang.chars().all(|c| c.is_ascii_hexdigit()) {
        return compact;
    }

    trimmed.to_string()
}

// 驗證指定 GPG 金鑰是否存在可用公鑰於本地 keyring
pub fn verify_gpg_public_key(gpg_user_id: &str) -> Result<(), String> {
    let clean_id = normalize_gpg_key_id(gpg_user_id);
    validate_gpg_key_not_ssh(&clean_id)?;
    let mut cmd = Command::new("gpg");
    apply_gpg_tty(&mut cmd);
    let output = cmd
        .arg("--batch")
        .arg("--list-keys")
        .arg("--with-colons")
        .arg(&clean_id)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| format!("無法調用 GPG 核心: {}", e))?;

    if output.status.success() {
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let msg = stderr
            .lines()
            .next()
            .unwrap_or("找不到對應的 GPG 公鑰")
            .trim();
        Err(format!("找不到公鑰 [{}]: {}", clean_id, msg))
    }
}

// 調用本地 GPG 鎖定公鑰進行加密（並發線程寫入，防 64KB 管道死鎖）
pub fn encrypt_with_gpg(data: &[u8], gpg_user_id: &str) -> Result<String, String> {
    let clean_id = normalize_gpg_key_id(gpg_user_id);
    validate_gpg_key_not_ssh(&clean_id)?;

    let mut cmd = Command::new("gpg");
    apply_gpg_tty(&mut cmd);
    let mut child = cmd
        .arg("--batch")
        .arg("--yes")
        .arg("--trust-model")
        .arg("always")
        .arg("--encrypt")
        .arg("--recipient")
        .arg(&clean_id)
        .arg("--armor")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("無法調用 GPG 核心: {}", e))?;

    if let Some(mut stdin) = child.stdin.take() {
        let payload = data.to_vec();
        thread::spawn(move || {
            let _ = stdin.write_all(&payload);
        });
    }

    let output = child.wait_with_output().map_err(|e| e.to_string())?;
    if output.status.success() {
        String::from_utf8(output.stdout).map_err(|e| format!("編碼轉換錯誤: {}", e))
    } else {
        Err(String::from_utf8_lossy(&output.stderr).to_string())
    }
}

// 高迭代次數對稱加密（無金鑰 / 密碼模式，使用 --passphrase-fd 安全傳遞密碼）
pub fn encrypt_symmetric_s2k(
    data: &[u8],
    passphrase: &str,
    s2k_count: u64,
) -> Result<String, String> {
    if passphrase.is_empty() {
        return Err("對稱加密密碼不得為空。".to_string());
    }

    let iterations = if s2k_count == 0 {
        DEFAULT_S2K_COUNT
    } else {
        s2k_count
    };

    let mut cmd = Command::new("gpg");
    apply_gpg_tty(&mut cmd);
    cmd.arg("--batch")
        .arg("--yes")
        .arg("--symmetric")
        .arg("--cipher-algo")
        .arg("AES256")
        .arg("--s2k-mode")
        .arg("3")
        .arg("--s2k-digest-algo")
        .arg("SHA512")
        .arg("--s2k-count")
        .arg(iterations.to_string())
        .arg("--armor");

    #[cfg(unix)]
    let pass_pipe = {
        let p = PassphrasePipe::new(passphrase)?;
        cmd.arg("--pinentry-mode")
            .arg("loopback")
            .arg("--passphrase-fd")
            .arg(p.fd().to_string());
        p
    };

    #[cfg(not(unix))]
    cmd.arg("--passphrase").arg(passphrase);

    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("無法調用 GPG 對稱加密: {}", e))?;

    #[cfg(unix)]
    drop(pass_pipe);

    if let Some(mut stdin) = child.stdin.take() {
        let payload = data.to_vec();
        thread::spawn(move || {
            let _ = stdin.write_all(&payload);
        });
    }

    let output = child.wait_with_output().map_err(|e| e.to_string())?;
    if output.status.success() {
        String::from_utf8(output.stdout).map_err(|e| format!("編碼轉換錯誤: {}", e))
    } else {
        Err(String::from_utf8_lossy(&output.stderr).to_string())
    }
}

// 調用本地 GPG 進行二進位位元組解密（密碼透過安全管道傳遞，不寫入 argv）
pub fn decrypt_bytes_with_gpg(
    encrypted_text: &str,
    passphrase_opt: Option<&str>,
) -> Result<Vec<u8>, String> {
    let mut cmd = Command::new("gpg");
    apply_gpg_tty(&mut cmd);
    cmd.arg("--batch").arg("--yes");

    #[cfg(unix)]
    let pass_pipe = if let Some(pass) = passphrase_opt {
        let p = PassphrasePipe::new(pass)?;
        cmd.arg("--pinentry-mode")
            .arg("loopback")
            .arg("--passphrase-fd")
            .arg(p.fd().to_string());
        Some(p)
    } else {
        None
    };

    #[cfg(not(unix))]
    if let Some(pass) = passphrase_opt {
        cmd.arg("--passphrase").arg(pass);
    }

    let mut child = cmd
        .arg("--decrypt")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("無法調用 GPG 解密核心: {}", e))?;

    #[cfg(unix)]
    drop(pass_pipe);

    if let Some(mut stdin) = child.stdin.take() {
        let payload = encrypted_text.as_bytes().to_vec();
        thread::spawn(move || {
            let _ = stdin.write_all(&payload);
        });
    }

    let output = child.wait_with_output().map_err(|e| e.to_string())?;
    if output.status.success() {
        Ok(output.stdout)
    } else {
        Err(String::from_utf8_lossy(&output.stderr).to_string())
    }
}

// 調用本地 GPG 進行純文字解密
pub fn decrypt_with_gpg(encrypted_text: &str) -> Result<String, String> {
    let bytes = decrypt_bytes_with_gpg(encrypted_text, None)?;
    String::from_utf8(bytes).map_err(|e| format!("編碼轉換錯誤: {}", e))
}

// 偵測檔案已封裝的 .gpg 層級深度
pub fn calculate_gpg_layer(filename: &str) -> u32 {
    let mut count = 0;
    let mut current = filename;
    while current.ends_with(".gpg") || current.ends_with(".asc") {
        count += 1;
        current = &current[..current.len() - 4];
    }
    count
}

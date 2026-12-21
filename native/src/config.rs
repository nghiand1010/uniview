//! Configuration: machine ID (persisted across launches), signaling server address.

use std::path::PathBuf;

/// File on GitHub holding the current server address (updated automatically by start-server.ps1).
pub const SERVER_LIST_URL: &str = "https://raw.githubusercontent.com/nghiand1010/uniview/main/server.json";
pub const FALLBACK_SERVER: &str = "wss://uniview.uniview-worker.workers.dev";

fn dir() -> Option<PathBuf> {
    let d = match std::env::var_os("UNIVIEW_HOME") {
        Some(p) => PathBuf::from(p),
        None => dirs::config_dir()?.join("Uniview"),
    };
    std::fs::create_dir_all(&d).ok()?;
    Some(d)
}

/// A file in the settings folder.
pub fn file(name: &str) -> Option<PathBuf> {
    Some(dir()?.join(name))
}

fn read(name: &str) -> Option<String> {
    let s = std::fs::read_to_string(dir()?.join(name)).ok()?;
    let s = s.trim().to_string();
    (!s.is_empty()).then_some(s)
}

fn write(name: &str, value: &str) {
    if let Some(d) = dir() {
        let p = d.join(name);
        if value.is_empty() {
            let _ = std::fs::remove_file(p);
        } else {
            let _ = std::fs::write(p, value);
        }
    }
}

pub fn load_id() -> Option<String> {
    read("id").filter(|s| s.len() == 9 && s.chars().all(|c| c.is_ascii_digit()))
}

pub fn save_id(id: &str) {
    write("id", id);
}

/// Secret proving that this machine owns its ID. Created on first use.
/// None if it cannot be saved: reserving an ID with a key that is lost on exit would lock us out of it.
pub fn load_or_create_key() -> Option<String> {
    let valid = |s: &String| s.len() == 64 && s.chars().all(|c| c.is_ascii_hexdigit());
    if let Some(k) = read("key").filter(valid) {
        return Some(k);
    }
    let bytes: [u8; 32] = rand::random();
    let key: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    let path = dir()?.join("key");
    write_private(&path, &key).ok()?;
    read("key").filter(valid)
}

/// Write a file that only the current user can read (on Windows the profile folder already ensures that).
fn write_private(path: &std::path::Path, value: &str) -> std::io::Result<()> {
    use std::io::Write;
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    o.open(path)?.write_all(value.as_bytes())
}

/// Yes/no setting; `default` until the user changes it.
pub fn load_flag(name: &str, default: bool) -> bool {
    read(name).map_or(default, |v| v == "1")
}

pub fn save_flag(name: &str, on: bool) {
    write(name, if on { "1" } else { "0" });
}

pub fn new_password() -> String {
    use rand::Rng;
    const CHARS: &[u8] = b"abcdefghjkmnpqrstuvwxyz23456789";
    let mut rng = rand::thread_rng();
    (0..6).map(|_| CHARS[rng.gen_range(0..CHARS.len())] as char).collect()
}

/// Server entered manually by the user (override); empty = automatic.
pub fn load_server_override() -> String {
    std::env::var("UNIVIEW_SERVER").ok().or_else(|| read("server")).unwrap_or_default()
}

pub fn save_server_override(url: &str) {
    write("server", url.trim());
}

/// Resolve the server address: override first, then server.json on GitHub, finally the default.
pub fn resolve_server() -> String {
    let o = load_server_override();
    if !o.is_empty() {
        return o;
    }
    let url = format!("{}?t={}", SERVER_LIST_URL, now_secs());
    let fetched = ureq::get(&url)
        .timeout(std::time::Duration::from_secs(6))
        .call()
        .ok()
        .and_then(|r| r.into_string().ok())
        .and_then(|t| serde_json::from_str::<serde_json::Value>(t.trim_start_matches('\u{feff}')).ok())
        .and_then(|v| v.get("server")?.as_str().map(str::to_string))
        .filter(|s| s.starts_with("ws://") || s.starts_with("wss://"));
    if let Some(s) = fetched {
        write("last_server", &s);
        return s;
    }
    read("last_server").unwrap_or_else(|| FALLBACK_SERVER.to_string())
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Saved UI language code ("en", "vi", ...), if the user picked one.
pub fn load_lang() -> Option<String> {
    read("lang")
}

pub fn save_lang(code: &str) {
    write("lang", code);
}

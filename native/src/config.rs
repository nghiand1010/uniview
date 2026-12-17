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

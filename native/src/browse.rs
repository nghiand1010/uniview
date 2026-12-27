//! Folders for the two-pane file browser: of this computer, for its user and for the other side if allowed (files.rs).

use serde::{Deserialize, Serialize};
use std::path::{Component, Path, PathBuf};

/// Entries shown of one folder
pub const MAX_ENTRIES: usize = 5000;

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct Entry {
    pub name: String,
    pub dir: bool,
    pub size: u64,
    /// Full path, only in the list of places
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

/// A folder as shown in one of the panes
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Folder {
    /// Empty = the list of places: drives and the user's usual folders
    pub path: String,
    pub parent: Option<String>,
    pub separator: String,
    pub entries: Vec<Entry>,
    /// There are more than `MAX_ENTRIES`
    pub more: bool,
    pub error: Option<String>,
    pub loading: bool,
}

impl Folder {
    pub fn path_of(&self, e: &Entry) -> String {
        match &e.path {
            Some(p) => p.clone(),
            None if self.path.ends_with(&self.separator) => format!("{}{}", self.path, e.name),
            None => format!("{}{}{}", self.path, self.separator, e.name),
        }
    }
}

/// An absolute path on a disk of this computer. Network paths (\\server\share) are refused: just looking at one makes
/// Windows log in to that server, which could belong to an attacker. So are devices (\\.\pipe\...).
pub fn check(path: &str) -> std::io::Result<PathBuf> {
    let path = Path::new(path);
    let local = match path.components().next() {
        #[cfg(windows)]
        Some(Component::Prefix(p)) => matches!(p.kind(), std::path::Prefix::Disk(_)),
        Some(Component::RootDir) => cfg!(unix),
        _ => false,
    };
    if !local || !path.is_absolute() {
        return Err(std::io::Error::from(std::io::ErrorKind::InvalidInput));
    }
    Ok(path.to_path_buf())
}

/// Read a folder; an empty path stands for the list of places.
pub fn read(path: &str) -> Folder {
    let mut folder = Folder { path: path.into(), separator: std::path::MAIN_SEPARATOR.into(), ..Default::default() };
    if path.is_empty() {
        folder.entries = places();
        return folder;
    }
    // Also after an error there has to be a way back
    folder.parent = Some(Path::new(path).parent().and_then(Path::to_str).unwrap_or("").into());
    match check(path).and_then(std::fs::read_dir) {
        Ok(list) => {
            // Names that are not valid Unicode cannot be passed on
            folder.entries = list.flatten().filter_map(|e| entry(&e)).take(MAX_ENTRIES + 1).collect();
            folder.more = folder.entries.len() > MAX_ENTRIES;
            folder.entries.truncate(MAX_ENTRIES);
            folder.entries.sort_by_cached_key(|e| (!e.dir, e.name.to_lowercase()));
        }
        Err(e) => folder.error = Some(e.to_string()),
    }
    folder
}

fn entry(e: &std::fs::DirEntry) -> Option<Entry> {
    let name = e.file_name().to_str()?.to_string();
    let mut meta = e.metadata().ok()?;
    if meta.is_symlink() {
        // One that leads nowhere, or to another computer, is of no use here
        let target = std::fs::canonicalize(e.path()).ok()?;
        check(target.to_str()?.trim_start_matches(r"\\?\")).ok()?;
        meta = std::fs::metadata(target).ok()?;
    }
    // No devices, pipes and so on
    (meta.is_dir() || meta.is_file()).then(|| Entry { name, dir: meta.is_dir(), size: if meta.is_dir() { 0 } else { meta.len() }, path: None })
}

fn places() -> Vec<Entry> {
    let place = |name: String, path: String| Entry { name, dir: true, size: 0, path: Some(path) };
    let user = [dirs::desktop_dir(), dirs::download_dir(), dirs::document_dir(), dirs::picture_dir(), dirs::home_dir()];
    let mut list: Vec<Entry> = user
        .into_iter()
        .flatten()
        .filter_map(|p| Some(place(p.file_name()?.to_str()?.into(), check(p.to_str()?).ok()?.to_str()?.into())))
        .collect();
    #[cfg(windows)]
    {
        let drives = unsafe { windows_sys::Win32::Storage::FileSystem::GetLogicalDrives() };
        let letters = (0..26u8).filter(|i| drives >> i & 1 == 1).map(|i| format!("{}:\\", (b'A' + i) as char));
        list.extend(letters.map(|d| place(d.clone(), d)));
    }
    #[cfg(not(windows))]
    list.extend(["/", "/Volumes", "/media", "/mnt"].into_iter().filter(|p| Path::new(p).is_dir()).map(|p| place(p.into(), p.into())));
    list
}

/// Text from the other computer, without characters that could disguise it
pub fn visible(name: &str) -> String {
    let hidden = |c: char| c.is_control() || matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}');
    name.chars().map(|c| if hidden(c) { '\u{fffd}' } else { c }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_local_absolute_paths() {
        for bad in ["", ".", "x", "..\\x", "\\\\evil\\share", "//evil/share", "\\\\?\\UNC\\evil\\share", "\\\\.\\pipe\\x", "\\\\?\\C:\\", "C:", "C:x"] {
            if cfg!(unix) && bad.starts_with('/') {
                continue; // the same as /evil/share there
            }
            assert!(check(bad).is_err(), "{bad}");
        }
        assert!(check(if cfg!(windows) { "C:\\Windows" } else { "/usr" }).is_ok());
        assert_eq!(cfg!(windows), check("/usr").is_err());
    }

    #[test]
    fn folders_are_read() {
        let dir = std::env::temp_dir().join(format!("uniview-browse-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("Zoo")).unwrap();
        std::fs::write(dir.join("b.txt"), "12345").unwrap();
        std::fs::write(dir.join("Ảnh.png"), "").unwrap();
        let f = read(dir.to_str().unwrap());
        assert_eq!(f.entries.iter().map(|e| (e.name.as_str(), e.dir, e.size)).collect::<Vec<_>>(), [("Zoo", true, 0), ("b.txt", false, 5), ("Ảnh.png", false, 0)]);
        assert_eq!(f.path_of(&f.entries[1]), dir.join("b.txt").to_str().unwrap());
        assert_eq!(read(f.parent.as_ref().unwrap()).path_of(&Entry { name: dir.file_name().unwrap().to_str().unwrap().into(), ..Default::default() }), f.path);
        let gone = read(dir.join("nothing").to_str().unwrap());
        assert!(gone.error.is_some() && gone.parent.as_deref() == dir.to_str());
        std::fs::remove_dir_all(&dir).unwrap();
        // The way up ends at the places, which lead back
        let places = read("");
        assert!(places.parent.is_none() && !places.entries.is_empty());
        let mut top = f;
        while !top.path.is_empty() {
            top = read(top.parent.as_ref().unwrap());
        }
        assert_eq!(top, places);
    }
}

//! Settings and past speed checks, kept in two small files.
use crate::bench::Speeds;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::path::{Path, PathBuf};

/// Checks remembered for one disk.
const KEEP: usize = 20;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Percent, 30..=100.
    pub opacity: u8,
    pub texture: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self { opacity: 85, texture: true }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Record {
    /// `Disk::key`.
    pub disk: String,
    pub when: String,
    pub letter: char,
    #[serde(flatten)]
    pub speeds: Speeds,
}

/// A `data` folder next to the exe makes the program portable.
pub fn data_dir() -> Option<PathBuf> {
    let near = std::env::current_exe().ok()?.parent()?.join("data");
    if near.is_dir() { Some(near) } else { Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join(r"HLRN\disk")) }
}

fn load<T: DeserializeOwned + Default>(file: &Path) -> T {
    std::fs::read(file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn save(dir: &Path, name: &str, what: &impl Serialize) {
    if let Ok(b) = serde_json::to_vec_pretty(what) {
        let _ = std::fs::create_dir_all(dir);
        // Through a second file, so that a crash does not leave half of it.
        let next = dir.join(format!("{name}.new"));
        if std::fs::write(&next, b).is_ok() {
            let _ = std::fs::rename(next, dir.join(name));
        }
    }
}

impl Settings {
    pub fn load(dir: &Path) -> Self {
        let s: Self = load(&dir.join("settings.json"));
        Self { opacity: s.opacity.clamp(30, 100), ..s }
    }

    pub fn save(&self, dir: &Path) {
        save(dir, "settings.json", self);
    }
}

pub fn history(dir: &Path) -> Vec<Record> {
    load(&dir.join("history.json"))
}

pub fn save_history(dir: &Path, list: &[Record]) {
    save(dir, "history.json", &list);
}

/// The newest goes last; the oldest ones of the same disk are dropped.
pub fn add(list: &mut Vec<Record>, r: Record) {
    let mut extra = (list.iter().filter(|x| x.disk == r.disk).count() + 1).saturating_sub(KEEP);
    list.retain(|x| x.disk != r.disk || extra == 0 || { extra -= 1; false });
    list.push(r);
}

pub fn now() -> String {
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    format!("{:02}.{:02}.{} {:02}:{:02}", t.wDay, t.wMonth, t.wYear, t.wHour, t.wMinute)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(disk: &str, n: usize) -> Record {
        Record { disk: disk.into(), when: n.to_string(), letter: 'C', speeds: Speeds { seq_read: 1.5, ..Default::default() } }
    }

    #[test]
    fn files() {
        let dir = std::env::temp_dir().join(format!("hlrn-disk-store-{}", std::process::id()));
        assert_eq!((Settings::load(&dir), history(&dir)), (Settings::default(), vec![]));
        let s = Settings { opacity: 50, texture: false };
        s.save(&dir);
        save_history(&dir, &[rec("a", 1)]);
        assert_eq!((Settings::load(&dir), history(&dir)), (s, vec![rec("a", 1)]));
        std::fs::write(dir.join("settings.json"), r#"{"opacity": 1}"#).unwrap();
        std::fs::write(dir.join("history.json"), "junk").unwrap();
        assert_eq!((Settings::load(&dir).opacity, history(&dir).len()), (30, 0));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn old_checks_are_dropped() {
        let mut l = vec![rec("b", 0)];
        for n in 0..KEEP + 5 {
            add(&mut l, rec("a", n));
        }
        assert_eq!((l.len(), l[0].disk.as_str(), l[1].when.as_str()), (KEEP + 1, "b", "5"));
    }
}

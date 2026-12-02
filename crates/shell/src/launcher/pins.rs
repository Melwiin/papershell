//! What's pinned to the bar at the bottom of the launcher.
//!
//! Only identities are stored ("app:…", "file:…", "cmd:…", "web:…"); what they
//! look like and do is looked up each time, so a pinned Mute says Unmute when
//! it should. Things that aren't there (an unmounted drive, an uninstalled app)
//! are skipped, not forgotten.

use std::path::{Path, PathBuf};

use crate::util::home;

/// One for each of Alt+1 … Alt+9, Alt+0.
pub const MAX: usize = 10;

#[derive(Debug, Default, PartialEq)]
pub struct Pins {
    keys: Vec<String>,
}

fn path() -> PathBuf {
    std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".local/state"))
        .join("papershell/pins.json")
}

/// Can this kind of thing be pinned? Windows and calculations go away.
pub fn pinnable(key: &str) -> bool {
    ["app:", "file:", "cmd:", "web:"].iter().any(|p| key.strip_prefix(p).is_some_and(|rest| !rest.is_empty()))
}

impl Pins {
    pub fn load() -> Self {
        Self::read(&path())
    }

    fn read(p: &Path) -> Self {
        let keys: Vec<String> =
            std::fs::read_to_string(p).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
        let mut pins = Pins::default();
        for k in keys {
            if pinnable(&k) && !pins.has(&k) {
                pins.keys.push(k);
            }
        }
        pins
    }

    pub fn save(&self) {
        if let Err(e) = self.write(&path()) {
            eprintln!("papershell: saving pins: {e}");
        }
    }

    fn write(&self, p: &Path) -> std::io::Result<()> {
        if let Some(dir) = p.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = p.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_string_pretty(&self.keys)?)?;
        std::fs::rename(tmp, p)
    }

    pub fn keys(&self) -> &[String] {
        &self.keys
    }

    pub fn has(&self, key: &str) -> bool {
        self.keys.iter().any(|k| k == key)
    }

    pub fn remove(&mut self, key: &str) {
        self.keys.retain(|k| k != key);
    }

    /// False if it can't be pinned or the bar, showing `shown` pins, is full.
    pub fn add(&mut self, key: &str, shown: usize) -> bool {
        if !pinnable(key) || self.has(key) || shown >= MAX {
            return false;
        }
        self.keys.push(key.to_owned());
        true
    }

    /// Move `shown[from]` to the place of `shown[to]`. `shown` are the pins on
    /// screen; hidden ones in between keep their neighbours.
    pub fn reorder(&mut self, shown: &[String], from: usize, to: usize) {
        if from == to || from >= shown.len() || to >= shown.len() {
            return;
        }
        let moving = shown[from].clone();
        self.remove(&moving);
        let Some(at) = self.keys.iter().position(|k| *k == shown[to]) else {
            self.keys.push(moving);
            return;
        };
        self.keys.insert(if to > from { at + 1 } else { at }, moving);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pins(keys: &[&str]) -> Pins {
        Pins { keys: keys.iter().map(|s| s.to_string()).collect() }
    }
    fn names(k: &[&str]) -> Vec<String> {
        k.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn what_can_be_pinned() {
        for k in ["app:zen.desktop", "file:/home/a b.md", "cmd:mute", "web:g"] {
            assert!(pinnable(k), "{k}");
        }
        for k in ["win:kitty", "calc", "app:", "", "file"] {
            assert!(!pinnable(k), "{k}");
        }
    }

    #[test]
    fn add_and_remove() {
        let mut p = Pins::default();
        assert!(p.add("app:a", 0));
        assert!(!p.add("app:a", 1), "twice");
        assert!(!p.add("win:x", 1));
        assert!(!p.add("app:b", MAX), "full");
        p.remove("app:a");
        assert_eq!(p, Pins::default());
    }

    #[test]
    fn reordering() {
        let shown = names(&["app:a", "app:b", "app:c"]);
        for (from, to, want) in [
            (0, 2, ["app:b", "app:c", "app:a"]),
            (2, 0, ["app:c", "app:a", "app:b"]),
            (0, 1, ["app:b", "app:a", "app:c"]),
            (1, 1, ["app:a", "app:b", "app:c"]),
            (0, 9, ["app:a", "app:b", "app:c"]),
        ] {
            let mut p = pins(&["app:a", "app:b", "app:c"]);
            p.reorder(&shown, from, to);
            assert_eq!(p, pins(&want), "{from}→{to}");
        }
    }

    #[test]
    fn hidden_pins_survive_reordering() {
        let mut p = pins(&["app:a", "file:/gone", "app:b", "app:c"]);
        p.reorder(&names(&["app:a", "app:b", "app:c"]), 2, 0);
        assert_eq!(p, pins(&["app:c", "app:a", "file:/gone", "app:b"]));
    }

    #[test]
    fn the_file_round_trips_and_tolerates_rubbish() {
        let f = std::env::temp_dir().join(format!("ps-pins-{}.json", std::process::id()));
        let p = pins(&["cmd:mute", "file:/ä \"b\".md"]);
        p.write(&f).unwrap();
        assert_eq!(Pins::read(&f), p);
        std::fs::write(&f, r#"["app:a","app:a","win:x","calc"]"#).unwrap();
        assert_eq!(Pins::read(&f), pins(&["app:a"]));
        std::fs::write(&f, "{").unwrap();
        assert_eq!(Pins::read(&f), Pins::default());
        let _ = std::fs::remove_file(f);
    }
}

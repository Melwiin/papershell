//! Which drives are mounted at startup, and how that went. The list belongs to root
//! and is changed by `papershell-drives set`; everybody can read both files.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct List {
    #[serde(default, rename = "drive")]
    pub drives: Vec<Entry>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub uuid: String,
    /// Only for people.
    #[serde(default)]
    pub name: String,
    /// Whose it is while it's mounted.
    pub user: String,
    #[serde(default)]
    pub read_only: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Want {
    Off,
    ReadOnly,
    On,
}

impl Want {
    pub fn parse(s: &str) -> Option<Want> {
        Some(match s {
            "off" => Want::Off,
            "ro" => Want::ReadOnly,
            "rw" => Want::On,
            _ => return None,
        })
    }
    pub fn word(self) -> &'static str {
        match self {
            Want::Off => "off",
            Want::ReadOnly => "ro",
            Want::On => "rw",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Result {
    Mounted,
    /// Mounted to read only, although more was wanted: see why.
    ReadOnly,
    Failed,
    /// The drive isn't there.
    Missing,
    /// It took too long and was left alone.
    Late,
}

/// What's wrong with a file system.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Trouble {
    /// Windows wants it checked; nothing else is known to be wrong.
    Marked,
    /// Not shut down cleanly: the last changes may be missing.
    Unclean,
    Damaged,
    /// Windows is hibernated: nothing may be written, repairing included.
    Hibernated,
}

impl Trouble {
    pub fn repairable(self) -> bool {
        self != Trouble::Hibernated
    }

    /// What to know before repairing.
    pub fn warning(self, fs: &str) -> &'static str {
        match (self, fs) {
            (Trouble::Marked, _) => {
                "Windows marked it for a check, but its journal is in order. The repair looks for simple damage and clears the mark. A thorough check is only possible in Windows (chkdsk with /f)."
            }
            (_, "ntfs") => {
                "It wasn't shut down cleanly or is damaged. The repair fixes simple damage and discards unfinished changes, so the last files written may be lost. Safer: start Windows and run chkdsk with /f there. Copy what matters first."
            }
            _ => "The repair only does what can be put right without a doubt. Copy what matters first.",
        }
    }
}

/// What repairs a file system: program, and the package it's in.
pub fn tool(fs: &str) -> Option<(&'static str, &'static str)> {
    Some(match fs {
        "ntfs" => ("ntfsfix", "ntfsprogs"),
        "ext2" | "ext3" | "ext4" => ("e2fsck", "e2fsprogs"),
        "vfat" => ("fsck.fat", "dosfstools"),
        "exfat" => ("fsck.exfat", "exfatprogs"),
        _ => return None,
    })
}

/// The package that's missing to repair this, if one is.
pub fn missing(fs: &str) -> Option<&'static str> {
    let (program, package) = tool(fs)?;
    (!path("PAPERSHELL_TOOLS", "/usr/bin").join(program).exists()).then_some(package)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Outcome {
    pub uuid: String,
    pub name: String,
    pub result: Result,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub why: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trouble: Option<Trouble>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Report {
    pub drives: Vec<Outcome>,
}

fn path(var: &str, usual: &str) -> PathBuf {
    std::env::var_os(var).map(PathBuf::from).unwrap_or_else(|| usual.into())
}

/// What the helper uses, whatever the environment says.
pub const LIST: &str = "/etc/papershell/drives.toml";
pub const REPORT: &str = "/run/papershell/drives.json";

/// (The variables are for tests.)
pub fn list_path() -> PathBuf {
    path("PAPERSHELL_DRIVES_LIST", LIST)
}
pub fn report_path() -> PathBuf {
    path("PAPERSHELL_DRIVES_REPORT", REPORT)
}
pub fn helper_path() -> PathBuf {
    path("PAPERSHELL_DRIVES", "/usr/local/lib/papershell/papershell-drives")
}

impl List {
    /// Without a file: nothing. With a broken one: what's wrong.
    pub fn load(p: &Path) -> std::result::Result<List, String> {
        match std::fs::read_to_string(p) {
            Ok(s) => toml::from_str(&s).map_err(|e| format!("{}: {e}", p.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(List::default()),
            Err(e) => Err(format!("{}: {e}", p.display())),
        }
    }

    pub fn want(&self, uuid: &str) -> Want {
        match self.drives.iter().find(|d| d.uuid == uuid) {
            None => Want::Off,
            Some(d) if d.read_only => Want::ReadOnly,
            Some(_) => Want::On,
        }
    }

    pub fn set(&mut self, uuid: &str, name: &str, user: &str, want: Want) {
        self.drives.retain(|d| d.uuid != uuid);
        if want != Want::Off {
            self.drives.push(Entry {
                uuid: uuid.into(),
                name: name.into(),
                user: user.into(),
                read_only: want == Want::ReadOnly,
            });
        }
    }

    pub fn text(&self) -> String {
        let body = toml::to_string(self).unwrap_or_default();
        format!("# Drives papershell mounts at startup. Change it in Settings → Storage.\n\n{body}")
    }
}

impl Report {
    pub fn load(p: &Path) -> Report {
        std::fs::read_to_string(p).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
    }

    pub fn of(&self, uuid: &str) -> Option<&Outcome> {
        self.drives.iter().find(|d| d.uuid == uuid)
    }

    pub fn put(&mut self, o: Outcome) {
        self.drives.retain(|d| d.uuid != o.uuid);
        self.drives.push(o);
    }
}

/// "68FC5E47FC5E0FC0", "b2b0e573-fe0c-…", "1A2B-3C4D": nothing else gets into the list.
pub fn uuid_ok(s: &str) -> bool {
    (4..=64).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// A name as people see it, on one line.
pub fn tidy(name: &str) -> String {
    name.chars().filter(|c| !c.is_control()).take(64).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists() {
        let mut l = List::default();
        l.set("AAAA-1111", "Data \"x\"", "me", Want::On);
        l.set("BBBB", "Win", "me", Want::ReadOnly);
        l.set("AAAA-1111", "Data", "me", Want::ReadOnly);
        let again: List = toml::from_str(&l.text()).unwrap();
        assert_eq!(again, l);
        assert_eq!([l.want("AAAA-1111"), l.want("BBBB"), l.want("C")], [Want::ReadOnly, Want::ReadOnly, Want::Off]);
        l.set("AAAA-1111", "", "", Want::Off);
        assert_eq!(l.drives.len(), 1);
        assert_eq!(toml::from_str::<List>("").unwrap(), List::default());
        assert!(toml::from_str::<List>("[[drive]]\nname = 1").is_err());
        for w in [Want::Off, Want::ReadOnly, Want::On] {
            assert_eq!(Want::parse(w.word()), Some(w));
        }
    }

    #[test]
    fn reports() {
        let o = Outcome {
            uuid: "A".into(),
            name: "Data".into(),
            result: Result::ReadOnly,
            why: "It wasn't shut down cleanly.".into(),
            at: "/x".into(),
            trouble: Some(Trouble::Marked),
        };
        let mut r = Report::default();
        r.put(Outcome { result: Result::Failed, ..o.clone() });
        r.put(o.clone());
        let again: Report = serde_json::from_str(&serde_json::to_string(&r).unwrap()).unwrap();
        assert_eq!((again.of("A"), again.drives.len()), (Some(&o), 1));
        assert!(serde_json::to_string(&r).unwrap().contains("read-only"));
        // From an older helper.
        let old = r#"{"drives":[{"uuid":"A","name":"x","result":"failed","hibernated":true,"damaged":false}]}"#;
        assert_eq!(serde_json::from_str::<Report>(old).unwrap().drives[0].trouble, None);
        assert!(Trouble::Marked.repairable() && !Trouble::Hibernated.repairable());
    }

    #[test]
    fn names() {
        assert!(uuid_ok("68FC5E47FC5E0FC0") && uuid_ok("1A2B-3C4D"));
        assert!(!uuid_ok("") && !uuid_ok("../etc") && !uuid_ok("a b") && !uuid_ok(&"x".repeat(65)) && !uuid_ok("ünï"));
        assert_eq!(tidy("My\nDisk\u{7}"), "MyDisk");
    }
}

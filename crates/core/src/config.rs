//! User configuration: ~/.config/papershell/config.toml
//!
//! Written with commented defaults on first start. Saved changes are applied live.

use serde::Deserialize;
use std::path::PathBuf;

use crate::util::home;

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Config {
    pub workspaces: Workspaces,
    pub audio: Audio,
    pub power: Power,
    pub wallpaper: Wallpaper,
    pub launcher: Launcher,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Workspaces {
    /// Workspaces on each monitor.
    pub per_monitor: usize,
    /// Label for workspace 1, 2, 3, ...
    pub labels: Vec<String>,
    /// true: every monitor counts from 1. false: numbering continues across monitors.
    pub restart_per_monitor: bool,
    /// Monitor order, left to right. Empty = bspwm's order.
    pub monitors: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Audio {
    /// Volume change per scroll tick, in percent.
    pub step: u32,
    /// Upper limit when scrolling / dragging (100 = no boost).
    pub max_volume: u32,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Wallpaper {
    /// Folder with wallpapers (a leading ~/ is expanded).
    pub dir: String,
    /// Where the picker appears on the active monitor: "top", "center" or "bottom".
    pub position: String,
    /// Show each picture on the desktop while browsing (Esc reverts).
    pub live_preview: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Launcher {
    /// Web search shortcuts: type "<key> <words>". The first one is the default
    /// for "search the web for …".
    pub web: Vec<WebSearch>,
    /// Folder names the file search skips (hidden folders are always skipped).
    pub file_ignore: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct WebSearch {
    pub key: String,
    pub name: String,
    /// `{}` is replaced with the search words.
    pub url: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Power {
    /// "themed" = i3lock-color styled as Paper/Ink. Anything else is run as a shell command.
    pub lock: String,
    pub suspend: String,
    pub logout: String,
    pub reboot: String,
    pub shutdown: String,
    /// Lock the screen before suspending.
    pub lock_on_suspend: bool,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            workspaces: Workspaces::default(),
            audio: Audio::default(),
            power: Power::default(),
            wallpaper: Wallpaper::default(),
            launcher: Launcher::default(),
        }
    }
}

impl Default for Workspaces {
    fn default() -> Self {
        Workspaces {
            per_monitor: 3,
            labels: ["一", "二", "三", "四", "五", "六", "七", "八", "九", "十"]
                .map(String::from)
                .to_vec(),
            restart_per_monitor: true,
            monitors: Vec::new(),
        }
    }
}

impl Default for Audio {
    fn default() -> Self {
        Audio { step: 5, max_volume: 100 }
    }
}

impl Default for Wallpaper {
    fn default() -> Self {
        Wallpaper { dir: "~/.config/.wallpapers".into(), position: "top".into(), live_preview: true }
    }
}

impl Default for Launcher {
    fn default() -> Self {
        let w = |key: &str, name: &str, url: &str| WebSearch { key: key.into(), name: name.into(), url: url.into() };
        Launcher {
            web: vec![
                w("g", "Google", "https://www.google.com/search?q={}"),
                w("gh", "GitHub", "https://github.com/search?q={}"),
                w("aur", "AUR", "https://aur.archlinux.org/packages?K={}"),
                w("aw", "Arch Wiki", "https://wiki.archlinux.org/index.php?search={}"),
                w("yt", "YouTube", "https://www.youtube.com/results?search_query={}"),
                w("w", "Wikipedia", "https://en.wikipedia.org/w/index.php?search={}"),
            ],
            file_ignore: ["target", "node_modules", "__pycache__", "build", "dist"].map(String::from).to_vec(),
        }
    }
}

impl Default for Power {
    fn default() -> Self {
        Power {
            lock: "themed".into(),
            suspend: "systemctl suspend".into(),
            logout: "bspc quit".into(),
            reboot: "systemctl reboot".into(),
            shutdown: "systemctl poweroff".into(),
            lock_on_suspend: true,
        }
    }
}

impl Workspaces {
    /// Label for the workspace at `index` (0-based) on the `monitor_pos`-th monitor.
    pub fn label(&self, monitor_pos: usize, index: usize) -> String {
        let n = if self.restart_per_monitor {
            index + 1
        } else {
            monitor_pos * self.per_monitor + index + 1
        };
        self.labels.get(n - 1).cloned().unwrap_or_else(|| n.to_string())
    }
}

pub fn path() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".config"))
        .join("papershell/config.toml")
}

const DEFAULT_FILE: &str = r#"# papershell configuration — changes apply as soon as you save.

[workspaces]
# Workspaces on each monitor.
per_monitor = 3
# Label for workspace 1, 2, 3, ... (any text works: "1", "web", "一", ...)
labels = ["一", "二", "三", "四", "五", "六", "七", "八", "九", "十"]
# true:  every monitor counts from 1   →  一 二 三 | 一 二 三
# false: numbering continues           →  一 二 三 | 四 五 六
restart_per_monitor = true
# Monitor order, left to right. Leave empty to use bspwm's order.
monitors = ["DP-2", "DP-0"]

[audio]
# Volume change per scroll tick (percent).
step = 5
# Highest volume reachable from the bar (raise above 100 to allow boost).
max_volume = 100

[power]
# "themed" = i3lock-color in the current Paper/Ink theme, or any shell command.
lock = "themed"
suspend = "systemctl suspend"
logout = "bspc quit"
reboot = "systemctl reboot"
shutdown = "systemctl poweroff"
lock_on_suspend = true

[wallpaper]
# Folder with your wallpapers.
dir = "~/.config/.wallpapers"
# Where the picker appears on the active monitor: "top", "center" or "bottom".
position = "top"
# Show each picture on the desktop while browsing (Esc goes back).
live_preview = true

[launcher]
# Folder names the file search skips (hidden folders are always skipped).
file_ignore = ["target", "node_modules", "__pycache__", "build", "dist"]
# Web search shortcuts: type "<key> <words>". The first one is used for "search the web for …".
web = [
  { key = "g",   name = "Google",    url = "https://www.google.com/search?q={}" },
  { key = "gh",  name = "GitHub",    url = "https://github.com/search?q={}" },
  { key = "aur", name = "AUR",       url = "https://aur.archlinux.org/packages?K={}" },
  { key = "aw",  name = "Arch Wiki", url = "https://wiki.archlinux.org/index.php?search={}" },
  { key = "yt",  name = "YouTube",   url = "https://www.youtube.com/results?search_query={}" },
  { key = "w",   name = "Wikipedia", url = "https://en.wikipedia.org/w/index.php?search={}" },
]
"#;

/// Load the config, creating it with defaults if missing.
/// On a parse error the error is returned so the caller can keep the old config.
pub fn load() -> Result<Config, String> {
    let p = path();
    if !p.exists() {
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Err(e) = std::fs::write(&p, DEFAULT_FILE) {
            eprintln!("papershell: writing default config: {e}");
        }
    }
    match std::fs::read_to_string(&p) {
        Ok(s) => toml::from_str(&s).map_err(|e| format!("{}: {e}", p.display())),
        Err(_) => Ok(Config::default()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_file_parses_and_matches_defaults() {
        let c: Config = toml::from_str(DEFAULT_FILE).unwrap();
        assert_eq!(c.workspaces.per_monitor, 3);
        assert_eq!(c.workspaces.label(0, 0), "一");
        assert_eq!(c.workspaces.label(1, 0), "一");
        assert_eq!(c.power.lock, "themed");
        assert_eq!(c.wallpaper.dir, Wallpaper::default().dir);
        assert_eq!(c.launcher.web.len(), Launcher::default().web.len());
        assert_eq!(c.launcher.web[0].key, "g");
    }

    #[test]
    fn continued_numbering_and_fallback() {
        let mut w = Workspaces::default();
        w.restart_per_monitor = false;
        assert_eq!(w.label(1, 0), "四");
        w.labels.truncate(2);
        assert_eq!(w.label(0, 2), "3");
    }
}

//! User configuration: ~/.config/papershell/config.toml
//!
//! Written with commented defaults on first start. Saved changes are applied live.
//! The settings app writes through [`edit`], which keeps comments and layout.

use serde::Deserialize;
use std::path::{Path, PathBuf};

use toml_edit::{Array, DocumentMut, InlineTable, Item, Table, Value};

use crate::util::home;

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct Config {
    pub workspaces: Workspaces,
    pub audio: Audio,
    pub power: Power,
    pub wallpaper: Wallpaper,
    pub launcher: Launcher,
    pub notifications: Notifications,
    pub controller: Controller,
    pub network: Network,
    pub bluetooth: Bluetooth,
    pub windows: Windows,
    pub storage: Storage,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct Storage {
    /// Notify when a drive had trouble at startup.
    pub notify: bool,
}

impl Default for Storage {
    fn default() -> Self {
        Storage { notify: true }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct Windows {
    /// Dragging lifts a tiled window out of the layout; let go, it's tiled there.
    pub drag: bool,
}

impl Default for Windows {
    fn default() -> Self {
        Windows { drag: true }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct Network {
    pub show_in_bar: bool,
    /// Notify when the connection is lost and when it's back.
    pub notify_lost: bool,
    /// … when connecting didn't work and the panel is closed.
    pub notify_failed: bool,
}

impl Default for Network {
    fn default() -> Self {
        Network { show_in_bar: true, notify_lost: true, notify_failed: true }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct Bluetooth {
    pub show_in_bar: bool,
    /// How many devices are connected.
    pub show_count: bool,
    /// When the computer starts: "on", "off" or "last" (as it was).
    pub start: String,
    /// Notify when a device's battery is at this percentage or below.
    pub notify_battery: bool,
    pub low_battery: u32,
    /// … when connecting or pairing didn't work and the panel is closed.
    pub notify_failed: bool,
}

impl Default for Bluetooth {
    fn default() -> Self {
        Bluetooth {
            show_in_bar: true,
            show_count: true,
            start: "on".into(),
            notify_battery: true,
            low_battery: 20,
            notify_failed: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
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

/// PlayStation 5 controllers. "system" leaves a part to the system and games.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct Controller {
    /// "system", "color", "rainbow", "battery" or "off".
    pub light: String,
    /// "#rrggbb"
    pub color: String,
    /// 1 (30 seconds a round) to 100 (1 second).
    pub rainbow_speed: u32,
    /// Percent.
    pub brightness: u32,
    /// The lights under the touchpad: "system", "off" or "1" to "5".
    pub player: String,
    /// "low", "medium" or "high".
    pub player_brightness: String,
    /// Strength of vibration, 1 to 8 (full).
    pub rumble: u32,
    pub left_trigger: Trigger,
    pub right_trigger: Trigger,
    /// Set all this again every few seconds, in case a game changed it.
    pub keep: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct Trigger {
    /// "off", "resistance", "click" or "vibration".
    pub effect: String,
    /// 1 to 8.
    pub strength: u32,
    /// Where along the way it begins, 0 to 8.
    pub start: u32,
}

impl Trigger {
    pub fn on(&self) -> bool {
        self.effect != "off"
    }
}

impl Default for Trigger {
    fn default() -> Self {
        Trigger { effect: "off".into(), strength: 4, start: 2 }
    }
}

impl Default for Controller {
    fn default() -> Self {
        Controller {
            light: "system".into(),
            color: "#2f6bff".into(),
            rainbow_speed: 50,
            brightness: 100,
            player: "system".into(),
            player_brightness: "high".into(),
            rumble: 8,
            left_trigger: Trigger::default(),
            right_trigger: Trigger::default(),
            keep: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct Audio {
    /// Volume change per scroll tick, in percent.
    pub step: u32,
    /// Upper limit when scrolling / dragging (100 = no boost).
    pub max_volume: u32,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct Wallpaper {
    /// Folder with wallpapers (a leading ~/ is expanded).
    pub dir: String,
    /// Where the picker appears on the active monitor: "top", "center" or "bottom".
    pub position: String,
    /// Show each picture on the desktop while browsing (Esc reverts).
    pub live_preview: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct Launcher {
    /// Web search shortcuts: type "<key> <words>". The first one is the default
    /// for "search the web for …".
    pub web: Vec<WebSearch>,
    /// Folder names the file search skips (hidden folders are always skipped).
    pub file_ignore: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct WebSearch {
    pub key: String,
    pub name: String,
    /// `{}` is replaced with the search words.
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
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

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct Notifications {
    /// Corner of the popups: "top-right", "top-left", "bottom-right", "bottom-left".
    pub position: String,
    /// Screen of the popups: "focused" or "main".
    pub monitor: String,
    /// How long popups stay.
    pub seconds: u32,
    /// … the ones marked as unimportant.
    pub seconds_low: u32,
    /// Popups on screen at once; more wait in the hub.
    pub max: u32,
    /// Show popups over fullscreen windows (games) too.
    pub over_fullscreen: bool,
    /// What to do with particular apps.
    #[serde(rename = "rule")]
    pub rules: Vec<NotificationRule>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct NotificationRule {
    /// The app's name as the hub shows it.
    pub app: String,
    pub action: RuleAction,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RuleAction {
    /// Popups as usual.
    Show,
    /// Only in the hub.
    Hub,
    /// Nowhere.
    Mute,
}

impl Default for Notifications {
    fn default() -> Self {
        Notifications {
            position: "top-right".into(),
            monitor: "focused".into(),
            seconds: 6,
            seconds_low: 4,
            max: 4,
            over_fullscreen: false,
            rules: Vec::new(),
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Config {
            workspaces: Workspaces::default(),
            audio: Audio::default(),
            power: Power::default(),
            wallpaper: Wallpaper::default(),
            launcher: Launcher::default(),
            notifications: Notifications::default(),
            controller: Controller::default(),
            network: Network::default(),
            bluetooth: Bluetooth::default(),
            windows: Windows::default(),
            storage: Storage::default(),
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

const DEFAULT_FILE: &str = r##"# papershell configuration — changes apply as soon as you save.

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

[notifications]
# Corner of the popups: "top-right", "top-left", "bottom-right" or "bottom-left".
position = "top-right"
# Screen of the popups: "focused" or "main".
monitor = "focused"
# Seconds popups stay (seconds_low: the unimportant ones). Critical ones stay until dismissed.
seconds = 6
seconds_low = 4
# Popups at once; more wait in the hub.
max = 4
# Show popups over fullscreen windows (games) too. Critical ones always are.
over_fullscreen = false

# Rules for single apps: "show", "hub" (no popup) or "mute" (nowhere).
# [[notifications.rule]]
# app = "Spotify"
# action = "hub"

[windows]
# Super + left drag lifts a tiled window; let go, it's tiled there. false: bspwm's own drag.
drag = true

[storage]
# Notifications: a drive is read-only, missing, or wasn't mounted at startup.
notify = true

[network]
show_in_bar = true
# Notifications: the connection was lost (and is back), connecting didn't work.
notify_lost = true
notify_failed = true

[bluetooth]
show_in_bar = true
# Show how many devices are connected.
show_count = true
# When the computer starts: "on", "off" or "last" (as it was).
start = "on"
# Notifications: a battery is low (percent), connecting or pairing didn't work.
notify_battery = true
low_battery = 20
notify_failed = true

# PlayStation 5 controllers; see Settings → Input → Controller.
# "system" leaves a part to the system and games.
[controller]
light = "system"          # system, color, rainbow, battery or off
color = "#2f6bff"
rainbow_speed = 50        # 1 to 100
brightness = 100
player = "system"         # system, off, 1 to 5
player_brightness = "high"
rumble = 8                # 1 to 8
keep = false              # set it again when a game changes it
[controller.left_trigger]
effect = "off"            # off, resistance, click or vibration
strength = 4              # 1 to 8
start = 2                 # 0 to 8
[controller.right_trigger]
effect = "off"
strength = 4
start = 2
"##;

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

// ───────────────────────────── Editing ─────────────────────────────

/// One setting to change, e.g. `Change::int("audio", "step", 5)`.
#[derive(Debug, Clone)]
pub struct Change {
    section: &'static str,
    key: &'static str,
    value: Value,
}

impl Change {
    pub fn int(section: &'static str, key: &'static str, v: i64) -> Self {
        Change { section, key, value: v.into() }
    }
    pub fn bool(section: &'static str, key: &'static str, v: bool) -> Self {
        Change { section, key, value: v.into() }
    }
    pub fn text(section: &'static str, key: &'static str, v: &str) -> Self {
        Change { section, key, value: v.into() }
    }
    pub fn list(section: &'static str, key: &'static str, v: &[String]) -> Self {
        Change { section, key, value: Value::Array(v.iter().map(String::as_str).collect()) }
    }
    /// The launcher's web shortcuts, one per line.
    pub fn web(v: &[WebSearch]) -> Self {
        let mut a = Array::new();
        for w in v {
            let mut t = InlineTable::new();
            t.insert("key", w.key.as_str().into());
            t.insert("name", w.name.as_str().into());
            t.insert("url", w.url.as_str().into());
            let mut val = Value::InlineTable(t);
            val.decor_mut().set_prefix("\n  ");
            a.push_formatted(val);
        }
        a.set_trailing("\n");
        a.set_trailing_comma(true);
        Change { section: "launcher", key: "web", value: Value::Array(a) }
    }
}

/// Apply `changes` to TOML `text`, keeping comments, order and everything else.
/// The result is parsed before it's returned, so a broken file is never written.
pub fn edit_text(text: &str, changes: &[Change]) -> Result<String, String> {
    let mut doc: DocumentMut = text.parse().map_err(|e| format!("{e}"))?;
    for c in changes {
        // "controller.left_trigger" is a section inside another.
        let bad = || format!("[{}] is not a section", c.section);
        let mut table: &mut dyn toml_edit::TableLike = doc.as_table_mut();
        for name in c.section.split('.') {
            let section = table.entry(name).or_insert_with(|| Item::Table(Table::new()));
            table = section.as_table_like_mut().ok_or_else(bad)?;
        }
        let mut value = c.value.clone();
        // Keep the spacing and any trailing comment on the old line.
        if let Some(old) = table.get(c.key).and_then(Item::as_value) {
            *value.decor_mut() = old.decor().clone();
        }
        match table.get_mut(c.key) {
            Some(item) => *item = Item::Value(value),
            None => {
                table.insert(c.key, Item::Value(value));
            }
        }
    }
    let out = doc.to_string();
    toml::from_str::<Config>(&out).map_err(|e| e.to_string())?;
    Ok(out)
}

/// Change settings in the config file.
pub fn edit(changes: &[Change]) -> Result<(), String> {
    let p = path();
    let text = match std::fs::read_to_string(&p) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => DEFAULT_FILE.to_owned(),
        Err(e) => return Err(format!("{}: {e}", p.display())),
    };
    let out = edit_text(&text, changes)?;
    if out == text {
        return Ok(());
    }
    write_atomic(&p, &out).map_err(|e| format!("{}: {e}", p.display()))
}

/// Write next to the file, then rename — readers never see half a file.
pub(crate) fn write_atomic(p: &Path, text: &str) -> std::io::Result<()> {
    // Dotfile managers symlink configs; replace the target, not the link.
    let p = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = p.with_extension("toml.tmp");
    std::fs::write(&tmp, text)?;
    if let Ok(meta) = std::fs::metadata(&p) {
        std::fs::set_permissions(&tmp, meta.permissions())?;
    }
    std::fs::rename(&tmp, &p)
}

// ───────────────────────────── Checks ─────────────────────────────

/// Why a workspace label won't work, if it won't.
pub fn label_problem(label: &str) -> Option<&'static str> {
    if label.is_empty() {
        Some("A label can't be empty.")
    } else if label.chars().any(|c| c.is_whitespace() || c == ':') {
        // bspwm separates desktops with spaces and its reports with colons.
        Some("No spaces or colons in labels.")
    } else {
        None
    }
}

/// Why a list of workspace labels won't work (two desktops can't share a name
/// when numbering runs across monitors), if it won't.
pub fn labels_problem(labels: &[String]) -> Option<String> {
    if let Some(p) = labels.iter().find_map(|l| label_problem(l)) {
        return Some(p.to_owned());
    }
    labels
        .iter()
        .enumerate()
        .find(|(i, l)| labels[..*i].contains(l))
        .map(|(_, l)| format!("“{l}” is used twice."))
}

/// Why a list of web shortcuts won't work, if it won't.
pub fn web_problem(web: &[WebSearch]) -> Option<String> {
    for (i, w) in web.iter().enumerate() {
        if w.key.is_empty() || w.key.chars().any(char::is_whitespace) {
            return Some("Every shortcut needs a key without spaces.".into());
        }
        if web[..i].iter().any(|o| o.key == w.key) {
            return Some(format!("The key “{}” is used twice.", w.key));
        }
        if w.name.trim().is_empty() {
            return Some(format!("“{}” needs a name.", w.key));
        }
        if !(w.url.starts_with("https://") || w.url.starts_with("http://")) || !w.url.contains("{}") {
            return Some(format!("The address for “{}” must start with https:// and contain {{}}.", w.key));
        }
    }
    None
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
        assert_eq!(c.notifications, Notifications::default());
        assert_eq!((c.network, c.bluetooth, c.windows), (Network::default(), Bluetooth::default(), Windows::default()));
        assert_eq!(c.storage, Storage::default());
        let r: Config = toml::from_str("[[notifications.rule]]\napp = \"x\"\naction = \"hub\"\n").unwrap();
        assert_eq!(r.notifications.rules[0].action, RuleAction::Hub);
    }

    #[test]
    fn continued_numbering_and_fallback() {
        let mut w = Workspaces::default();
        w.restart_per_monitor = false;
        assert_eq!(w.label(1, 0), "四");
        w.labels.truncate(2);
        assert_eq!(w.label(0, 2), "3");
    }

    #[test]
    fn edits_keep_comments_and_everything_else() {
        let src = "# mine\n[audio]\n# per tick\nstep = 5   # percent\nmax_volume = 100\n\n[custom]\nx = 1\n";
        let out = edit_text(src, &[Change::int("audio", "step", 2)]).unwrap();
        assert_eq!(out, src.replace("step = 5", "step = 2"));
    }

    #[test]
    fn edits_sections_inside_sections() {
        let c = [Change::text("controller.left_trigger", "effect", "click"), Change::int("controller", "rumble", 3)];
        for src in ["", "[audio]\nstep = 5\n", DEFAULT_FILE, "[controller]\nrumble = 8\n"] {
            let out: Config = toml::from_str(&edit_text(src, &c).unwrap()).unwrap();
            assert_eq!((out.controller.left_trigger.effect.as_str(), out.controller.rumble), ("click", 3), "{src}");
        }
        assert!(edit_text("[controller]\nleft_trigger = 1\n", &c).is_err());
    }

    #[test]
    fn edits_add_missing_sections() {
        let out = edit_text("[audio]\nstep = 5\n", &[Change::bool("wallpaper", "live_preview", false)]).unwrap();
        let c: Config = toml::from_str(&out).unwrap();
        assert!(!c.wallpaper.live_preview);
        assert_eq!(c.audio.step, 5);
    }

    #[test]
    fn web_shortcuts_round_trip() {
        let web = vec![WebSearch { key: "d".into(), name: "A \"b\"".into(), url: "https://x.y/?q={}".into() }];
        let out = edit_text(DEFAULT_FILE, &[Change::web(&web)]).unwrap();
        assert_eq!(toml::from_str::<Config>(&out).unwrap().launcher.web, web);
        assert!(out.contains("# Web search shortcuts"));
    }

    #[test]
    fn every_change_round_trips_through_the_default_file() {
        let labels: Vec<String> = ["a", "b"].map(String::from).to_vec();
        let out = edit_text(
            DEFAULT_FILE,
            &[
                Change::int("workspaces", "per_monitor", 5),
                Change::list("workspaces", "labels", &labels),
                Change::bool("workspaces", "restart_per_monitor", false),
                Change::text("power", "lock", "my-lock --now"),
            ],
        )
        .unwrap();
        let c: Config = toml::from_str(&out).unwrap();
        assert_eq!((c.workspaces.per_monitor, c.workspaces.labels), (5, labels));
        assert!(!c.workspaces.restart_per_monitor);
        assert_eq!(c.power.lock, "my-lock --now");
    }

    #[test]
    fn broken_files_and_values_are_refused() {
        assert!(edit_text("[audio\nstep = 5", &[Change::int("audio", "step", 2)]).is_err());
        assert!(edit_text("[audio]\nstep = 5\n", &[Change::text("audio", "step", "loud")]).is_err());
    }

    #[test]
    fn checks() {
        assert!(label_problem("一").is_none());
        assert!(label_problem("a b").is_some() && label_problem("a:b").is_some() && label_problem("").is_some());
        assert!(labels_problem(&["a".into(), "a".into()]).is_some());
        let ok = Launcher::default().web;
        assert!(web_problem(&ok).is_none());
        let mut bad = ok.clone();
        bad[1].key = bad[0].key.clone();
        assert!(web_problem(&bad).is_some());
        let mut bad = ok;
        bad[0].url = "ftp://x".into();
        assert!(web_problem(&bad).is_some());
    }
}

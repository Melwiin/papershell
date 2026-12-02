//! What the launcher shows (items) and what it can do with them (actions).

use std::path::PathBuf;

use gtk::gio;

use crate::power;
use crate::theme::Theme;

/// Result groups, in display order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Section {
    Calculator,
    Suggestions,
    Applications,
    Windows,
    Commands,
    RecentFiles,
    Files,
    Web,
}

impl Section {
    pub fn title(self) -> &'static str {
        match self {
            Section::Calculator => "CALCULATOR",
            Section::Suggestions => "SUGGESTIONS",
            Section::Applications => "APPLICATIONS",
            Section::Windows => "WINDOWS",
            Section::Commands => "COMMANDS",
            Section::RecentFiles => "RECENT FILES",
            Section::Files => "FILES",
            Section::Web => "WEB",
        }
    }
}

#[derive(Clone, Debug)]
pub enum Icon {
    /// An app or file-type icon from the icon theme.
    Gio(gio::Icon),
    /// A Nerd Font glyph.
    Glyph(&'static str),
}

/// Things only the running shell can do.
#[derive(Clone, Debug)]
pub enum ShellCmd {
    Theme(Theme),
    ToggleTheme,
    WallpaperPicker,
    Dashboard,
    Settings,
    Displays,
    Notifications,
    ToggleDoNotDisturb,
    AudioPanel,
    NetworkPanel,
    Wifi(bool),
    /// A network, by its name on the air.
    Join(Vec<u8>),
    Hotspot(bool),
    /// A VPN's or device's object.
    Vpn(String, bool),
    BluetoothPanel,
    Bluetooth(bool),
    Device(String, bool),
    PowerPanel,
    ToggleMute,
    SetSink(String),
    Power(power::Action),
}

#[derive(Clone, Debug)]
pub enum Run {
    /// Launch a .desktop file (detached, via `gio launch`).
    Desktop(PathBuf),
    /// Open a URI or path with its default app (detached, via `gio open`).
    Open(String),
    /// Start a long-running program, detached from papershell.
    Spawn(Vec<String>),
    /// Run a short command (e.g. bspc).
    Exec(Vec<String>),
    Copy(String),
    /// Put this into the search field (a pinned web shortcut).
    Type(String),
    /// Pin the item to the bar, or take it off.
    TogglePin,
    Shell(ShellCmd),
}

#[derive(Clone, Debug)]
pub struct Action {
    pub label: String,
    pub run: Run,
}

impl Action {
    pub fn new(label: impl Into<String>, run: Run) -> Self {
        Action { label: label.into(), run }
    }
}

#[derive(Clone, Debug)]
pub struct Item {
    pub section: Section,
    pub title: String,
    pub subtitle: String,
    pub icon: Icon,
    /// Small label on the right ("APP", "二", "COMMAND", …).
    pub accessory: String,
    /// Text the fuzzy matcher searches (title + keywords).
    pub haystack: String,
    /// Identity for learning ("app:firefox.desktop", "cmd:theme-ink", …).
    pub key: String,
    /// actions[0] runs on Enter; all of them are listed under Ctrl+K.
    pub actions: Vec<Action>,
    /// Needs a second Enter (reboot, shut down, …).
    pub confirm: bool,
    /// File to preview in the side pane.
    pub preview: Option<PathBuf>,
    /// Ranking score (fuzzy + learned).
    pub score: i64,
}

impl Item {
    pub fn new(section: Section, title: impl Into<String>, key: impl Into<String>, icon: Icon) -> Self {
        let title = title.into();
        Item {
            section,
            haystack: title.clone(),
            title,
            subtitle: String::new(),
            icon,
            accessory: String::new(),
            key: key.into(),
            actions: Vec::new(),
            confirm: false,
            preview: None,
            score: 0,
        }
    }
    pub fn subtitle(mut self, s: impl Into<String>) -> Self {
        self.subtitle = s.into();
        self
    }
    pub fn accessory(mut self, s: impl Into<String>) -> Self {
        self.accessory = s.into();
        self
    }
    pub fn keywords(mut self, k: &str) -> Self {
        if !k.is_empty() {
            self.haystack = format!("{} {k}", self.haystack);
        }
        self
    }
    pub fn action(mut self, a: Action) -> Self {
        self.actions.push(a);
        self
    }
    pub fn confirm(mut self) -> Self {
        self.confirm = true;
        self
    }
    pub fn preview(mut self, p: PathBuf) -> Self {
        self.preview = Some(p);
        self
    }
}

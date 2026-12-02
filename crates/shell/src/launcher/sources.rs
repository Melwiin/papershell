//! Where results come from: apps, windows, papershell commands, files, web.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use gtk::{gio, prelude::*};
use serde_json::Value;

use super::model::{Action, Icon, Item, Run, Section, ShellCmd};
use super::rank::Fuzzy;
use crate::power;
use crate::theme::Theme;
use crate::util::home;

// Nerd Font glyphs (Font Awesome range).
pub const G_SEARCH: &str = "\u{f002}";
pub const G_CALC: &str = "\u{f1ec}";
pub const G_GLOBE: &str = "\u{f0ac}";
pub const G_WINDOW: &str = "\u{f2d0}";
pub const G_APP: &str = "\u{f135}";
const G_SUN: &str = "\u{f185}";
const G_MOON: &str = "\u{f186}";
const G_IMAGE: &str = "\u{f03e}";
const G_VOLUME: &str = "\u{f028}";
const G_MUTE: &str = "\u{f026}";
const G_HEADPHONES: &str = "\u{f025}";
const G_LOCK: &str = "\u{f023}";
const G_SLEEP: &str = "\u{f236}";
const G_LOGOUT: &str = "\u{f08b}";
const G_REBOOT: &str = "\u{f021}";
const G_POWER: &str = "\u{f011}";

pub fn tilde(p: &Path) -> String {
    let h = home();
    match p.strip_prefix(&h) {
        Ok(rest) if rest.as_os_str().is_empty() => "~".into(),
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => p.display().to_string(),
    }
}

// ───────────────────────────── Applications ─────────────────────────────

#[derive(Clone, Debug)]
pub struct App {
    pub id: String,
    pub name: String,
    pub description: String,
    pub icon: Option<gio::Icon>,
    pub path: Option<PathBuf>,
    pub keywords: String,
    pub wm_class: String,
}

fn data_dirs() -> Vec<PathBuf> {
    let mut v = vec![std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).unwrap_or_else(|| home().join(".local/share"))];
    let sys = std::env::var("XDG_DATA_DIRS").unwrap_or_else(|_| "/usr/local/share:/usr/share".into());
    v.extend(sys.split(':').filter(|s| !s.is_empty()).map(PathBuf::from));
    v
}

fn desktop_path(id: &str) -> Option<PathBuf> {
    data_dirs().into_iter().map(|d| d.join("applications").join(id)).find(|p| p.is_file())
}

/// Keywords, GenericName and StartupWMClass from the main [Desktop Entry] group.
fn desktop_extras(path: &Path) -> (String, String) {
    let Ok(text) = std::fs::read_to_string(path) else { return Default::default() };
    let (mut kw, mut wm) = (String::new(), String::new());
    let mut in_main = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_main = line == "[Desktop Entry]";
            continue;
        }
        if !in_main {
            continue;
        }
        if let Some(v) = line.strip_prefix("Keywords=") {
            kw.push_str(&v.replace(';', " "));
            kw.push(' ');
        } else if let Some(v) = line.strip_prefix("GenericName=") {
            kw.push_str(v);
            kw.push(' ');
        } else if let Some(v) = line.strip_prefix("StartupWMClass=") {
            wm = v.to_owned();
        }
    }
    (kw.trim().to_owned(), wm)
}

pub fn apps() -> Vec<App> {
    let mut v: Vec<App> = gio::AppInfo::all()
        .into_iter()
        .filter(|a| a.should_show())
        .map(|a| {
            let id = a.id().map(|s| s.to_string()).unwrap_or_default();
            let path = desktop_path(&id);
            let (keywords, wm_class) = path.as_deref().map(desktop_extras).unwrap_or_default();
            App {
                name: a.display_name().to_string(),
                description: a.description().map(|s| s.to_string()).unwrap_or_default(),
                icon: a.icon(),
                id,
                path,
                keywords,
                wm_class,
            }
        })
        .collect();
    v.sort_by_key(|a| a.name.to_lowercase());
    v
}

pub fn app_item(a: &App) -> Item {
    let open = match &a.path {
        Some(p) => Run::Desktop(p.clone()),
        None => Run::Spawn(vec!["gtk4-launch".into(), a.id.trim_end_matches(".desktop").into()]),
    };
    let mut it = Item::new(
        Section::Applications,
        &a.name,
        format!("app:{}", a.id),
        a.icon.clone().map(Icon::Gio).unwrap_or(Icon::Glyph(G_APP)),
    )
    .subtitle(&a.description)
    .accessory("APP")
    .keywords(&a.keywords)
    .action(Action::new("Open", open));
    if let Some(p) = &a.path {
        it = it.action(Action::new("Copy desktop file path", Run::Copy(p.display().to_string())));
    }
    it
}

/// Icon lookup by window class (StartupWMClass, desktop id, or name).
pub fn icon_index(apps: &[App]) -> HashMap<String, gio::Icon> {
    let mut m = HashMap::new();
    for a in apps {
        let Some(icon) = &a.icon else { continue };
        for k in [a.wm_class.to_lowercase(), a.id.trim_end_matches(".desktop").to_lowercase(), a.name.to_lowercase()] {
            if !k.is_empty() {
                m.entry(k).or_insert_with(|| icon.clone());
            }
        }
    }
    m
}

// ───────────────────────────── Windows ─────────────────────────────

#[derive(Clone, Debug)]
pub struct Win {
    pub id: u32,
    pub class: String,
    pub title: String,
    pub desktop: String,
}

fn collect_clients(node: &Value, desktop: &str, out: &mut Vec<Win>) {
    if node.is_null() {
        return;
    }
    if let Some(c) = node.get("client").filter(|c| !c.is_null()) {
        out.push(Win {
            id: node.get("id").and_then(Value::as_u64).unwrap_or(0) as u32,
            class: c.get("className").and_then(Value::as_str).unwrap_or_default().to_owned(),
            title: String::new(),
            desktop: desktop.to_owned(),
        });
    }
    for child in ["firstChild", "secondChild"] {
        if let Some(n) = node.get(child) {
            collect_clients(n, desktop, out);
        }
    }
}

/// All managed windows with their titles (blocking; quick).
pub fn windows() -> Vec<Win> {
    let Ok(out) = std::process::Command::new("bspc").args(["wm", "-d"]).output() else { return Vec::new() };
    let Ok(dump) = serde_json::from_slice::<Value>(&out.stdout) else { return Vec::new() };
    let mut wins = Vec::new();
    for m in dump.get("monitors").and_then(Value::as_array).into_iter().flatten() {
        for d in m.get("desktops").and_then(Value::as_array).into_iter().flatten() {
            let name = d.get("name").and_then(Value::as_str).unwrap_or_default();
            if let Some(root) = d.get("root") {
                collect_clients(root, name, &mut wins);
            }
        }
    }
    let ids: Vec<u32> = wins.iter().map(|w| w.id).collect();
    for (w, t) in wins.iter_mut().zip(crate::x11::titles(&ids)) {
        w.title = t;
    }
    wins
}

pub fn window_item(w: &Win, icons: &HashMap<String, gio::Icon>) -> Item {
    let id = format!("0x{:08x}", w.id);
    let title = if w.title.is_empty() { w.class.clone() } else { w.title.clone() };
    let icon = icons.get(&w.class.to_lowercase()).cloned().map(Icon::Gio).unwrap_or(Icon::Glyph(G_WINDOW));
    Item::new(Section::Windows, title, format!("win:{}", w.class.to_lowercase()), icon)
        .subtitle(&w.class)
        .accessory(format!("DESKTOP {}", w.desktop))
        .keywords(&w.class)
        .action(Action::new("Switch to window", Run::Exec(vec!["bspc".into(), "node".into(), id.clone(), "-f".into()])))
        .action(Action::new(
            "Bring to this desktop",
            Run::Exec(vec!["bspc".into(), "node".into(), id.clone(), "-d".into(), "focused".into(), "--follow".into()]),
        ))
        .action(Action::new("Close window", Run::Exec(vec!["bspc".into(), "node".into(), id, "-c".into()])))
}

// ───────────────────────────── papershell commands ─────────────────────────────

pub struct Sink {
    pub name: String,
    pub description: String,
    pub default: bool,
}

pub fn cmd(title: &str, key: &str, glyph: &'static str, keywords: &str, run: ShellCmd) -> Item {
    Item::new(Section::Commands, title, format!("cmd:{key}"), Icon::Glyph(glyph))
        .accessory("COMMAND")
        .keywords(keywords)
        .action(Action::new("Run", Run::Shell(run)))
}

pub fn commands(theme: Theme, muted: bool, sinks: &[Sink], connections: Vec<Item>) -> Vec<Item> {
    let mut v = vec![
        cmd("Paper theme", "theme-paper", G_SUN, "light mode bright appearance", ShellCmd::Theme(Theme::Paper))
            .subtitle(if theme == Theme::Paper { "Active" } else { "Switch to the light theme" }),
        cmd("Ink theme", "theme-ink", G_MOON, "dark mode night appearance", ShellCmd::Theme(Theme::Ink))
            .subtitle(if theme == Theme::Ink { "Active" } else { "Switch to the dark theme" }),
        cmd("Toggle Paper / Ink", "theme-toggle", if theme == Theme::Paper { G_MOON } else { G_SUN }, "switch light dark mode theme appearance", ShellCmd::ToggleTheme)
            .subtitle("Super+Ctrl+T"),
        cmd("Dashboard", "dashboard", "\u{f0e4}", "overview now playing music cpu gpu memory ram network performance stats", ShellCmd::Dashboard)
            .subtitle("Now playing and system performance · Super+D"),
        cmd("Settings", "settings", "\u{f013}", "preferences configuration options papershell theme workspaces", ShellCmd::Settings)
            .subtitle("Open papershell settings"),
        cmd("Displays", "displays-popup", "\u{f108}", "screens monitors display profile extend project", ShellCmd::Displays)
            .subtitle("Choose how to use the screens · Super+Shift+P"),
        cmd("Notifications", "notifications", "\u{f0f3}", "hub center centre messages bell alerts", ShellCmd::Notifications)
            .subtitle("Open the notification hub · Super+N"),
        cmd("Do not disturb", "do-not-disturb", "\u{f1f6}", "dnd quiet silence mute notifications focus", ShellCmd::ToggleDoNotDisturb)
            .subtitle("Turn notification popups on or off"),
        cmd("Choose wallpaper", "wallpaper", G_IMAGE, "background picture picker", ShellCmd::WallpaperPicker)
            .subtitle("Open the wallpaper picker"),
        cmd("Audio", "audio-panel", G_VOLUME, "sound volume output input mic settings", ShellCmd::AudioPanel)
            .subtitle("Open the audio panel"),
        cmd(
            if muted { "Unmute sound" } else { "Mute sound" },
            "mute",
            if muted { G_VOLUME } else { G_MUTE },
            "audio volume silence quiet",
            ShellCmd::ToggleMute,
        ),
    ];
    for s in sinks.iter().filter(|s| !s.default) {
        v.push(
            cmd(
                &format!("Play sound on {}", s.description),
                &format!("sink-{}", s.name),
                G_HEADPHONES,
                "audio output device speakers headphones headset switch",
                ShellCmd::SetSink(s.name.clone()),
            )
            .subtitle("Switch audio output"),
        );
    }
    v.extend(connections);
    v.extend([
        cmd("Session", "session-panel", G_POWER, "power menu lock suspend reboot shutdown logout", ShellCmd::PowerPanel)
            .subtitle("Open the session panel"),
        cmd("Lock screen", "lock", G_LOCK, "session security away", ShellCmd::Power(power::Action::Lock)),
        cmd("Suspend", "suspend", G_SLEEP, "sleep standby session", ShellCmd::Power(power::Action::Suspend)),
        cmd("Log out", "logout", G_LOGOUT, "sign out exit quit session bspwm", ShellCmd::Power(power::Action::Logout))
            .confirm(),
        cmd("Reboot", "reboot", G_REBOOT, "restart session", ShellCmd::Power(power::Action::Reboot)).confirm(),
        cmd("Shut down", "shutdown", G_POWER, "power off poweroff halt session", ShellCmd::Power(power::Action::Shutdown))
            .confirm(),
    ]);
    v
}

// ───────────────────────────── Files ─────────────────────────────

/// Walk the home folder (no hidden folders, no build junk). Blocking.
pub fn index_files(root: &Path, ignore: &[String]) -> Vec<PathBuf> {
    const MAX_ENTRIES: usize = 200_000;
    const MAX_DEPTH: usize = 8;
    let mut out = Vec::new();
    let mut stack = vec![(root.to_path_buf(), 0usize)];
    while let Some((dir, depth)) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let name = e.file_name();
            let name = name.to_string_lossy();
            if name.starts_with('.') || ignore.iter().any(|i| i == name.as_ref()) {
                continue;
            }
            let Ok(ft) = e.file_type() else { continue };
            let p = e.path();
            if ft.is_dir() && depth < MAX_DEPTH {
                stack.push((p.clone(), depth + 1));
            }
            out.push(p);
            if out.len() >= MAX_ENTRIES {
                return out;
            }
        }
    }
    out
}

/// Best matches by file name (ties → shorter path). Blocking.
pub fn search_files(index: &[PathBuf], query: &str, limit: usize) -> Vec<(u32, PathBuf)> {
    let mut f = Fuzzy::new(query);
    let mut hits: Vec<(u32, &PathBuf)> = index
        .iter()
        .filter_map(|p| {
            let name = p.file_name()?.to_string_lossy();
            f.score(&name).map(|s| (s, p))
        })
        .collect();
    hits.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.as_os_str().len().cmp(&b.1.as_os_str().len())));
    hits.into_iter().take(limit).map(|(s, p)| (s, p.clone())).collect()
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Recently used files (GTK's recently-used.xbel), newest first.
pub fn recent_files(limit: usize) -> Vec<PathBuf> {
    let p = home().join(".local/share/recently-used.xbel");
    let Ok(xml) = std::fs::read_to_string(p) else { return Vec::new() };
    let mut v: Vec<(String, PathBuf)> = Vec::new();
    for chunk in xml.split("<bookmark ").skip(1) {
        let attr = |name: &str| {
            let key = format!("{name}=\"");
            chunk.find(&key).map(|i| {
                let rest = &chunk[i + key.len()..];
                rest[..rest.find('"').unwrap_or(rest.len())].to_owned()
            })
        };
        let (Some(href), modified) = (attr("href"), attr("modified").unwrap_or_default()) else { continue };
        let Some(path) = href.strip_prefix("file://") else { continue };
        let path = PathBuf::from(percent_decode(path));
        if path.exists() {
            v.push((modified, path));
        }
    }
    v.sort_by(|a, b| b.0.cmp(&a.0));
    v.into_iter().take(limit).map(|(_, p)| p).collect()
}

pub fn file_icon(path: &Path) -> Icon {
    if path.is_dir() {
        return Icon::Gio(gio::ThemedIcon::new("folder").upcast());
    }
    let (ctype, _) = gio::content_type_guess(Some(path), None::<&[u8]>);
    Icon::Gio(gio::content_type_get_icon(&ctype))
}

pub fn file_item(section: Section, path: &Path) -> Item {
    let name = path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| path.display().to_string());
    let dir = path.parent().unwrap_or(Path::new("/"));
    let is_dir = path.is_dir();
    let accessory = if is_dir {
        "FOLDER".to_owned()
    } else {
        path.extension().map(|e| e.to_string_lossy().to_uppercase()).unwrap_or_else(|| "FILE".into())
    };
    let kitty_dir = if is_dir { path } else { dir };
    Item::new(section, name, format!("file:{}", path.display()), file_icon(path))
        .subtitle(tilde(dir))
        .accessory(accessory)
        .action(Action::new("Open", Run::Open(path.display().to_string())))
        .action(Action::new("Show in folder", Run::Open(dir.display().to_string())))
        .action(Action::new(
            "Open in kitty",
            Run::Spawn(vec!["kitty".into(), "--directory".into(), kitty_dir.display().to_string()]),
        ))
        .action(Action::new("Copy path", Run::Copy(path.display().to_string())))
        .preview(path.to_path_buf())
}

// ───────────────────────────── Web ─────────────────────────────

pub fn percent_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn web_item(key: &str, name: &str, url: &str, words: &str) -> Item {
    let full = url.replace("{}", &percent_encode(words));
    Item::new(Section::Web, format!("Search {name} for “{words}”"), format!("web:{key}"), Icon::Glyph(G_GLOBE))
        .subtitle(if key.is_empty() { String::new() } else { format!("Shortcut: {key} <words>") })
        .accessory(name.to_uppercase())
        .action(Action::new("Open in browser", Run::Open(full.clone())))
        .action(Action::new("Copy link", Run::Copy(full)))
}

/// (shortcut match like "g cats", fallback "search the web for …")
/// A web shortcut itself, for the pin bar: it waits for the words.
pub fn web_pin(w: &crate::config::WebSearch) -> Item {
    Item::new(Section::Web, w.name.clone(), format!("web:{}", w.key), Icon::Glyph(G_GLOBE))
        .subtitle(format!("Shortcut: {} <words>", w.key))
        .action(Action::new("Search…", Run::Type(format!("{} ", w.key))))
}

pub fn web(query: &str, engines: &[crate::config::WebSearch]) -> (Option<Item>, Option<Item>) {
    let q = query.trim();
    if q.is_empty() || engines.is_empty() {
        return (None, None);
    }
    let prefixed = q.split_once(' ').and_then(|(k, rest)| {
        let rest = rest.trim();
        engines
            .iter()
            .find(|e| e.key == k && !rest.is_empty())
            .map(|e| web_item(&e.key, &e.name, &e.url, rest))
    });
    let d = &engines[0];
    let fallback = prefixed.is_none().then(|| web_item(&d.key, &d.name, &d.url, q));
    (prefixed, fallback)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_queries() {
        assert_eq!(percent_encode("cats & dogs"), "cats+%26+dogs");
        assert_eq!(percent_encode("über"), "%C3%BCber");
    }

    #[test]
    fn decodes_paths() {
        assert_eq!(percent_decode("/home/a%20b/%C3%BC.txt"), "/home/a b/ü.txt");
    }

    #[test]
    fn web_prefix_and_fallback() {
        let e = vec![
            crate::config::WebSearch { key: "g".into(), name: "Google".into(), url: "https://g/?q={}".into() },
            crate::config::WebSearch { key: "gh".into(), name: "GitHub".into(), url: "https://gh/?q={}".into() },
        ];
        let (p, f) = web("gh ratatui", &e);
        assert!(p.unwrap().title.contains("GitHub"));
        assert!(f.is_none());
        let (p, f) = web("rust gtk", &e);
        assert!(p.is_none());
        assert!(f.unwrap().title.contains("Google"));
    }
}

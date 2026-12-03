//! Paper (light) and Ink (dark) themes.
//!
//! One palette per theme is the single source of truth. From it we generate:
//!   * the GTK CSS for every papershell window (swapped live),
//!   * bspwm border colors,
//!   * kitty's color file (open terminals reload via SIGUSR1),
//!   * the GTK and icon themes of other apps (see `desktop`), and their light/dark
//!     preference.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

use crate::util::{home, run};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    Paper,
    Ink,
}

impl Theme {
    pub fn toggled(self) -> Self {
        match self {
            Theme::Paper => Theme::Ink,
            Theme::Ink => Theme::Paper,
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "paper" | "light" => Some(Theme::Paper),
            "ink" | "dark" => Some(Theme::Ink),
            _ => None,
        }
    }

    pub fn palette(self) -> &'static Palette {
        match self {
            Theme::Paper => &PAPER,
            Theme::Ink => &INK,
        }
    }
}

pub struct Palette {
    /// Page background.
    pub bg: &'static str,
    /// Inputs, hover fills.
    pub surface: &'static str,
    /// 1px hairlines.
    pub line: &'static str,
    /// Main text / "ink".
    pub text: &'static str,
    /// Small tracked labels.
    pub muted: &'static str,
    /// Filled buttons / selected segment (background, foreground).
    pub solid_bg: &'static str,
    pub solid_fg: &'static str,
    pub green: &'static str,
    pub ochre: &'static str,
    pub rust: &'static str,
    pub purple: &'static str,
    pub blue: &'static str,
    pub pink: &'static str,
    pub red: &'static str,
    /// Pale backgrounds for each accent (icon squares, card washes).
    pub green_tint: &'static str,
    pub ochre_tint: &'static str,
    pub rust_tint: &'static str,
    pub purple_tint: &'static str,
    pub blue_tint: &'static str,
    pub pink_tint: &'static str,
    /// Window borders: unfocused, focused.
    pub border_normal: &'static str,
    pub border_focused: &'static str,
    /// Terminal ANSI colors 0..15.
    pub ansi: [&'static str; 16],
    /// Whether this is a dark theme (for other apps' preference).
    pub dark: bool,
}

pub static PAPER: Palette = Palette {
    bg: "#f3f2ee",
    surface: "#e8e6e1",
    line: "#cdcac3",
    text: "#111111",
    muted: "#6e6c67",
    solid_bg: "#111111",
    solid_fg: "#f3f2ee",
    green: "#2e8b6a",
    ochre: "#9a7a2a",
    rust: "#a0522d",
    purple: "#5b2d9e",
    blue: "#2f55a4",
    pink: "#9b2d78",
    red: "#b4233c",
    green_tint: "#dcefe6",
    ochre_tint: "#f1e9d2",
    rust_tint: "#f4e2d8",
    purple_tint: "#e6dff3",
    blue_tint: "#dfe6f3",
    pink_tint: "#f3dfeb",
    border_normal: "#cdcac3",
    border_focused: "#111111",
    ansi: [
        "#111111", "#b4233c", "#2e8b6a", "#9a7a2a", "#2f55a4", "#5b2d9e", "#2a7f8a", "#6e6c67",
        "#55534e", "#c8364f", "#3a9e7b", "#b08d35", "#3f66b8", "#6f3fb3", "#35929e", "#8a8780",
    ],
    dark: false,
};

pub static INK: Palette = Palette {
    bg: "#121212",
    surface: "#262626",
    line: "#3a3a3a",
    text: "#ececec",
    muted: "#8a8a8a",
    solid_bg: "#f3f2ee",
    solid_fg: "#121212",
    green: "#7fdcb5",
    ochre: "#e0cc8a",
    rust: "#e0a888",
    purple: "#a98fe0",
    blue: "#8fa8e0",
    pink: "#e08fc8",
    red: "#f08a9a",
    green_tint: "#1b2a24",
    ochre_tint: "#2a2619",
    rust_tint: "#2d221c",
    purple_tint: "#231e2f",
    blue_tint: "#1c2230",
    pink_tint: "#2b1e27",
    border_normal: "#2e2e2e",
    border_focused: "#ececec",
    ansi: [
        "#3a3a3a", "#f08a9a", "#7fdcb5", "#e0cc8a", "#8fa8e0", "#a98fe0", "#8fd6dc", "#bdbdbd",
        "#5a5a5a", "#f5a3b0", "#9de6c6", "#e8d8a3", "#a9bce8", "#bda8e8", "#a8e0e5", "#ececec",
    ],
    dark: true,
};

/// Built-in copy of style.css (used when the source file isn't on disk).
pub const CSS_TEMPLATE: &str = include_str!("style.css");

/// Fill a CSS template with a palette. Tokens look like `{{bg}}`.
pub fn css(template: &str, p: &Palette) -> String {
    let pairs = [
        ("bg", p.bg),
        ("surface", p.surface),
        ("line", p.line),
        ("text", p.text),
        ("muted", p.muted),
        ("solid_bg", p.solid_bg),
        ("solid_fg", p.solid_fg),
        ("green", p.green),
        ("ochre", p.ochre),
        ("rust", p.rust),
        ("purple", p.purple),
        ("blue", p.blue),
        ("pink", p.pink),
        ("red", p.red),
        ("green_tint", p.green_tint),
        ("ochre_tint", p.ochre_tint),
        ("rust_tint", p.rust_tint),
        ("purple_tint", p.purple_tint),
        ("blue_tint", p.blue_tint),
        ("pink_tint", p.pink_tint),
    ];
    let mut out = template.to_owned();
    for (k, v) in pairs {
        out = out.replace(&format!("{{{{{k}}}}}"), v);
    }
    out
}

/// Cursor theme handed to apps (XSETTINGS + settings.ini).
pub const CURSOR_THEME: &str = "Adwaita";
pub const CURSOR_SIZE: i32 = 24;

/// Push the theme to everything outside papershell.
pub fn apply_external(theme: Theme) {
    let p = theme.palette();

    // bspwm window borders
    run(&["bspc", "config", "normal_border_color", p.border_normal]);
    run(&["bspc", "config", "active_border_color", p.border_normal]);
    run(&["bspc", "config", "focused_border_color", p.border_focused]);
    run(&["bspc", "config", "presel_feedback_color", p.muted]);

    // kitty: rewrite the included color file, then ask running kittys to reload.
    if let Err(e) = write_kitty_theme(p) {
        eprintln!("papershell: kitty theme: {e}");
    }
    run(&["pkill", "-USR1", "-x", "kitty"]);

    // GTK / GNOME-aware apps (Firefox, GTK3/4 apps)
    if let Err(e) = crate::desktop::install() {
        eprintln!("papershell: GTK and icon themes: {e}");
    }
    if let Err(e) = crate::desktop::spotify::apply(theme) {
        eprintln!("papershell: Spotify: {e}");
    }
    if let Err(e) = crate::desktop::kakejiku::apply(theme) {
        eprintln!("papershell: Kakejiku: {e}");
    }
    let scheme = if p.dark { "prefer-dark" } else { "prefer-light" };
    let name = crate::desktop::name(theme);
    // The XDG portal (~/.config/xdg-desktop-portal/portals.conf → gtk backend)
    // turns color-scheme into org.freedesktop.appearance, which Electron and
    // Firefox-based apps (Claude, Proton Pass, Zen) follow live.
    run(&["gsettings", "set", "org.gnome.desktop.interface", "color-scheme", scheme]);
    run(&["gsettings", "set", "org.gnome.desktop.interface", "gtk-theme", name]);
    run(&["gsettings", "set", "org.gnome.desktop.interface", "icon-theme", name]);

    // For GTK apps started later (running ones get it live via XSETTINGS).
    if let Err(e) = write_gtk_settings(theme) {
        eprintln!("papershell: gtk settings.ini: {e}");
    }
}

fn write_gtk_settings(theme: Theme) -> std::io::Result<()> {
    let (name, dark) = (crate::desktop::name(theme), theme.palette().dark);
    for dir in ["gtk-3.0", "gtk-4.0"] {
        let path = home().join(".config").join(dir).join("settings.ini");
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d)?;
        }
        let ini = format!(
            "# Generated by papershell (Paper/Ink) — switch with `papershell theme`.\n\
             [Settings]\n\
             gtk-theme-name={name}\n\
             gtk-application-prefer-dark-theme={dark}\n\
             gtk-icon-theme-name={name}\n\
             gtk-cursor-theme-name={CURSOR_THEME}\n\
             gtk-cursor-theme-size={CURSOR_SIZE}\n"
        );
        std::fs::write(path, ini)?;
    }
    Ok(())
}

fn kitty_theme_path() -> PathBuf {
    home().join(".config/kitty/theme.conf")
}

fn write_kitty_theme(p: &Palette) -> std::io::Result<()> {
    let mut s = String::from("# Generated by papershell — do not edit, switch with `papershell theme`.\n");
    s += &format!("foreground {}\nbackground {}\n", p.text, p.bg);
    s += &format!("selection_foreground {}\nselection_background {}\n", p.solid_fg, p.solid_bg);
    s += &format!("cursor {}\ncursor_text_color {}\n", p.text, p.bg);
    s += &format!("url_color {}\n", p.blue);
    for (i, c) in p.ansi.iter().enumerate() {
        s += &format!("color{i} {c}\n");
    }
    let path = kitty_theme_path();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, s)
}

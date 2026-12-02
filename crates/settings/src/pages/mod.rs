//! The pages. Each `build` returns the page's sections; a page is built again
//! every time it's shown, so it always matches the config.

mod about;
mod appearance;
mod audio;
pub mod controller;
pub mod displays;
mod launcher;
mod notifications;
mod power;
mod workspaces;

use std::rc::Rc;

use gtk::prelude::*;
use papershell_core::config;

use crate::app::App;
use crate::widgets;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Page {
    Appearance,
    Displays,
    Workspaces,
    Launcher,
    Notifications,
    Audio,
    Power,
    About,
    Controller,
}

impl Page {
    pub const ALL: [Page; 9] = [
        Page::Appearance,
        Page::Displays,
        Page::Workspaces,
        Page::Launcher,
        Page::Notifications,
        Page::Audio,
        Page::Power,
        Page::About,
        Page::Controller,
    ];

    /// Pages that belong together get a heading in the sidebar. These are only
    /// there while the device is.
    pub fn group(self) -> Option<&'static str> {
        (self == Page::Controller).then_some("INPUT")
    }

    pub fn parse(s: &str) -> Option<Page> {
        Page::ALL.into_iter().find(|p| p.title().eq_ignore_ascii_case(s))
    }

    pub fn title(self) -> &'static str {
        match self {
            Page::Appearance => "Appearance",
            Page::Displays => "Displays",
            Page::Workspaces => "Workspaces",
            Page::Launcher => "Launcher",
            Page::Notifications => "Notifications",
            Page::Audio => "Audio",
            Page::Power => "Power",
            Page::About => "About",
            Page::Controller => "Controller",
        }
    }
    pub fn about(self) -> &'static str {
        match self {
            Page::Appearance => "Theme and wallpapers for the whole desktop.",
            Page::Displays => "How your screens are arranged and used.",
            Page::Workspaces => "How many there are, what they're called and how they're numbered.",
            Page::Launcher => "Web shortcuts and file search.",
            Page::Notifications => "Where popups appear and how long they stay.",
            Page::Audio => "How the volume control in the bar behaves.",
            Page::Power => "What the power panel does.",
            Page::About => "Versions, files and the running shell.",
            Page::Controller => "Polling rate, light, vibration and triggers of your PlayStation 5 controller.",
        }
    }
    pub fn glyph(self) -> &'static str {
        match self {
            Page::Appearance => "\u{f042}",
            Page::Displays => "\u{f108}",
            Page::Workspaces => "\u{f24d}",
            Page::Launcher => "\u{f002}",
            Page::Notifications => "\u{f0f3}",
            Page::Audio => "\u{f028}",
            Page::Power => "\u{f011}",
            Page::About => "\u{f05a}",
            Page::Controller => "\u{f11b}",
        }
    }
}

pub fn build(app: &Rc<App>, p: Page) -> Vec<gtk::Box> {
    match p {
        Page::Appearance => appearance::build(app),
        Page::Displays => displays::build(app),
        Page::Workspaces => workspaces::build(app),
        Page::Launcher => launcher::build(app),
        Page::Notifications => notifications::build(app),
        Page::Audio => audio::build(app),
        Page::Power => power::build(app),
        Page::About => about::build(app),
        Page::Controller => controller::build(app),
    }
}

/// Shown instead of a page while config.toml doesn't parse.
pub fn broken_config(app: &Rc<App>, error: &str) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Vertical, 14);
    b.add_css_class("set-broken");
    b.append(&widgets::text("config.toml has a mistake in it", "set-title"));
    b.append(&widgets::text(
        "The shell keeps using the last version that worked. Fix the file and this page comes back by itself.",
        "set-desc",
    ));
    b.append(&widgets::text(error.trim_end(), "set-code"));
    let a = Rc::downgrade(app);
    let open = widgets::button("OPEN CONFIG", "btn-solid", move || {
        if let Some(a) = a.upgrade() {
            a.open_path(&config::path());
        }
    });
    open.set_halign(gtk::Align::Start);
    b.append(&open);
    b
}

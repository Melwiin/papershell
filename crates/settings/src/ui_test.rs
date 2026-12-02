//! Clicks through the real pages against a throwaway config:
//!
//!   d=$(mktemp -d); XDG_CONFIG_HOME=$d XDG_STATE_HOME=$d cargo test -p papershell-settings -- --ignored
//!
//! Refuses to run without those, so it can't touch your settings.

use std::time::{Duration, Instant};

use gtk::{gio, glib, prelude::*};
use papershell_core::config::{self, Config};

use crate::app::App;
use crate::pages::Page;

fn walk(w: &gtk::Widget, f: &mut dyn FnMut(&gtk::Widget)) {
    f(w);
    let mut c = w.first_child();
    while let Some(x) = c {
        walk(&x, f);
        c = x.next_sibling();
    }
}

fn find<T: IsA<gtk::Widget>>(root: &impl IsA<gtk::Widget>, want: impl Fn(&T) -> bool) -> Vec<T> {
    let mut v = Vec::new();
    walk(root.upcast_ref(), &mut |w| {
        if let Some(x) = w.downcast_ref::<T>().filter(|x| want(x)) {
            v.push(x.clone());
        }
    });
    v
}

fn texts(w: &impl IsA<gtk::Widget>) -> String {
    find::<gtk::Label>(w, |_| true).iter().map(|l| l.text().to_string()).collect::<Vec<_>>().join("|")
}

/// The row (or card) with this title.
fn row(app: &App, title: &str) -> gtk::Widget {
    let rows = find::<gtk::Widget>(&app.window, |w| w.has_css_class("set-row") && texts(w).split('|').next() == Some(title));
    assert_eq!(rows.len(), 1, "row {title:?}");
    rows[0].clone()
}

fn click(root: &impl IsA<gtk::Widget>, label: &str) {
    let b = find::<gtk::Button>(root, |b| texts(b) == label);
    assert!(!b.is_empty(), "button {label:?} in {}", texts(root));
    assert!(b[0].is_sensitive(), "{label:?} is disabled");
    b[0].emit_clicked();
    settle();
}

fn type_in(e: &gtk::Entry, text: &str) {
    e.set_text(text);
    e.emit_activate();
    settle();
}

fn settle() {
    let end = Instant::now() + Duration::from_millis(350);
    while Instant::now() < end {
        glib::MainContext::default().iteration(false);
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn file() -> Config {
    config::load().expect("config parses")
}

#[test]
#[ignore = "needs a display and XDG_CONFIG_HOME/XDG_STATE_HOME in a temp dir"]
fn every_control_writes_its_setting() {
    for v in ["XDG_CONFIG_HOME", "XDG_STATE_HOME"] {
        assert!(std::env::var(v).is_ok_and(|d| d.starts_with("/tmp/")), "{v} must point into /tmp");
    }
    gtk::init().unwrap();
    let gapp = gtk::Application::builder().flags(gio::ApplicationFlags::NON_UNIQUE).build();
    gapp.register(gio::Cancellable::NONE).unwrap();
    let app = App::new(&gapp);
    assert_eq!(file(), Config { ..file() });

    // Every page builds.
    for p in Page::ALL {
        app.go(p);
        settle();
        assert!(texts(&app.window).contains(p.about()), "{p:?}");
    }

    // ── Audio ──
    app.go(Page::Audio);
    let before = file().audio.step;
    click(&row(&app, "Scroll step"), "+");
    assert_eq!(file().audio.step, before + 1);
    click(&row(&app, "Scroll step"), "−");
    click(&row(&app, "Highest volume"), "+");
    assert_eq!((file().audio.step, file().audio.max_volume), (before, 110));

    // ── Power ──
    app.go(Page::Power);
    click(&row(&app, "Lock before suspending"), "OFF");
    assert!(!file().power.lock_on_suspend);
    click(&row(&app, "Lock screen"), "COMMAND");
    assert_eq!(file().power.lock, "i3lock");
    let e = find::<gtk::Entry>(&row(&app, "Lock command"), |_| true)[0].clone();
    type_in(&e, "my-lock --now");
    assert_eq!(file().power.lock, "my-lock --now");
    type_in(&e, "   ");
    assert!(e.has_css_class("bad"));
    assert_eq!(file().power.lock, "my-lock --now");
    click(&row(&app, "Lock screen"), "THEMED");
    assert_eq!(file().power.lock, "themed");
    let e = find::<gtk::Entry>(&row(&app, "Reboot"), |_| true)[0].clone();
    type_in(&e, "echo reboot");
    assert_eq!(file().power.reboot, "echo reboot");

    // ── Workspaces ──
    app.go(Page::Workspaces);
    let n = file().workspaces.per_monitor;
    click(&row(&app, "Workspaces per monitor"), "−");
    assert_eq!(file().workspaces.per_monitor, n - 1);
    click(&row(&app, "Workspaces per monitor"), "+");
    click(&row(&app, "Numbering"), "RESTART");
    assert!(file().workspaces.restart_per_monitor);
    click(&row(&app, "Numbering"), "CONTINUE");
    assert!(!file().workspaces.restart_per_monitor);
    let labels = file().workspaces.labels;
    let e = find::<gtk::Entry>(&row(&app, "Labels"), |_| true)[0].clone();
    type_in(&e, "web");
    assert_eq!(file().workspaces.labels[0], "web");
    assert_eq!(file().workspaces.labels[1..], labels[1..], "unused labels survive");
    let e = find::<gtk::Entry>(&row(&app, "Labels"), |_| true);
    type_in(&e[0], "a b");
    assert!(e[0].has_css_class("bad"));
    assert_eq!(file().workspaces.labels[0], "web");
    let mons = file().workspaces.monitors;
    if mons.len() > 1 {
        let down = find::<gtk::Button>(&app.window, |b| texts(b) == "\u{f063}" && b.is_sensitive());
        down[0].emit_clicked();
        settle();
        assert_eq!(file().workspaces.monitors, [mons[1].clone(), mons[0].clone()]);
    }

    // ── Launcher ──
    app.go(Page::Launcher);
    let web = file().launcher.web;
    let shortcuts = || row(&app, "Search the web from the launcher");
    click(&shortcuts(), "ADD SHORTCUT");
    assert_eq!(file().launcher.web, web, "an empty shortcut isn't saved");
    assert!(texts(&shortcuts()).contains("Not saved yet"));
    let e = find::<gtk::Entry>(&shortcuts(), |_| true);
    let last = e.len() - 3;
    e[last].set_text("dd");
    e[last + 1].set_text("DuckDuckGo");
    type_in(&e[last + 2], "https://duckduckgo.com/?q={}");
    assert_eq!(file().launcher.web.last().unwrap().name, "DuckDuckGo");
    let up = find::<gtk::Button>(&shortcuts(), |b| texts(b) == "\u{f062}");
    up.last().unwrap().emit_clicked();
    settle();
    let now = file().launcher.web;
    assert_eq!(now[now.len() - 2].key, "dd");
    let del = find::<gtk::Button>(&shortcuts(), |b| texts(b) == "\u{f00d}");
    del[now.len() - 2].emit_clicked();
    settle();
    assert_eq!(file().launcher.web, web);
    let e = find::<gtk::Entry>(&row(&app, "Folders to skip"), |_| true)[0].clone();
    let dirs = file().launcher.file_ignore;
    type_in(&e, "vendor");
    assert!(file().launcher.file_ignore.contains(&"vendor".to_string()));
    let x = find::<gtk::Button>(&row(&app, "Folders to skip"), |b| texts(b) == "\u{f00d}");
    x.last().unwrap().emit_clicked();
    settle();
    assert_eq!(file().launcher.file_ignore, dirs);

    // ── Appearance ──
    app.go(Page::Appearance);
    settle();
    click(&row(&app, "Picker position"), "BOTTOM");
    assert_eq!(file().wallpaper.position, "bottom");
    click(&row(&app, "Live preview"), "OFF");
    assert!(!file().wallpaper.live_preview);
    let e = find::<gtk::Entry>(&row(&app, "Wallpaper folder"), |_| true)[0].clone();
    type_in(&e, "/nope/nothing");
    assert!(e.has_css_class("bad"));
    type_in(&e, "/tmp");
    assert_eq!(file().wallpaper.dir, "/tmp");

    // Comments are still there.
    assert!(std::fs::read_to_string(config::path()).unwrap().contains("# Volume change per scroll tick"));

    // ── A broken file: explained, not overwritten, and it recovers ──
    let good = std::fs::read_to_string(config::path()).unwrap();
    std::fs::write(config::path(), "[audio\nstep = 5").unwrap();
    settle();
    settle();
    assert!(texts(&app.window).contains("has a mistake in it"));
    std::fs::write(config::path(), &good).unwrap();
    settle();
    settle();
    assert!(!texts(&app.window).contains("has a mistake in it"));
    // ── Edited by hand: the page follows ──
    app.go(Page::Audio);
    std::fs::write(config::path(), good.replace("step = ", "step = 1")).unwrap();
    settle();
    settle();
    assert!(texts(&row(&app, "Scroll step")).contains(&format!("{} %", file().audio.step)));
}

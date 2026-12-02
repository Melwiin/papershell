//! Clicks through the real pages against a throwaway config:
//!
//!   d=$(mktemp -d); XDG_CONFIG_HOME=$d XDG_STATE_HOME=$d PAPERSHELL_SCREENS=$d/screens.json \
//!     cargo test -p papershell-settings -- --ignored
//!
//! Refuses to run without those, so it can't touch your settings.

use std::time::{Duration, Instant};

use gtk::{gio, glib, prelude::*};
use papershell_core::config::{self, Config};
use papershell_core::displays::{Active, Mode, Monitor, Rotation, Screen, Setup, profiles, server};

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

// ───────────────────────────── Simulated screens ─────────────────────────────

/// Two identical 2560×1440 screens, the main one on the right.
fn simulate_screens() {
    let m = |w, h, hz| Mode::new(w, h, hz);
    let modes = vec![m(2560, 1440, 60.0), m(2560, 1440, 144.0), m(1920, 1080, 60.0), m(1920, 1080, 120.0)];
    let screen = |connector: &str, socket: &str, x, primary| Screen {
        connector: connector.into(),
        socket: socket.into(),
        monitor: Monitor { vendor: "HKC".into(), product: 1, serial: "1".into(), name: "27E6QC".into() },
        modes: modes.clone(),
        native: Some((2560, 1440)),
        primary,
        active: Some(Active { mode: modes[1], x, y: 0, rotation: Default::default(), scaled: false }),
    };
    let setup = Setup {
        screens: vec![screen("DP-0", "a", 2560, true), screen("DP-2", "b", 0, false)],
        stale: vec![],
        sockets: vec![],
        max_active: 4,
        max_size: (32767, 32767),
    };
    let path = server::simulated().unwrap();
    std::fs::write(path, serde_json::to_string(&setup).unwrap()).unwrap();
}

fn screens() -> Vec<Screen> {
    server::read().unwrap().screens
}

fn wait_for(what: &str, f: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(5);
    while !f() {
        assert!(Instant::now() < end, "timed out: {what}");
        settle();
    }
    settle();
}

fn displays(app: &std::rc::Rc<App>) {
    app.go(Page::Displays);
    settle();
    let bar = || texts(&app.window);
    assert!(!bar().contains("APPLY"), "nothing to apply yet");

    // Only the right one: a draft, nothing happens yet.
    click(&row(app, "Use them to"), "ONLY 一");
    assert!(bar().contains("Not applied yet"));
    assert!(screens()[1].active.is_some());
    click(&app.window, "DISCARD");
    assert!(!bar().contains("APPLY"));

    // Apply, then let it go back.
    click(&row(app, "Use them to"), "ONLY 一");
    click(&app.window, "APPLY");
    wait_for("the try", || bar().contains("Keep these changes?"));
    assert_eq!(screens()[1].active, None);
    assert_eq!(screens()[0].active.unwrap().x, 0);
    click(&app.window, "REVERT");
    wait_for("the revert", || !bar().contains("Keep these changes?"));
    assert_eq!((screens()[0].active.unwrap().x, screens()[1].active.unwrap().x), (2560, 0));

    // Resolution, rate and rotation of the left one; then keep it.
    click(&row(app, "Screen"), "二");
    click(&row(app, "Resolution"), "1920 × 1080");
    click(&row(app, "Refresh rate"), "60 Hz");
    click(&row(app, "Rotation"), "LEFT");
    click(&row(app, "Main screen"), "MAKE MAIN");
    click(&app.window, "APPLY");
    wait_for("the try", || bar().contains("Keep these changes?"));
    click(&app.window, "KEEP");
    wait_for("keeping", || !bar().contains("Keep these changes?"));
    let s = screens();
    let left = s[1].active.unwrap();
    assert_eq!((left.mode, left.rotation, left.x), (Mode::new(1920, 1080, 60.0), Rotation::Left, 0));
    assert_eq!(s[0].active.unwrap().x, 1080, "the neighbour moved up");
    assert!(s[1].primary && !s[0].primary);
    let f = profiles::load().unwrap();
    assert_eq!(f.profiles.len(), 1);
    assert!(texts(&app.window).contains("In use"));

    // Duplicate, off, and the last screen can't go off.
    click(&row(app, "Use them to"), "DUPLICATE");
    assert!(!row(app, "Resolution").is_ancestor(&app.window) || texts(&row(app, "Resolution")).contains("share"));
    click(&row(app, "Use them to"), "EXTEND");
    click(&row(app, "Screen"), "一");
    click(&row(app, "Use this screen"), "OFF");
    click(&row(app, "Screen"), "二");
    assert!(texts(&row(app, "Use this screen")).contains("stays on"));
    click(&app.window, "DISCARD");

    // Names and profiles.
    let name = || find::<gtk::Entry>(&row(app, "Name"), |_| true)[0].clone();
    click(&row(app, "Screen"), "一");
    type_in(&name(), "Right");
    wait_for("the name", || profiles::load().unwrap().names.len() == 1);
    wait_for("the title", || texts(&app.window).contains("RIGHT"));
    let add = || find::<gtk::Entry>(&row(app, "Save the current layout as a profile"), |_| true)[0].clone();
    type_in(&add(), "Second");
    wait_for("saving", || profiles::load().unwrap().profiles.len() == 2);
    let old = profiles::load().unwrap().profiles[1].name.clone();
    let field = find::<gtk::Entry>(&app.window, |e| e.text() == old);
    type_in(&field[0], "Renamed");
    wait_for("renaming", || profiles::load().unwrap().profiles.iter().any(|p| p.name == "Renamed"));
    settle();
    let del = find::<gtk::Button>(&app.window, |b| texts(b) == "\u{f00d}");
    del[0].emit_clicked();
    wait_for("deleting", || profiles::load().unwrap().profiles.len() == 1);
}

fn file() -> Config {
    config::load().expect("config parses")
}

#[test]
#[ignore = "needs a display and XDG_CONFIG_HOME/XDG_STATE_HOME in a temp dir"]
fn every_control_writes_its_setting() {
    // SAFETY: before anything else runs.
    unsafe { std::env::set_var("PAPERSHELL_CONTROLLER", "fake") };
    for v in ["XDG_CONFIG_HOME", "XDG_STATE_HOME", "PAPERSHELL_SCREENS"] {
        assert!(std::env::var(v).is_ok_and(|d| d.starts_with("/tmp/")), "{v} must point into /tmp");
    }
    simulate_screens();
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

    displays(&app);

    // ── Audio ──
    app.go(Page::Audio);
    let before = file().audio.step;
    click(&row(&app, "Scroll step"), "+");
    assert_eq!(file().audio.step, before + 1);
    click(&row(&app, "Scroll step"), "−");
    click(&row(&app, "Highest volume"), "+");
    assert_eq!((file().audio.step, file().audio.max_volume), (before, 110));

    // ── Notifications ──
    app.go(Page::Notifications);
    click(&row(&app, "Screen"), "MAIN");
    let before = file().notifications.seconds;
    click(&row(&app, "Time on screen"), "+");
    click(&row(&app, "Over fullscreen apps"), "ON");
    let n = file().notifications;
    assert_eq!((n.monitor.as_str(), n.seconds, n.over_fullscreen), ("main", before + 1, true));

    // ── Controller ── (a made-up one; the real one is left alone)
    app.go(Page::Controller);
    click(&row(&app, "Light bar"), "COLOR");
    settle();
    let e = find::<gtk::Entry>(&row(&app, "Color"), |_| true)[0].clone();
    type_in(&e, "FF5A00");
    assert_eq!((file().controller.light.as_str(), file().controller.color.as_str()), ("color", "#ff5a00"));
    type_in(&e, "orange");
    assert!(e.has_css_class("bad"));
    click(&row(&app, "Brightness"), "−");
    click(&row(&app, "Lights under the touchpad"), "3");
    click(&row(&app, "Strength"), "−");
    click(&row(&app, "Right trigger"), "CLICK");
    settle();
    click(&row(&app, "Strength and start"), "+");
    click(&row(&app, "Hold on to these settings"), "ON");
    let c = file().controller;
    assert_eq!((c.brightness, c.player.as_str(), c.rumble, c.keep), (90, "3", 7, true));
    assert_eq!((c.right_trigger.effect.as_str(), c.right_trigger.strength, c.left_trigger.on()), ("click", 5, false));
    click(&row(&app, "Light bar"), "RAINBOW");
    settle();
    find::<gtk::Scale>(&row(&app, "Speed"), |_| true)[0].set_value(80.0);
    wait_for("the speed", || file().controller.rainbow_speed == 80);
    assert!(texts(&row(&app, "Speed")).contains("2.0 S"));
    click(&row(&app, "Light bar"), "SYSTEM");
    assert_eq!(file().controller.light, "system");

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

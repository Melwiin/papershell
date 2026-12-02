use std::path::PathBuf;
use std::process::Command;
use std::rc::Rc;

use gtk::{gio, glib};
use papershell_core::config;

use crate::app::App;
use crate::widgets::{button, mono, row, section};

const REPO: &str = "https://github.com/Melwiin/papershell";

fn log_path() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(|| "/tmp".into()).join("papershell.log")
}

/// First line of `cmd`'s output, without its own name in front.
fn version(cmd: &str, arg: &str) -> String {
    Command::new(cmd)
        .arg(arg)
        .output()
        .ok()
        .and_then(|o| String::from_utf8_lossy(&o.stdout).lines().next().map(str::to_owned))
        .map(|l| l.split(" (").next().unwrap_or_default().to_owned())
        .map(|l| l.trim_start_matches(cmd).trim().trim_start_matches('v').to_owned())
        .filter(|l| !l.is_empty())
        .unwrap_or_else(|| "not found".into())
}

pub fn build(app: &Rc<App>) -> Vec<gtk::Box> {
    let value = |s: &str| {
        let l = mono(s);
        gtk::prelude::WidgetExt::add_css_class(&l, "set-value");
        l
    };
    let gtk_v = format!("{}.{}.{}", gtk::major_version(), gtk::minor_version(), gtk::micro_version());
    let versions = [
        row("papershell", "", &value(env!("CARGO_PKG_VERSION"))),
        row("GTK", "", &value(&gtk_v)),
        row("bspwm", "", &value(&version("bspwm", "-v"))),
        row("picom", "", &value(&version("picom", "--version"))),
    ];

    let a = Rc::downgrade(app);
    let restart = button("RESTART", "btn-outline", move || {
        if let Some(a) = a.upgrade() {
            a.tell_shell(&["restart"]);
        }
    });
    let a = Rc::downgrade(app);
    let log = button("OPEN", "btn-outline", move || {
        if let Some(a) = a.upgrade() {
            a.open_path(&log_path());
        }
    });
    let shell = [
        row("Restart the shell", "Bar, panels and launcher come back in about a second. Your windows stay.", &restart),
        row("Log", &log_path().display().to_string(), &log),
    ];

    let a = Rc::downgrade(app);
    let open = button("OPEN", "btn-outline", move || {
        if let Some(a) = a.upgrade() {
            a.open_path(&config::path());
        }
    });
    let a = Rc::downgrade(app);
    let repo = button("OPEN", "btn-outline", move || {
        if let Some(a) = a.upgrade() {
            if let Err(e) = gio::AppInfo::launch_default_for_uri(REPO, gio::AppLaunchContext::NONE) {
                a.complain(&e.to_string());
            }
        }
    });
    let home = glib::home_dir().display().to_string();
    let files = [
        row("Config file", &config::path().display().to_string().replace(&home, "~"), &open),
        row("Source code", REPO.trim_start_matches("https://"), &repo),
    ];
    vec![section("SHELL", &shell), section("FILES", &files), section("VERSIONS", &versions)]
}

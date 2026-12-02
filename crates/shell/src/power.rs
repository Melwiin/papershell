//! Power: bar cell and session panel (lock, suspend, log out, reboot, shut down).
//!
//! Log out / reboot / shut down need a second click within a few seconds.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use gtk::{glib, prelude::*};

use crate::config::Power as PowerCfg;
use crate::theme::Palette;
use crate::util::run;

const CONFIRM_TIMEOUT: Duration = Duration::from_secs(3);
/// nf-fa-power_off (JetBrainsMono Nerd Font)
const POWER_GLYPH: &str = "\u{f011}";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Action {
    Lock,
    Suspend,
    Logout,
    Reboot,
    Shutdown,
}

impl Action {
    const ALL: [Action; 5] = [Action::Lock, Action::Suspend, Action::Logout, Action::Reboot, Action::Shutdown];

    fn label(self) -> &'static str {
        match self {
            Action::Lock => "LOCK",
            Action::Suspend => "SUSPEND",
            Action::Logout => "LOG OUT",
            Action::Reboot => "REBOOT",
            Action::Shutdown => "SHUT DOWN",
        }
    }
    fn needs_confirm(self) -> bool {
        matches!(self, Action::Logout | Action::Reboot | Action::Shutdown)
    }
}

fn hex(c: &str) -> String {
    format!("{}ff", c.trim_start_matches('#'))
}

/// i3lock-color arguments that match the current theme.
pub fn themed_lock_argv(p: &Palette) -> Vec<String> {
    let clear = "00000000".to_string();
    let mut v: Vec<String> = vec!["i3lock".into()];
    let mut opt = |k: &str, val: String| v.push(format!("--{k}={val}"));
    opt("color", hex(p.bg));
    opt("inside-color", clear.clone());
    opt("ring-color", hex(p.line));
    opt("line-color", clear.clone());
    opt("separator-color", clear.clone());
    opt("keyhl-color", hex(p.text));
    opt("bshl-color", hex(p.red));
    opt("insidever-color", clear.clone());
    opt("ringver-color", hex(p.text));
    opt("insidewrong-color", clear.clone());
    opt("ringwrong-color", hex(p.red));
    opt("verif-color", hex(p.text));
    opt("wrong-color", hex(p.red));
    opt("modif-color", hex(p.muted));
    opt("time-color", hex(p.text));
    opt("date-color", hex(p.muted));
    opt("layout-color", hex(p.muted));
    opt("time-font", "Inter".into());
    opt("date-font", "JetBrains Mono".into());
    opt("verif-font", "JetBrains Mono".into());
    opt("wrong-font", "JetBrains Mono".into());
    opt("time-size", "72".into());
    opt("date-size", "14".into());
    opt("verif-size", "12".into());
    opt("wrong-size", "12".into());
    opt("time-str", "%H:%M".into());
    opt("date-str", "%a %d %b".into());
    opt("verif-text", "CHECKING".into());
    opt("wrong-text", "WRONG".into());
    opt("noinput-text", "EMPTY".into());
    opt("lock-text", "LOCKING".into());
    opt("lockfailed-text", "LOCK FAILED".into());
    opt("radius", "120".into());
    opt("ring-width", "2".into());
    v.push("--clock".into());
    v.push("--indicator".into());
    v.push("--ignore-empty-password".into());
    v.push("--show-failed-attempts".into());
    v.push("--pass-media-keys".into());
    v.push("--pass-volume-keys".into());
    v
}

fn sh(cmd: &str) {
    run(&["sh", "-c", cmd]);
}

/// Carry out an action with the current config and theme.
pub fn perform(action: Action, cfg: &PowerCfg, palette: &Palette) {
    let lock = || {
        if cfg.lock.trim() == "themed" {
            let argv = themed_lock_argv(palette);
            let refs: Vec<&str> = argv.iter().map(String::as_str).collect();
            run(&refs);
        } else {
            sh(&cfg.lock);
        }
    };
    match action {
        Action::Lock => lock(),
        Action::Suspend => {
            if cfg.lock_on_suspend {
                lock();
                // Give the locker a moment to grab the screen before sleeping.
                let cmd = cfg.suspend.clone();
                glib::timeout_add_local_once(Duration::from_millis(600), move || sh(&cmd));
            } else {
                sh(&cfg.suspend);
            }
        }
        Action::Logout => sh(&cfg.logout),
        Action::Reboot => sh(&cfg.reboot),
        Action::Shutdown => sh(&cfg.shutdown),
    }
}

// ───────────────────────────── Bar cell ─────────────────────────────

pub fn cell(on_click: impl Fn(&gtk::Button) + 'static) -> gtk::Button {
    let b = gtk::Button::new();
    let icon = gtk::Label::new(Some(POWER_GLYPH));
    icon.add_css_class("icon");
    b.set_child(Some(&icon));
    b.add_css_class("cell");
    b.add_css_class("power");
    b.set_cursor_from_name(Some("pointer"));
    b.set_tooltip_text(Some("Session"));
    b.connect_clicked(on_click);
    b
}

// ───────────────────────────── Panel ─────────────────────────────

pub struct PowerPanel {
    pub widget: gtk::Box,
    subtitle: gtk::Label,
    rows: Vec<(Action, gtk::Button, gtk::Label)>,
    settings: gtk::Button,
    armed: RefCell<Option<(Action, glib::SourceId)>>,
}

fn mono(text: &str) -> gtk::Label {
    let l = gtk::Label::new(Some(text));
    l.add_css_class("label-mono");
    l
}

fn uptime() -> String {
    let secs = std::fs::read_to_string("/proc/uptime")
        .ok()
        .and_then(|s| s.split_whitespace().next()?.parse::<f64>().ok())
        .unwrap_or(0.0) as u64;
    let (d, h, m) = (secs / 86400, secs / 3600 % 24, secs / 60 % 60);
    if d > 0 { format!("{d}D {h}H") } else if h > 0 { format!("{h}H {m}M") } else { format!("{m}M") }
}

impl PowerPanel {
    /// `act` is called when an action is confirmed.
    pub fn new(act: impl Fn(Action) + 'static) -> Rc<Self> {
        let widget = gtk::Box::new(gtk::Orientation::Vertical, 0);
        widget.add_css_class("power-panel");

        let head = gtk::Box::new(gtk::Orientation::Vertical, 6);
        head.add_css_class("section");
        let t = mono("SESSION");
        t.add_css_class("section-title");
        t.set_xalign(0.0);
        let subtitle = gtk::Label::new(None);
        subtitle.add_css_class("device-name");
        subtitle.set_xalign(0.0);
        head.append(&t);
        head.append(&subtitle);
        widget.append(&head);

        let list = gtk::Box::new(gtk::Orientation::Vertical, 0);
        list.add_css_class("power-list");
        let mut rows = Vec::new();
        for a in Action::ALL {
            let b = gtk::Button::new();
            b.add_css_class("power-row");
            if a == Action::Shutdown {
                b.add_css_class("danger");
            }
            b.set_cursor_from_name(Some("pointer"));
            let l = mono(a.label());
            l.set_xalign(0.0);
            b.set_child(Some(&l));
            list.append(&b);
            rows.push((a, b, l));
        }
        let settings = gtk::Button::new();
        settings.add_css_class("power-row");
        settings.set_cursor_from_name(Some("pointer"));
        let l = mono("SETTINGS");
        l.set_xalign(0.0);
        settings.set_child(Some(&l));
        list.append(&settings);
        widget.append(&list);

        let panel = Rc::new(PowerPanel { widget, subtitle, rows, settings, armed: RefCell::new(None) });
        let act = Rc::new(act);
        for (a, b, _) in &panel.rows {
            let (a, weak, act) = (*a, Rc::downgrade(&panel), act.clone());
            b.connect_clicked(move |_| {
                let Some(p) = weak.upgrade() else { return };
                if !a.needs_confirm() || p.is_armed(a) {
                    p.disarm();
                    act(a);
                } else {
                    p.arm(a);
                }
            });
        }
        panel.refresh();
        panel
    }

    /// Called when SETTINGS is clicked.
    pub fn connect_settings(&self, f: impl Fn() + 'static) {
        self.settings.connect_clicked(move |_| f());
    }

    /// Update the header (called when the panel opens).
    pub fn refresh(&self) {
        let user = std::env::var("USER").unwrap_or_default();
        let host = glib::host_name();
        self.subtitle.set_text(&format!("{user}@{host} · up {}", uptime().to_lowercase()));
        self.disarm();
    }

    fn is_armed(&self, a: Action) -> bool {
        self.armed.borrow().as_ref().is_some_and(|(x, _)| *x == a)
    }

    fn arm(self: &Rc<Self>, a: Action) {
        self.disarm();
        for (x, b, l) in &self.rows {
            if *x == a {
                b.add_css_class("confirm");
                l.set_text(&format!("CLICK AGAIN TO {}", a.label()));
            }
        }
        let weak = Rc::downgrade(self);
        let id = glib::timeout_add_local_once(CONFIRM_TIMEOUT, move || {
            if let Some(p) = weak.upgrade() {
                p.armed.borrow_mut().take();
                p.reset_rows();
            }
        });
        *self.armed.borrow_mut() = Some((a, id));
    }

    pub fn disarm(&self) {
        if let Some((_, id)) = self.armed.borrow_mut().take() {
            id.remove();
        }
        self.reset_rows();
    }

    fn reset_rows(&self) {
        for (a, b, l) in &self.rows {
            b.remove_css_class("confirm");
            l.set_text(a.label());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lock_args_are_themed() {
        let v = themed_lock_argv(&crate::theme::PAPER);
        assert_eq!(v[0], "i3lock");
        assert!(v.contains(&"--color=f3f2eeff".to_string()));
        assert!(v.iter().all(|a| a == "i3lock" || a.starts_with("--")));
    }
}

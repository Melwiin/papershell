//! Live workspace state from `bspc subscribe report`.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::OsStr;
use std::time::{Duration, Instant};

use gtk::{gio, glib, prelude::*};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Desktop {
    pub name: String,
    /// The desktop currently shown on its monitor.
    pub focused: bool,
    pub occupied: bool,
    pub urgent: bool,
}

#[derive(Clone, Debug)]
pub struct MonitorReport {
    pub name: String,
    pub desktops: Vec<Desktop>,
}

/// Parse one report line, e.g. `WMDP-2:OI:fII:LT:TT:G:mDP-0:FVI:LT:TT:G`.
pub fn parse_report(line: &str) -> Vec<MonitorReport> {
    let line = line.trim_end().strip_prefix('W').unwrap_or(line);
    let mut out: Vec<MonitorReport> = Vec::new();
    for item in line.split(':') {
        let mut chars = item.chars();
        let Some(tag) = chars.next() else { continue };
        let value = chars.as_str();
        match tag {
            'M' | 'm' => out.push(MonitorReport { name: value.to_owned(), desktops: Vec::new() }),
            'O' | 'o' | 'F' | 'f' | 'U' | 'u' => {
                if let Some(mon) = out.last_mut() {
                    mon.desktops.push(Desktop {
                        name: value.to_owned(),
                        focused: tag.is_ascii_uppercase(),
                        occupied: matches!(tag, 'O' | 'o' | 'U' | 'u'),
                        urgent: matches!(tag, 'U' | 'u'),
                    });
                }
            }
            _ => {} // layout / state / flags — not shown yet
        }
    }
    out
}

/// Call `f` with every status report, forever. Reconnects if bspwm restarts.
pub fn subscribe<F: Fn(Vec<MonitorReport>) + 'static>(f: F) {
    watch(&["report"], move |line| f(parse_report(line)));
}

/// Call `f` whenever focus moves to another window or desktop. bspwm repeats
/// `node_focus` for a window that already has focus (fullscreen games trigger
/// it constantly); those repeats are filtered out.
pub fn on_focus_change<F: Fn() + 'static>(f: F) {
    let last = RefCell::new(FocusTracker::default());
    watch(&["node_focus", "desktop_focus"], move |line| {
        if last.borrow_mut().changed(line) {
            f();
        }
    });
}

/// The focused desktop and window, from focus events.
#[derive(Default)]
pub struct FocusTracker {
    desktop: String,
    node: String,
}

impl FocusTracker {
    /// Feed a `node_focus`/`desktop_focus` line; true if focus really moved.
    pub fn changed(&mut self, line: &str) -> bool {
        let f: Vec<&str> = line.split_whitespace().collect();
        let (desk, node) = match f.as_slice() {
            ["node_focus", _mon, desk, node] => (*desk, Some(*node)),
            ["desktop_focus", _mon, desk] => (*desk, None),
            _ => return false,
        };
        let mut moved = desk != self.desktop;
        self.desktop = desk.to_owned();
        if let Some(n) = node {
            moved |= n != self.node;
            self.node = n.to_owned();
        }
        moved
    }
}

/// Keep windows on their own desktop when they re-create themselves.
///
/// Proton/Wine games withdraw their window when bspwm hides their desktop
/// (it marks them Iconic) and map it again ~100 ms later. bspwm sees a new
/// window and puts it on the focused desktop, so the game seems to follow you
/// around. If the same window comes back within a few seconds on another
/// desktop, send it home (without following it).
pub fn keep_windows_home() {
    let homing = RefCell::new(Homing::default());
    watch(&["node_remove", "node_add"], move |line| {
        if let Some((node, desk)) = homing.borrow_mut().on_event(line, Instant::now()) {
            eprintln!("papershell: window {node} re-mapped elsewhere, sending it back to {desk}");
            crate::util::run(&["bspc", "node", &node, "-d", &desk]);
        }
    });
}

/// Remembers where recently removed windows lived.
#[derive(Default)]
pub struct Homing {
    gone: HashMap<String, (String, Instant)>,
}

impl Homing {
    const WINDOW: Duration = Duration::from_secs(3);

    /// Feed a `node_remove`/`node_add` line; returns (node, desktop) to send back.
    pub fn on_event(&mut self, line: &str, now: Instant) -> Option<(String, String)> {
        self.gone.retain(|_, (_, t)| now.duration_since(*t) < Self::WINDOW);
        let f: Vec<&str> = line.split_whitespace().collect();
        match f.as_slice() {
            ["node_remove", _mon, desk, node] => {
                self.gone.insert(node.to_string(), (desk.to_string(), now));
                None
            }
            ["node_add", _mon, desk, _ip, node] => {
                let (home, _) = self.gone.remove(*node)?;
                (home != *desk).then(|| (node.to_string(), home))
            }
            _ => None,
        }
    }
}

/// Run `bspc subscribe <events>` and feed every line to `f`, reconnecting on exit.
fn watch<F: Fn(&str) + 'static>(events: &'static [&'static str], f: F) {
    glib::spawn_future_local(async move {
        loop {
            if let Err(e) = read_lines(events, &f).await {
                eprintln!("papershell: bspc subscribe {events:?}: {e}");
            }
            glib::timeout_future_seconds(1).await;
        }
    });
}

async fn read_lines(events: &[&str], f: &impl Fn(&str)) -> Result<(), glib::Error> {
    let mut argv = vec![OsStr::new("bspc"), OsStr::new("subscribe")];
    argv.extend(events.iter().map(OsStr::new));
    let proc = gio::Subprocess::newv(&argv, gio::SubprocessFlags::STDOUT_PIPE)?;
    crate::util::track(&proc);
    let stdout = proc.stdout_pipe().expect("stdout is piped");
    let reader = gio::DataInputStream::new(&stdout);
    let result = async {
        while let Some(line) = reader.read_line_utf8_future(glib::Priority::DEFAULT).await? {
            f(&line);
        }
        Ok(())
    }
    .await;
    crate::util::untrack(&proc);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn focus_repeats_are_not_changes() {
        let mut t = FocusTracker::default();
        assert!(t.changed("node_focus 0x2 0x7 0xA"));
        assert!(!t.changed("node_focus 0x2 0x7 0xA"));
        assert!(t.changed("node_focus 0x2 0x7 0xB"));
        assert!(t.changed("desktop_focus 0x2 0x8"));
        assert!(!t.changed("node_focus 0x2 0x8 0xB"));
    }

    #[test]
    fn sends_remapped_window_home() {
        let mut h = Homing::default();
        let t = Instant::now();
        assert_eq!(h.on_event("node_remove 0x2 0x8 0x7C00001", t), None);
        assert_eq!(
            h.on_event("node_add 0x2 0x7 0x2000004 0x7C00001", t + Duration::from_millis(100)),
            Some(("0x7C00001".into(), "0x8".into()))
        );
        // Same desktop, or too late: leave it alone.
        h.on_event("node_remove 0x2 0x8 0xA", t);
        assert_eq!(h.on_event("node_add 0x2 0x8 0x1 0xA", t), None);
        h.on_event("node_remove 0x2 0x8 0xB", t);
        assert_eq!(h.on_event("node_add 0x2 0x7 0x1 0xB", t + Duration::from_secs(5)), None);
    }

    #[test]
    fn parses_two_monitors() {
        let r = parse_report("WMDP-2:OI:fII:uIII:LT:TT:G:mDP-0:FVI:oVII:LM:TF:G\n");
        assert_eq!(r.len(), 2);
        assert_eq!(r[0].name, "DP-2");
        assert_eq!(r[0].desktops.len(), 3);
        assert!(r[0].desktops[0].focused && r[0].desktops[0].occupied);
        assert!(!r[0].desktops[1].focused && !r[0].desktops[1].occupied);
        assert!(r[0].desktops[2].urgent);
        assert_eq!(r[1].name, "DP-0");
        assert!(r[1].desktops[0].focused && !r[1].desktops[0].occupied);
        assert!(r[1].desktops[1].occupied);
    }
}

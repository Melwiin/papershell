//! Tells what went wrong with the drives at startup. Once: not again after a reload.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use gtk::{gio, glib};
use papershell_core::hotreload;
use papershell_core::storage::startup::{self, List, Outcome, Report, Result as Went, Trouble, Want};

use crate::connections::alerts::note;
use crate::notifications::model::{Notification, Urgency};

pub const ACTION: &str = "papershell:storage";

/// What was told in this session.
fn told_path() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?).join("papershell-drives.json"))
}

fn words(o: &Outcome, want: Want) -> Option<(String, String)> {
    let name = if o.name.is_empty() { "A drive" } else { &o.name };
    let repair = match o.trouble {
        Some(Trouble::Hibernated) | None => "",
        Some(_) => " A repair may help.",
    };
    Some(match o.result {
        Went::Mounted => return None,
        Went::ReadOnly if want == Want::ReadOnly => return None,
        Went::ReadOnly => (format!("{name} is read-only"), format!("{}{repair}", o.why)),
        Went::Failed => (format!("{name} wasn't mounted"), format!("{}{repair}", o.why)),
        Went::Missing => (format!("{name} isn't connected"), "It's on the list of drives to mount at startup.".into()),
        Went::Late => (format!("{name} took too long"), "It was left alone, so that it doesn't hold anything up.".into()),
    })
}

/// What's new since the last time.
fn fresh(now: &Report, told: &Report, list: &List) -> Vec<Notification> {
    now.drives
        .iter()
        .filter(|o| told.of(&o.uuid).is_none_or(|t| (t.result, &t.why) != (o.result, &o.why)))
        .filter_map(|o| {
            let (title, body) = words(o, list.want(&o.uuid))?;
            let mut n = note("Storage", "\u{f0a0}", ACTION, &format!("drive {}", o.uuid), &title, &body);
            if o.result == Went::Missing {
                n.urgency = Urgency::Low;
            }
            Some(n)
        })
        .collect()
}

pub struct Drives {
    _watch: RefCell<Vec<gio::FileMonitor>>,
}

impl Drives {
    pub fn start(on: impl Fn() -> bool + 'static, tell: impl Fn(Notification) + 'static) -> Rc<Self> {
        let look = Rc::new(move || {
            let now = Report::load(&startup::report_path());
            let Some(p) = told_path() else { return };
            let told = Report::load(&p);
            if now == told {
                return;
            }
            let list = List::load(&startup::list_path()).unwrap_or_default();
            if on() {
                fresh(&now, &told, &list).into_iter().for_each(&tell);
            }
            if let Ok(s) = serde_json::to_string(&now) {
                let _ = std::fs::write(p, s);
            }
        });
        let d = Rc::new(Drives { _watch: RefCell::default() });
        let l = look.clone();
        d._watch.borrow_mut().extend(hotreload::watch(&startup::report_path(), Duration::from_millis(300), move || l()));
        // The service may be done before us, or a while after.
        for s in [4, 15, 45] {
            let l = look.clone();
            glib::timeout_add_seconds_local_once(s, move || l());
        }
        d
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn o(uuid: &str, result: Went, why: &str, trouble: Option<Trouble>) -> Outcome {
        Outcome { uuid: uuid.into(), name: uuid.to_uppercase(), result, why: why.into(), at: String::new(), trouble }
    }

    #[test]
    fn what_is_told() {
        let mut list = List::default();
        for (u, w) in [("a", Want::On), ("b", Want::ReadOnly), ("c", Want::On), ("d", Want::On), ("e", Want::On)] {
            list.set(u, u, "me", w);
        }
        let now = Report {
            drives: vec![
                o("a", Went::Mounted, "", None),
                o("b", Went::ReadOnly, "", None),
                o("c", Went::ReadOnly, "Windows marked it for a check.", Some(Trouble::Marked)),
                o("d", Went::ReadOnly, "Windows is hibernated.", Some(Trouble::Hibernated)),
                o("e", Went::Missing, "x", None),
            ],
        };
        let all = fresh(&now, &Report::default(), &list);
        let t: Vec<_> = all.iter().map(|n| (n.title.as_str(), n.body.as_str())).collect();
        assert_eq!(t[0], ("C is read-only", "Windows marked it for a check. A repair may help."));
        assert_eq!(t[1], ("D is read-only", "Windows is hibernated."));
        assert_eq!((t[2].0, all[2].urgency, t.len()), ("E isn't connected", Urgency::Low, 3));
        assert_eq!(all[0].actions[0].id, ACTION);
        // Not again; but when it's something else.
        assert!(fresh(&now, &now, &list).is_empty());
        let mut later = now.clone();
        later.put(o("c", Went::Failed, "The drive has read errors.", None));
        assert_eq!(fresh(&later, &now, &list).len(), 1);
    }
}

//! Bluetooth as you want it when the computer starts.
//!
//! BlueZ always switches it on. So once per start of BlueZ (a hot reload of ours
//! doesn't count) it's set as configured; after that, what people choose is noted.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use gtk::glib;
use papershell_core::bluetooth::{Bluetooth, State as Now};
use papershell_core::state::State;

/// A change has to last that long to count (BlueZ also switches off while it ends).
const LASTS: Duration = Duration::from_secs(3);

/// Gone with the session, so a new one starts over.
fn marker() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?).join("papershell-bluetooth"))
}

/// What to switch it to, if anything.
fn wanted(start: &str, last: Option<bool>) -> Option<bool> {
    match start {
        "on" => Some(true),
        "off" => Some(false),
        "last" => last,
        _ => None,
    }
}

pub fn follow(bt: &Rc<Bluetooth>, start: impl Fn() -> String + 'static) {
    let round = Rc::new(Cell::new(0u32));
    let seen = Cell::new(None);
    let weak = Rc::downgrade(bt);
    bt.connect(move |st: &Now| {
        let Some(bt) = weak.upgrade() else { return };
        let (Some(a), Some(owner)) = (&st.adapter, bt.owner()) else { return };
        let Some(file) = marker() else { return };
        if std::fs::read_to_string(&file).ok().as_deref() != Some(&owner) {
            if let Err(e) = std::fs::write(&file, &owner) {
                eprintln!("papershell: {}: {e}", file.display());
                return;
            }
            // Just started by hand? Then it's meant to be on.
            if !bt.started_here() {
                if let Some(on) = wanted(&start(), State::load().bluetooth_on).filter(|on| *on != a.on) {
                    bt.set_on(on);
                }
            }
            seen.set(None);
            return;
        }
        if seen.replace(Some(a.on)) == Some(a.on) {
            return;
        }
        let mine = round.get() + 1;
        round.set(mine);
        let (w, round, on) = (Rc::downgrade(&bt), round.clone(), a.on);
        glib::timeout_add_local_once(LASTS, move || {
            let still = w.upgrade().is_some_and(|b| b.state().adapter.is_some_and(|a| a.on == on));
            let mut s = State::load();
            if round.get() == mine && still && s.bluetooth_on != Some(on) {
                s.bluetooth_on = Some(on);
                s.save();
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::wanted;

    #[test]
    fn at_start() {
        assert_eq!([wanted("on", None), wanted("off", Some(true)), wanted("last", Some(false))], [Some(true), Some(false), Some(false)]);
        assert_eq!((wanted("last", None), wanted("whatever", Some(true))), (None, None));
    }
}

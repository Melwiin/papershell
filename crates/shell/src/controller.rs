//! Tells PlayStation 5 controllers what the config says: when one is
//! connected, and when the config changes.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use gtk::glib;

use crate::config::Controller as Settings;
use papershell_core::controller::{self, Found};

const LOOK_EVERY: u32 = 2; // seconds
/// With `keep`, every how many looks.
const KEEP_EVERY: u32 = 2;
/// For the colour that follows the battery.
const BATTERY_EVERY: u32 = 30;

pub struct Controllers {
    config: Box<dyn Fn() -> Settings>,
    /// What each was last told, by its place in sysfs (new on every connection).
    told: RefCell<HashMap<std::path::PathBuf, Settings>>,
}

impl Controllers {
    pub fn start(config: impl Fn() -> Settings + 'static) -> Rc<Self> {
        let c = Rc::new(Controllers { config: Box::new(config), told: RefCell::default() });
        let (weak, looks) = (Rc::downgrade(&c), std::cell::Cell::new(0u32));
        glib::timeout_add_seconds_local(LOOK_EVERY, move || {
            let Some(c) = weak.upgrade() else { return glib::ControlFlow::Break };
            looks.set(looks.get().wrapping_add(1));
            c.look(looks.get());
            glib::ControlFlow::Continue
        });
        c
    }

    fn look(&self, n: u32) {
        let found = controller::find();
        self.told.borrow_mut().retain(|k, _| found.iter().any(|f| f.sys == *k));
        if found.is_empty() {
            return;
        }
        let new = (self.config)();
        for f in found {
            let old = self.told.borrow().get(&f.sys).cloned();
            let again = (new.keep && n % KEEP_EVERY == 0) || (new.light == "battery" && n % BATTERY_EVERY == 0);
            if old.as_ref() != Some(&new) || again {
                self.tell(&f, &new, old);
            }
        }
    }

    fn tell(&self, f: &Found, new: &Settings, old: Option<Settings>) {
        // Not there yet, or no permission (yet): the next look tries again.
        if let Err(e) = f.apply(new, old.as_ref()) {
            if old.is_some() {
                eprintln!("papershell: controller: {e}");
            }
            return;
        }
        self.told.borrow_mut().insert(f.sys.clone(), new.clone());
    }
}

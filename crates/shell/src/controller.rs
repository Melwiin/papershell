//! Tells PlayStation 5 controllers what the config says: when one is
//! connected, and when the config changes.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use gtk::glib;

use crate::config::Controller as Settings;
use papershell_core::controller::{self, Bus, Found, rainbow, report};

const LOOK_EVERY: u32 = 2; // seconds
/// With `keep`, every how many looks.
const KEEP_EVERY: u32 = 2;
/// For the colour that follows the battery.
const BATTERY_EVERY: u32 = 30;

pub struct Controllers {
    config: Box<dyn Fn() -> Settings>,
    /// What each was last told, by its place in sysfs (new on every connection).
    told: RefCell<HashMap<std::path::PathBuf, Settings>>,
    rainbows: RefCell<HashMap<std::path::PathBuf, Rainbow>>,
}

impl Controllers {
    pub fn start(config: impl Fn() -> Settings + 'static) -> Rc<Self> {
        let c = Rc::new(Controllers { config: Box::new(config), told: RefCell::default(), rainbows: RefCell::default() });
        let (weak, looks) = (Rc::downgrade(&c), std::cell::Cell::new(0u32));
        glib::timeout_add_seconds_local(LOOK_EVERY, move || {
            let Some(c) = weak.upgrade() else { return glib::ControlFlow::Break };
            looks.set(looks.get().wrapping_add(1));
            c.look(looks.get());
            glib::ControlFlow::Continue
        });
        c
    }

    /// The config may have changed.
    pub fn refresh(&self) {
        self.look(1);
    }

    fn look(&self, n: u32) {
        let found = controller::find();
        self.told.borrow_mut().retain(|k, _| found.iter().any(|f| f.sys == *k));
        self.rainbows.borrow_mut().retain(|k, r| found.iter().any(|f| f.sys == *k) && !r.ended());
        if found.is_empty() {
            return;
        }
        let new = (self.config)();
        for f in found {
            // Before anything else is set, or it would paint over it.
            self.rainbow(&f, &new);
            let old = self.told.borrow().get(&f.sys).cloned();
            let again = (new.keep && n % KEEP_EVERY == 0) || (new.light == "battery" && n % BATTERY_EVERY == 0);
            if old.as_ref() != Some(&new) || again {
                self.tell(&f, &new, old);
            }
        }
    }

    fn rainbow(&self, f: &Found, s: &Settings) {
        let mut all = self.rainbows.borrow_mut();
        if s.light != "rainbow" {
            all.remove(&f.sys);
            return;
        }
        let r = all.entry(f.sys.clone()).or_insert_with(|| Rainbow::start(f.clone()));
        r.speed.store(s.rainbow_speed, Relaxed);
        r.brightness.store(s.brightness, Relaxed);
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

/// Colours going round, on a thread of its own: writing waits for the controller.
struct Rainbow {
    speed: Arc<AtomicU32>,
    brightness: Arc<AtomicU32>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Rainbow {
    fn start(f: Found) -> Self {
        let speed = Arc::new(AtomicU32::new(50));
        let brightness = Arc::new(AtomicU32::new(100));
        let stop = Arc::new(AtomicBool::new(false));
        // Bluetooth has less room.
        let pause = Duration::from_millis(if f.bus == Bus::Usb { 16 } else { 50 });
        let (sp, br, st) = (speed.clone(), brightness.clone(), stop.clone());
        let thread = thread::spawn(move || {
            let Ok(mut lamp) = f.lamp() else { return };
            let mut phase = rainbow::Phase::new(rainbow::period(sp.load(Relaxed)));
            let (mut last, mut shown) = (Instant::now(), None);
            while !st.load(Relaxed) {
                let now = Instant::now();
                let h = phase.advance(now - last, rainbow::period(sp.load(Relaxed)));
                last = now;
                let rgb = report::dimmed(rainbow::hue(h), br.load(Relaxed));
                // Unplugged: whoever looks next starts a new one.
                if shown != Some(rgb) && lamp.set(rgb).is_err() {
                    return;
                }
                shown = Some(rgb);
                thread::sleep(pause);
            }
        });
        Rainbow { speed, brightness, stop, thread: Some(thread) }
    }

    fn ended(&self) -> bool {
        self.thread.as_ref().is_none_or(JoinHandle::is_finished)
    }
}

impl Drop for Rainbow {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
        // At most one colour away.
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

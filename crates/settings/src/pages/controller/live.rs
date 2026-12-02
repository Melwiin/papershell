//! Reads the controller on a thread while the page is open.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use papershell_core::controller::{self, Found, report::Input};

#[derive(Clone, Copy, Debug, Default)]
pub struct Snapshot {
    pub input: Input,
    /// Reports per second, and the longest wait between two, in ms.
    pub rate: Option<(f64, f64)>,
}

pub struct Live {
    shared: Arc<Mutex<Snapshot>>,
    stop: Arc<AtomicBool>,
}

impl Live {
    pub fn start(found: &Found) -> Live {
        let shared = Arc::new(Mutex::new(Snapshot::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let (out, end, found) = (shared.clone(), stop.clone(), found.clone());
        std::thread::spawn(move || {
            let Ok(mut f) = found.open_to_read() else { return };
            let mut buf = [0; 128];
            let (mut since, mut last, mut count, mut longest) = (Instant::now(), Instant::now(), 0u32, Duration::ZERO);
            // It sends all the time, so this ends soon after `stop`; unplugging is an error.
            while !end.load(Ordering::Relaxed) {
                let Ok(read) = controller::next(&mut f, &mut buf) else { break };
                let Some(input) = read else { continue };
                let now = Instant::now();
                if count > 0 {
                    longest = longest.max(now - last);
                }
                (last, count) = (now, count + 1);
                let mut s = out.lock().unwrap_or_else(|e| e.into_inner());
                s.input = input;
                let span = now - since;
                if span >= Duration::from_secs(1) {
                    s.rate = Some((count as f64 / span.as_secs_f64(), longest.as_secs_f64() * 1000.0));
                    (since, count, longest) = (now, 0, Duration::ZERO);
                }
            }
            *out.lock().unwrap_or_else(|e| e.into_inner()) = Snapshot::default();
        });
        Live { shared, stop }
    }

    pub fn now(&self) -> Snapshot {
        *self.shared.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

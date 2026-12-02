//! Hot reload.
//!
//! * **CSS** — if the source `src/style.css` exists on this machine, the shell
//!   reads it from disk and re-applies it the moment it is saved. No rebuild.
//! * **Code** — the shell watches its own executable. When `cargo build --release`
//!   replaces it, the new binary is probed (`papershell probe`) and, if it starts,
//!   the running process `exec`s into it. Same PID, same parent (bspwm), so the
//!   shell never ends up inside whatever terminal or sandbox ran the build.

use std::cell::RefCell;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use gtk::{gio, glib, prelude::*};

/// `src/style.css` of the checkout this binary was built from.
const CSS_SOURCE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/src/style.css");

/// The CSS source file, if it is present (i.e. we're on the dev machine).
pub fn css_source() -> Option<PathBuf> {
    let p = PathBuf::from(CSS_SOURCE);
    p.is_file().then_some(p)
}

/// Watch `path` and call `f` once things settle (`debounce` after the last event).
/// Keep the returned monitor alive for as long as you want events.
pub fn watch(path: &Path, debounce: Duration, f: impl Fn() + 'static) -> Option<gio::FileMonitor> {
    let file = gio::File::for_path(path);
    let monitor = match file.monitor_file(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("papershell: cannot watch {}: {e}", path.display());
            return None;
        }
    };
    let pending: Rc<RefCell<Option<glib::SourceId>>> = Rc::default();
    let f = Rc::new(f);
    monitor.connect_changed(move |_, _, _, event| {
        use gio::FileMonitorEvent as E;
        if !matches!(
            event,
            E::Changed | E::ChangesDoneHint | E::Created | E::MovedIn | E::Renamed | E::AttributeChanged
        ) {
            return;
        }
        if let Some(id) = pending.borrow_mut().take() {
            id.remove();
        }
        let pending2 = pending.clone();
        let f = f.clone();
        let id = glib::timeout_add_local_once(debounce, move || {
            pending2.borrow_mut().take(); // this source is done; don't remove it twice
            f();
        });
        *pending.borrow_mut() = Some(id);
    });
    Some(monitor)
}

/// Path of the running executable (resolved once, before any rebuild replaces it).
pub fn current_exe() -> Option<PathBuf> {
    let p = std::env::current_exe().ok()?;
    // After a rebuild /proc/self/exe reads "... (deleted)"; strip that.
    let s = p.to_string_lossy();
    Some(PathBuf::from(s.strip_suffix(" (deleted)").unwrap_or(&s).to_owned()))
}

/// Does the binary at `exe` start at all? Guards against exec'ing a half-written file.
pub fn probe(exe: &Path) -> bool {
    std::process::Command::new(exe)
        .arg("probe")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// Replace this process with `exe`, keeping our arguments. Only returns on failure.
pub fn reexec(exe: &Path) {
    eprintln!("papershell: restarting into {}", exe.display());
    let err = std::process::Command::new(exe).args(std::env::args_os().skip(1)).exec();
    eprintln!("papershell: reload failed: {err}");
}

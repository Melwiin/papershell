use std::path::PathBuf;

use gtk::gio;

pub fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| "/".into())
}

/// Fire-and-forget a command. GSubprocess reaps the child, so no zombies.
pub fn run(argv: &[&str]) {
    let args: Vec<&std::ffi::OsStr> = argv.iter().map(std::ffi::OsStr::new).collect();
    if let Err(e) = gio::Subprocess::newv(&args, gio::SubprocessFlags::NONE) {
        eprintln!("papershell: failed to run {argv:?}: {e}");
    }
}

/// A papershell program: next to the running one (dev builds, packages), else
/// whatever is on PATH.
pub fn program(name: &str) -> PathBuf {
    crate::hotreload::current_exe()
        .map(|p| p.with_file_name(name))
        .filter(|p| p.is_file())
        .unwrap_or_else(|| PathBuf::from(name))
}

/// Start the settings app, detached: it outlives the shell and its hot reloads.
/// A second start focuses the open window instead (single instance).
pub fn open_settings(page: Option<&str>) {
    let exe = program("papershell-settings");
    let mut argv = vec!["setsid", "-f"];
    let exe = exe.to_string_lossy();
    argv.push(&exe);
    argv.extend(page);
    run(&argv);
}

thread_local! {
    /// Long-running children (`bspc subscribe`, `pactl subscribe`, ...).
    static CHILDREN: std::cell::RefCell<Vec<gio::Subprocess>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Remember a long-running child so `kill_tracked` can stop it.
pub fn track(p: &gio::Subprocess) {
    CHILDREN.with(|c| c.borrow_mut().push(p.clone()));
}

pub fn untrack(p: &gio::Subprocess) {
    CHILDREN.with(|c| c.borrow_mut().retain(|x| x != p));
}

/// Stop and reap every tracked child (before a hot-reload exec, so none are orphaned).
pub fn kill_tracked() {
    CHILDREN.with(|c| {
        for p in c.borrow_mut().drain(..) {
            p.force_exit();
            let _ = p.wait(gio::Cancellable::NONE);
        }
    });
}

/// Log `label` if it took longer than one frame at 144 Hz (~7 ms).
pub fn log_slow(label: &str, start: std::time::Instant, detail: impl std::fmt::Display) {
    let ms = start.elapsed().as_secs_f64() * 1000.0;
    if ms > 7.0 {
        eprintln!("papershell: slow {label}: {ms:.1} ms {detail}");
    }
}

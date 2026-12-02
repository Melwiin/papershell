//! Talking to the running shell.

use std::ffi::OsString;

use gtk::{gio, glib};
use papershell_core::util;

pub const BUS_NAME: &str = "dev.papershell.Shell";

/// Run `papershell <args>` and report what went wrong, if anything.
pub fn command(args: &[&str], done: impl FnOnce(Result<(), String>) + 'static) {
    command_with(args, None, done);
}

/// The same, with something to read on its standard input.
pub fn command_with(args: &[&str], input: Option<String>, done: impl FnOnce(Result<(), String>) + 'static) {
    let mut argv: Vec<OsString> = vec![util::program("papershell").into()];
    argv.extend(args.iter().map(OsString::from));
    glib::spawn_future_local(async move {
        let argv: Vec<&std::ffi::OsStr> = argv.iter().map(OsString::as_os_str).collect();
        let mut flags = gio::SubprocessFlags::STDOUT_SILENCE | gio::SubprocessFlags::STDERR_PIPE;
        if input.is_some() {
            flags |= gio::SubprocessFlags::STDIN_PIPE;
        }
        let result = match gio::Subprocess::newv(&argv, flags) {
            Err(e) => Err(e.to_string()),
            Ok(p) => match p.communicate_utf8_future(input).await {
                Err(e) => Err(e.to_string()),
                Ok(_) if p.is_successful() => Ok(()),
                Ok((_, err)) => Err(err.map(|e| e.trim().to_owned()).filter(|e| !e.is_empty()).unwrap_or("papershell failed".into())),
            },
        };
        done(result);
    });
}

/// Call `f` now and whenever the shell starts or stops.
pub fn watch(f: impl Fn(bool) + Clone + Send + Sync + 'static) -> gio::WatcherId {
    let g = f.clone();
    gio::bus_watch_name(
        gio::BusType::Session,
        BUS_NAME,
        gio::BusNameWatcherFlags::NONE,
        move |_, _, _| f(true),
        move |_, _| g(false),
    )
}

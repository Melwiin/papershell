//! papershell-drives — mounts the chosen drives at startup. Runs as root.
//!
//! Usage:
//!   papershell-drives mount               mount what's on the list (the service)
//!   papershell-drives set UUID off|ro|rw  change the list, for whoever asks (through pkexec)
//!   papershell-drives repair UUID         repair a drive, for whoever asks (through pkexec)
//!   papershell-drives check               does it start at all?
//!
//! It can't keep the computer from starting: nothing waits for it, it gives up after
//! a while, and it always ends well. /etc/fstab is never touched.

mod mount;
mod ntfs;
mod repair;
#[cfg(test)]
mod tests;

use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

use gtk::gio;
use papershell_core::bus;
use papershell_core::storage::startup::{Entry, LIST, List, REPORT, Report, Want, tidy, uuid_ok};

use mount::{Found, Tools};
use repair::Kit;

/// For a single drive to appear, and for udisks to answer.
const APPEAR: Duration = Duration::from_secs(10);
const LIMIT: i32 = 20_000;
/// For everything.
const PATIENCE: Duration = Duration::from_secs(40);

pub struct Files {
    pub list: PathBuf,
    pub report: PathBuf,
}

/// Next to the file, then renamed: never half a file. Readable for everybody.
fn write(p: &Path, text: &str) -> Result<(), String> {
    use std::io::Write;
    let why = |e: std::io::Error| format!("{}: {e}", p.display());
    let dir = p.parent().ok_or("no folder")?;
    std::fs::create_dir_all(dir).map_err(why)?;
    let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o755));
    let tmp = p.with_extension("new");
    let _ = std::fs::remove_file(&tmp);
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o644).open(&tmp).map_err(why)?;
    f.write_all(text.as_bytes()).and_then(|_| f.sync_all()).map_err(why)?;
    let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o644));
    std::fs::rename(&tmp, p).map_err(why)
}

fn tools() -> Result<Tools, String> {
    // The real bus, whatever the environment says.
    let flags = gio::DBusConnectionFlags::AUTHENTICATION_CLIENT | gio::DBusConnectionFlags::MESSAGE_BUS_CONNECTION;
    let conn = gio::DBusConnection::for_address_sync("unix:path=/run/dbus/system_bus_socket", flags, None, gio::Cancellable::NONE)
        .map_err(|e| bus::message(&e))?;
    conn.set_exit_on_close(false);
    Ok(Tools { conn, probe: "/usr/bin/ntfs-3g.probe".into(), appear: APPEAR, limit: LIMIT })
}

/// Mount everything on the list, and write down how it went.
fn mount_all(t: &Tools, f: &Files, patience: Duration) -> Result<Report, String> {
    let list = List::load(&f.list)?;
    let report = Report { drives: mount::all(t, &list.drives, patience) };
    for o in &report.drives {
        println!("{}: {:?} {} {}", o.name, o.result, o.at, o.why);
    }
    write(&f.report, &serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?)?;
    Ok(report)
}

/// Change the list. Switched on, the drive is mounted right away.
fn set(t: &Tools, f: &Files, user: &str, uuid: &str, want: Want) -> Result<(), String> {
    if !uuid_ok(uuid) {
        return Err("that isn't a drive's id".into());
    }
    let mut list = List::load(&f.list)?;
    let mut name = String::new();
    if want != Want::Off {
        match mount::find(&mount::volumes(t)?, uuid) {
            Found::None => return Err("that drive isn't there".into()),
            Found::Several => return Err("two drives have the same id".into()),
            Found::One(v) => {
                if let Some(why) = mount::refuse(&v) {
                    return Err(why.into());
                }
                if v.windows && want == Want::On {
                    return Err("Windows' own partition is only mounted to read".into());
                }
                name = tidy(&v.name());
            }
        }
    }
    list.set(uuid, &name, user, want);
    write(&f.list, &list.text())?;
    let mut report = Report::load(&f.report);
    match list.drives.iter().find(|d| d.uuid == uuid) {
        Some(e) => report.put(mount::one(t, e)),
        None => report.drives.retain(|o| o.uuid != uuid),
    }
    write(&f.report, &serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?)
}

/// Repair a drive and mount it again: as on the list, or for writing.
fn mend(kit: &Kit, t: &Tools, f: &Files, user: &str, uuid: &str) -> Result<(), String> {
    if !uuid_ok(uuid) {
        return Err("that isn't a drive's id".into());
    }
    let list = List::load(&f.list)?;
    let e = list.drives.iter().find(|d| d.uuid == uuid).cloned().unwrap_or_else(|| Entry {
        uuid: uuid.into(),
        name: String::new(),
        user: user.into(),
        read_only: false,
    });
    let (r, outcome) = repair::one(kit, t, &e);
    if let Some(o) = outcome {
        let mut report = Report::load(&f.report);
        report.put(o);
        write(&f.report, &serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?)?;
    }
    r
}

/// Who asked: pkexec says so.
fn asked_by(uid: Option<String>, passwd: &str) -> Option<String> {
    let uid = uid?;
    let number: u32 = uid.parse().ok()?;
    let line = passwd.lines().find(|l| l.split(':').nth(2) == Some(&uid))?;
    (number >= 1000).then(|| line.split(':').next().unwrap_or_default().to_owned()).filter(|n| !n.is_empty())
}

fn person() -> Result<String, String> {
    let passwd = std::fs::read_to_string("/etc/passwd").map_err(|e| e.to_string())?;
    let uid = std::env::var("PKEXEC_UID").or_else(|_| std::env::var("SUDO_UID")).ok();
    asked_by(uid, &passwd).ok_or_else(|| "run it through pkexec".into())
}

fn run(args: &[String]) -> Result<(), String> {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    let files = Files { list: LIST.into(), report: REPORT.into() };
    match words[..] {
        ["check"] => {
            println!("papershell-drives {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        ["mount"] => {
            // Never a failed service: how it went is in the report.
            if let Err(e) = tools().and_then(|t| mount_all(&t, &files, PATIENCE)) {
                eprintln!("papershell-drives: {e}");
            }
            // Threads that still wait for a drive end with us.
            std::process::exit(0);
        }
        ["set", uuid, want] => {
            let want = Want::parse(want).ok_or("off, ro or rw?")?;
            set(&tools()?, &files, &person()?, uuid, want)
        }
        ["repair", uuid] => mend(&Kit { bin: "/usr/bin".into() }, &tools()?, &files, &person()?, uuid),
        _ => Err("usage: papershell-drives mount | set UUID off|ro|rw | repair UUID | check".into()),
    }
}

fn main() -> std::process::ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("papershell-drives: {e}");
            std::process::ExitCode::FAILURE
        }
    }
}

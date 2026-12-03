//! Repairing one drive, when somebody asks for it. Looks first, does the gentlest
//! thing that can help, looks again. Never with Windows hibernated, never Windows' own
//! partition, never the system's.

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use gtk::glib::prelude::*;
use papershell_core::bus::{self, Props};
use papershell_core::storage::model::{self, FILESYSTEM, Volume};
use papershell_core::storage::startup::{Entry, Outcome, Result as Went, Trouble, tool};

use crate::mount::{self, Found, Ntfs, Tools, call};

/// A check of a big old disk takes its time.
const LIMIT: Duration = Duration::from_secs(45 * 60);

/// The programs, and the folder they're in.
pub struct Kit {
    pub bin: PathBuf,
}

#[derive(Debug, PartialEq)]
enum Ran {
    Code(i32),
    /// It isn't installed.
    Missing,
    Late,
}

impl Kit {
    fn has(&self, program: &str) -> bool {
        self.bin.join(program).is_file()
    }

    fn run(&self, program: &str, args: &[&str], limit: Duration) -> Ran {
        let child = Command::new(self.bin.join(program))
            .args(args)
            .env_clear()
            .env("PATH", "/usr/bin")
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        let Ok(mut child) = child else { return Ran::Missing };
        let end = Instant::now() + limit;
        loop {
            match child.try_wait() {
                Ok(Some(s)) => return Ran::Code(s.code().unwrap_or(-1)),
                Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(50)),
                // Not killed: ending a repair halfway would be worse.
                _ => return Ran::Late,
            }
        }
    }
}

const CHKDSK: &str = "Start Windows and check it there: chkdsk with /f.";

/// Do it, on a volume that isn't mounted.
fn fix(kit: &Kit, t: &Tools, v: &Volume) -> Result<(), String> {
    let (program, package) = tool(&v.fs).ok_or_else(|| format!("{} can't be repaired here.", v.fs_name()))?;
    if !kit.has(program) {
        return Err(format!("It needs {package}: sudo pacman -S {package}"));
    }
    let d = v.device.as_str();
    let says = |r: Ran, good: &[i32], otherwise: &str| match r {
        Ran::Code(c) if good.contains(&c) => Ok(()),
        Ran::Late => Err("It's taking very long and goes on by itself. Don't switch the computer off.".to_owned()),
        Ran::Missing => Err(format!("It needs {package}: sudo pacman -S {package}")),
        Ran::Code(_) => Err(otherwise.to_owned()),
    };
    match v.fs.as_str() {
        "ntfs" => {
            match mount::probe(t, d) {
                Ntfs::Hibernated => return Err(Ntfs::Hibernated.why().into()),
                // Hands off what can't be judged.
                Ntfs::Unknown => return Err(format!("Its state couldn't be checked. {CHKDSK}")),
                Ntfs::Fine | Ntfs::Unclean | Ntfs::Damaged => {}
            }
            // First without changing anything.
            says(kit.run(program, &["--no-action", d], LIMIT), &[0], &format!("Its damage is beyond what Linux can repair. {CHKDSK}"))?;
            says(kit.run(program, &["--clear-dirty", d], LIMIT), &[0], &format!("The repair didn't work. {CHKDSK}"))
        }
        // Only what can be put right without a doubt. 1: something was.
        "ext2" | "ext3" | "ext4" => says(
            kit.run(program, &["-f", "-p", d], LIMIT),
            &[0, 1],
            "It has damage that needs decisions. In a terminal, unmounted: sudo e2fsck -f on the device.",
        ),
        "vfat" => says(kit.run(program, &["-a", "-w", d], LIMIT), &[0, 1], "It has damage that can't be repaired by itself."),
        _ => says(kit.run(program, &["-p", d], LIMIT), &[0, 1], "It has damage that can't be repaired by itself."),
    }
}

fn unmount(t: &Tools, v: &Volume) -> Result<(), String> {
    let o = Props::from([("auth.no_user_interaction".to_owned(), true.to_variant())]);
    match call(t, &v.path, FILESYSTEM, "Unmount", Some((o,).to_variant())) {
        Ok(_) => Ok(()),
        Err(e) => {
            let name = gtk::gio::DBusError::remote_error(&e).map(|s| s.to_string()).unwrap_or_default();
            Err(model::explain(&name, &bus::message(&e)).unwrap_or_else(|| "It couldn't be unmounted.".into()))
        }
    }
}

/// Unmount, repair, mount again as `e` says. The error is why it isn't repaired;
/// the outcome is how the drive is mounted afterwards, either way.
pub fn one(kit: &Kit, t: &Tools, e: &Entry) -> (Result<(), String>, Option<Outcome>) {
    let find = || match mount::volumes(t).map(|all| mount::find(&all, &e.uuid)) {
        Ok(Found::One(v)) => Ok(*v),
        Ok(Found::None) => Err("That drive isn't there.".to_owned()),
        Ok(Found::Several) => Err("Two drives have the same id.".to_owned()),
        Err(why) => Err(why),
    };
    let v = match find() {
        Ok(v) => v,
        Err(why) => return (Err(why), None),
    };
    if let Some(why) = mount::refuse(&v) {
        return (Err(why.into()), None);
    }
    if v.windows {
        return (Err(format!("That's Windows' own partition. {CHKDSK}")), None);
    }
    for _ in &v.mounts {
        if let Err(why) = unmount(t, &v) {
            // Still mounted as it was.
            return (Err(why), None);
        }
    }
    match find() {
        Ok(now) if now.mounts.is_empty() => {}
        _ => return (Err("It couldn't be unmounted.".into()), None),
    }
    let r = fix(kit, t, &v);
    let mut o = mount::one(t, e);
    if let Err(why) = &r {
        // The last word on why it isn't as wanted.
        if o.result != Went::Mounted {
            o.why = why.clone();
        }
    } else if o.trouble == Some(Trouble::Unclean) || o.trouble == Some(Trouble::Marked) || o.trouble == Some(Trouble::Damaged) {
        o.why = format!("The repair wasn't enough. {CHKDSK}");
        return (Err(o.why.clone()), Some(o));
    }
    (r, Some(o))
}

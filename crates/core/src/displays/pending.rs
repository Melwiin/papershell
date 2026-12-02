//! A layout that's being tried out: kept or taken back within 15 seconds.
//!
//! The change is written down *before* it's made, and a separate process (the
//! watchdog) takes it back when the time is up. So the old layout returns even
//! if the shell, the settings app or both are gone.

use std::fs::File as StdFile;
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use super::layout::{check, resolve};
use super::nvidia::Trouble;
use super::profiles::{self, Profile, now};
use super::server;

pub const SECONDS: u64 = 15;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pending {
    /// Tells one try from the next.
    pub id: u64,
    /// Milliseconds since 1970.
    pub deadline: u64,
    /// The layout before, to go back to.
    pub before: Profile,
    /// What to save if it's kept.
    pub candidate: Profile,
}

impl Pending {
    pub fn left(&self) -> Duration {
        Duration::from_millis(self.deadline.saturating_sub(millis()))
    }
}

pub fn millis() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or_default()
}

/// `$XDG_RUNTIME_DIR` — or next to the simulated screens, so a simulation
/// never shows up in the real shell.
fn runtime(file: &str) -> PathBuf {
    match server::simulated() {
        Some(p) => p.with_file_name(file),
        None => std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(|| "/tmp".into()).join(file),
    }
}

pub fn path() -> PathBuf {
    runtime("papershell-displays-pending.json")
}

pub fn load() -> Option<Pending> {
    serde_json::from_str(&std::fs::read_to_string(path()).ok()?).ok()
}

fn write(p: &Pending) -> Result<(), String> {
    let text = serde_json::to_string(p).map_err(|e| e.to_string())?;
    let tmp = path().with_extension("tmp");
    std::fs::write(&tmp, text).and_then(|_| std::fs::rename(&tmp, path())).map_err(|e| e.to_string())
}

fn remove() {
    let _ = std::fs::remove_file(path());
}

/// Held while screens or `displays.toml` are being changed; one at a time.
pub struct Lock(#[allow(dead_code)] StdFile);

pub fn lock() -> Result<Lock, String> {
    let f = StdFile::create(runtime("papershell-displays.lock")).map_err(|e| e.to_string())?;
    f.lock().map_err(|e| e.to_string())?;
    Ok(Lock(f))
}

/// What became of [`begin`].
#[derive(Debug, PartialEq)]
pub enum Begun {
    /// Waiting for keep or revert; start the watchdog.
    Waiting(u64),
    /// The screens already look like that; saved without asking.
    Same,
}

/// Try out `candidate`. Errors leave the screens as they were.
pub fn begin(candidate: Profile) -> Result<Begun, String> {
    let _lock = lock()?;
    if load().is_some_and(|p| !p.left().is_zero()) {
        return Err("Another change is still waiting to be kept or reverted.".into());
    }
    let setup = server::read()?;
    let m = candidate.matches(&setup.screens).ok_or("This layout is for other monitors.")?;
    let (targets, _) = resolve(&candidate, &m, &setup);
    if let Some(e) = check(&setup, &targets).errors.first() {
        return Err(e.clone());
    }
    if super::layout::differences(&setup, &targets).is_empty() {
        store(candidate)?;
        return Ok(Begun::Same);
    }
    server::allowed()?;
    if server::simulated().is_none() && super::nvidia::present() {
        // Said before anything is written down or tried.
        if let Some(why) = super::nvidia::forbidden(&setup, &targets) {
            return Err(why);
        }
    }
    let id = millis();
    let before = Profile::from_setup("before", &setup);
    // Generous until the change is through; a hanging driver still gets undone.
    let mut p = Pending { id, deadline: id + (SECONDS + 15) * 1000, before, candidate };
    write(&p)?;
    let trouble = match server::execute(&setup, &targets) {
        Ok(()) => None,
        // Don't ask a stuck driver for anything else.
        Err(Trouble::Stuck(e)) => {
            remove();
            return Err(e);
        }
        Err(Trouble::Refused(e)) => Some(e),
    };
    if let Some(e) = trouble {
        let undo = put_back(&p);
        remove();
        return Err(match undo {
            Ok(()) => e,
            Err(u) => format!("{e} (and going back failed: {})", say(u)),
        });
    }
    p.deadline = millis() + SECONDS * 1000;
    write(&p)?;
    Ok(Begun::Waiting(id))
}

fn store(mut p: Profile) -> Result<(), String> {
    let mut f = profiles::load()?;
    p.last_used = now();
    f.put(p);
    profiles::save(&f)
}

fn put_back(p: &Pending) -> Result<(), Trouble> {
    super::nvidia::trace("going back");
    let no = |e: String| Trouble::Refused(e);
    let setup = server::read().map_err(no)?;
    // Screens may have come or gone meanwhile; then the usual rules decide.
    let targets = match p.before.matches(&setup.screens) {
        Some(m) => resolve(&p.before, &m, &setup).0,
        None => match super::layout::plan(&setup, &profiles::load().unwrap_or_default().profiles) {
            Some(plan) => plan.targets,
            None => return Ok(()),
        },
    };
    if let Some(e) = check(&setup, &targets).errors.first() {
        return Err(no(e.clone()));
    }
    server::restore(&setup, &targets)
}

fn say(t: Trouble) -> String {
    match t {
        Trouble::Refused(e) | Trouble::Stuck(e) => e,
    }
}

/// Keep the change.
pub fn keep() -> Result<(), String> {
    let _lock = lock()?;
    let p = load().ok_or("There's nothing to keep.")?;
    remove();
    store(p.candidate)
}

/// Go back.
pub fn revert() -> Result<(), String> {
    let _lock = lock()?;
    let p = load().ok_or("There's nothing to revert.")?;
    let r = put_back(&p);
    remove();
    r.map_err(say)
}

/// Wait for try `id` to be answered; revert it when time is up. Runs as its
/// own process.
pub fn watchdog(id: u64) -> Result<(), String> {
    loop {
        match load() {
            Some(p) if p.id == id => {
                let left = p.left();
                if left.is_zero() {
                    break;
                }
                std::thread::sleep(left.min(Duration::from_millis(150)));
            }
            _ => return Ok(()), // answered
        }
    }
    let _lock = lock()?;
    // Answered at the last moment?
    match load() {
        Some(p) if p.id == id => {
            let mut r = put_back(&p);
            for _ in 0..3 {
                // Never ask a stuck driver again.
                if !matches!(r, Err(Trouble::Refused(_))) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(700));
                r = put_back(&p);
            }
            remove();
            r.map_err(say)
        }
        _ => Ok(()),
    }
}

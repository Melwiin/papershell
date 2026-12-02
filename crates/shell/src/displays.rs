//! `papershell displays …` — everything about screens that needs no window.
//! Runs in its own process, so it works without the shell (at login, as a
//! rescue, and for the watchdog that takes changes back).

use papershell_core::displays::layout::{Plan, differences, plan, xrandr_args};
use std::io::Read as _;

use papershell_core::displays::nvidia::{Trouble, metamode};
use papershell_core::displays::pending::{self, Begun};
use papershell_core::displays::profiles::{self, Fit, Profile, now};
use papershell_core::displays::{Mode, Monitor, Screen, Setup, hz, server};

const USAGE: &str = "\
usage: papershell displays                 what's connected
       papershell displays profiles        saved profiles
       papershell displays plan [WHAT IF]  what papershell would do (only prints it)
       papershell displays save [NAME]     save the current layout as a profile
       papershell displays use NAME        try a profile (reverts after 15 s unless kept)
       papershell displays keep | revert   answer that
       papershell displays apply           the profile that fits, right away (for login)
       papershell displays identify        show a number on every screen
       papershell displays popup           choose how to use the screens
       papershell displays rename OLD NEW | delete NAME
       papershell displays name SCREEN [NAME]
       papershell displays automatic [on|off]
       papershell displays live [on|off]   change real screens right away (experimental)

what if:  --without SCREEN        as if it were unplugged
          --add NAME=1920x1080@60 as if a new one were plugged in
          --move SCREEN=SOCKET    as if it were in another socket
";

/// Runs `args` (after "displays"). Returns the exit code.
pub fn run(args: &[String]) -> u8 {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = match args.as_slice() {
        [] | ["status"] => status(),
        ["profiles"] => list(),
        ["plan", what_if @ ..] => show_plan(what_if),
        ["save"] => save(None),
        ["save", name] if !name.starts_with('-') => save(Some(name)),
        ["use", name] => use_profile(name),
        ["try"] => try_stdin(),
        ["keep"] => pending::keep(),
        ["revert"] => pending::revert(),
        ["watchdog", id] => id.parse().map_err(|_| "bad id".to_owned()).and_then(pending::watchdog),
        ["apply"] => apply(),
        ["rename", old, new] => rename(old, new),
        ["delete", name] => delete(name),
        ["name", screen] => name_screen(screen, ""),
        ["name", screen, name] => name_screen(screen, name),
        ["live"] => profiles::load().map(|f| println!("{}", if f.live { "on" } else { "off" })),
        ["live", v @ ("on" | "off")] => change(|f| {
            f.live = *v == "on";
            Ok(())
        }),
        ["automatic"] => {
            profiles::load().map(|f| println!("{}", if f.automatic { "on" } else { "off" }))
        }
        ["automatic", v @ ("on" | "off")] => change(|f| {
            f.automatic = *v == "on";
            Ok(())
        }),
        _ => Err(USAGE.trim_end().to_owned()),
    };
    match result {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}

fn read() -> Result<Setup, String> {
    server::read()
}

fn status() -> Result<(), String> {
    let setup = read()?;
    for s in &setup.screens {
        let now = match s.active {
            Some(a) => {
                let mut t = format!("{} at {},{}", a.mode, a.x, a.y);
                if a.rotation != Default::default() {
                    t += &format!(", turned {}", a.rotation.arg());
                }
                if a.scaled {
                    t += ", scaled";
                }
                t
            }
            None => "off".into(),
        };
        println!("{:8} {}{}", s.connector, s.monitor.label(), if s.primary { "  (main)" } else { "" });
        println!("         {now}");
        let best = s.best_mode().map_or("none".into(), |m| m.to_string());
        println!("         socket {}, best mode {best}", s.socket);
        let twins = setup.screens.iter().filter(|o| o.monitor.same(&s.monitor)).count();
        if twins > 1 {
            println!("         identical to {} other: told apart by socket", twins - 1);
        }
    }
    for s in &setup.stale {
        println!("{s:8} disconnected, but still switched on");
    }
    println!("\nUp to {} screens at once, {}×{} at most.", setup.max_active, setup.max_size.0, setup.max_size.1);
    Ok(())
}

fn list() -> Result<(), String> {
    let all = profiles::load()?.profiles;
    let setup = read()?;
    let chosen = profiles::choose(&all, &setup.screens).map(|(p, _)| p.name.clone());
    if all.is_empty() {
        println!("No profiles yet. `papershell displays save` makes one from the current layout.");
    }
    for p in &all {
        println!("{}{}", p.name, if Some(&p.name) == chosen.as_ref() { "  (fits now)" } else { "" });
        for s in &p.screens {
            let what = if s.on { format!("{} at {},{}", s.mode(), s.x, s.y) } else { "off".into() };
            let main = if s.main { "  (main)" } else { "" };
            println!("    {} in {}: {what}{main}", s.monitor.label(), s.socket);
        }
    }
    Ok(())
}

/// Pretend changes to what's connected.
fn imagine(setup: &mut Setup, opts: &[&str]) -> Result<(), String> {
    for o in opts.chunks(2) {
        let [what, value] = o else { return Err(USAGE.trim_end().to_owned()) };
        let pair = || value.split_once('=').ok_or(format!("{what} needs NAME=…, not {value:?}"));
        match *what {
            "--without" => {
                let i = find(setup, value)?;
                let gone = setup.screens.remove(i);
                if gone.active.is_some() {
                    setup.stale.push(gone.connector);
                }
            }
            "--move" => {
                let (name, socket) = pair()?;
                let i = find(setup, name)?;
                setup.screens[i].socket = socket.to_owned();
            }
            "--add" => {
                let (name, mode) = pair()?;
                let mode = parse_mode(mode).ok_or(format!("not a mode like 1920x1080@60: {mode:?}"))?;
                setup.screens.push(Screen {
                    connector: name.to_owned(),
                    socket: name.to_lowercase(),
                    monitor: Monitor { vendor: "SIM".into(), product: 0, serial: name.into(), name: name.into() },
                    modes: vec![mode],
                    native: Some((mode.width, mode.height)),
                    primary: false,
                    active: None,
                });
            }
            _ => return Err(USAGE.trim_end().to_owned()),
        }
    }
    Ok(())
}

fn find(setup: &Setup, name: &str) -> Result<usize, String> {
    setup.screens.iter().position(|s| s.connector == name).ok_or(format!("no screen called {name}"))
}

fn parse_mode(s: &str) -> Option<Mode> {
    let (size, rate) = s.split_once('@').unwrap_or((s, "60"));
    let (w, h) = size.split_once('x')?;
    let (w, h, rate): (u32, u32, f64) = (w.parse().ok()?, h.parse().ok()?, rate.parse().ok()?);
    (w > 0 && h > 0 && rate > 0.0 && rate < 1000.0).then(|| Mode::new(w, h, rate))
}

fn show_plan(what_if: &[&str]) -> Result<(), String> {
    let mut setup = read()?;
    imagine(&mut setup, what_if)?;
    if !what_if.is_empty() {
        let names: Vec<&str> = setup.screens.iter().map(|s| s.connector.as_str()).collect();
        println!("Imagining: {}\n", if names.is_empty() { "nothing connected".into() } else { names.join(", ") });
    }
    let Some(p) = plan(&setup, &profiles::load()?.profiles) else {
        println!("No usable screen: papershell would leave everything alone.");
        return Ok(());
    };
    print!("{}", describe(&setup, &p));
    Ok(())
}

fn describe(setup: &Setup, p: &Plan) -> String {
    let mut o = String::new();
    let mut line = |s: String| o += &format!("{s}\n");
    line(match p.fit {
        Some(Fit::Exact) => format!("Profile “{}”", p.profile.name),
        Some(Fit::Moved) => format!("Profile “{}” (a monitor moved to another socket)", p.profile.name),
        Some(Fit::Guess) => format!("Profile “{}” (can't tell identical monitors apart)", p.profile.name),
        None => format!("New profile “{}”", p.profile.name),
    });
    for (s, t) in setup.screens.iter().zip(&p.targets) {
        let what = match t.spot {
            Some(n) => format!("{}×{} @ {} Hz at {},{}", n.mode.width, n.mode.height, hz(n.mode.hz()), n.x, n.y),
            None => "off".into(),
        };
        line(format!("  {:8} {what}{}", s.connector, if t.main { "  (main)" } else { "" }));
    }
    for n in &p.notes {
        line(format!("  Note: {n}"));
    }
    for w in &p.problems.warnings {
        line(format!("  Warning: {w}"));
    }
    if !p.problems.errors.is_empty() {
        line("\nRefused:".into());
        for e in &p.problems.errors {
            line(format!("  {e}"));
        }
        return o;
    }
    let d = differences(setup, &p.targets);
    if d.is_empty() {
        line("\nNothing to change.".into());
        return o;
    }
    line("\nWould change:".into());
    for x in d {
        line(format!("  {x}"));
    }
    line(match papershell_core::displays::nvidia::present() {
        true => match metamode(setup, &p.targets) {
            Ok(m) => format!("\nWith (not run):\n  nvidia-settings --assign CurrentMetaMode=\"{m}\""),
            Err(e) => format!("\nNot possible: {e}"),
        },
        false => format!("\nWith (not run):\n  xrandr {}", xrandr_args(setup, &p.targets).join(" ")),
    });
    o
}

fn save(name: Option<&str>) -> Result<(), String> {
    let setup = read()?;
    if setup.screens.iter().all(|s| s.active.is_none()) {
        return Err("no screen is on".into());
    }
    let _lock = pending::lock()?;
    let mut file = profiles::load()?;
    let all = &file.profiles;
    let name = match name.map(str::trim) {
        Some("") => return Err("a profile needs a name".into()),
        Some(n) => n.to_owned(),
        None => profiles::default_name(&setup.screens, all),
    };
    // Same name, other monitors: that's a different profile.
    if all.iter().any(|p| p.name == name && p.matches(&setup.screens).is_none()) {
        return Err(format!("“{name}” is for other monitors; choose another name"));
    }
    let mut new = Profile::from_setup(&name, &setup);
    new.last_used = now();
    file.put(new);
    profiles::save(&file)?;
    println!("Saved “{name}” in {}", profiles::path().display());
    Ok(())
}

// ───────────────────────────── Changing things ─────────────────────────────

/// Change `displays.toml`, one process at a time.
fn change(f: impl FnOnce(&mut profiles::File) -> Result<(), String>) -> Result<(), String> {
    let _lock = pending::lock()?;
    let mut file = profiles::load()?;
    f(&mut file)?;
    profiles::save(&file)
}

/// Try a layout, and make sure it's taken back if nobody keeps it.
pub fn attempt(candidate: Profile) -> Result<(), String> {
    match pending::begin(candidate)? {
        Begun::Same => println!("Nothing to change; saved."),
        Begun::Waiting(id) => {
            // A process of its own: it survives whoever started this.
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let started = std::process::Command::new("setsid")
                .arg("-f")
                .arg(exe)
                .args(["displays", "watchdog", &id.to_string()])
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .status();
            if !started.is_ok_and(|s| s.success()) {
                pending::revert()?;
                return Err("Couldn't start the watchdog, so nothing was changed.".into());
            }
            println!("Reverting in {} seconds unless you run: papershell displays keep", pending::SECONDS);
        }
    }
    Ok(())
}

fn use_profile(name: &str) -> Result<(), String> {
    let file = profiles::load()?;
    attempt(file.profiles.into_iter().find(|p| p.name == name).ok_or(format!("no profile called “{name}”"))?)
}

/// A profile (TOML) from the settings app.
fn try_stdin() -> Result<(), String> {
    let mut text = String::new();
    std::io::stdin().read_to_string(&mut text).map_err(|e| e.to_string())?;
    attempt(toml::from_str(&text).map_err(|e| e.to_string())?)
}

/// For login: no window to ask in yet, and the layout is one that was kept
/// before (or the automatic one).
fn apply() -> Result<(), String> {
    let _lock = pending::lock()?;
    let setup = read()?;
    // A damaged file must not mean 60 Hz and everything on top of each other:
    // use the automatic layout, and leave the file for its owner to fix.
    let loaded = profiles::load();
    let mut file = loaded.clone().unwrap_or_default();
    let Some(p) = plan(&setup, &file.profiles) else { return Ok(()) };
    if let Some(e) = p.problems.errors.first() {
        return Err(e.clone());
    }
    server::execute(&setup, &p.targets).map_err(|t| match t {
        Trouble::Refused(e) | Trouble::Stuck(e) => e,
    })?;
    loaded?;
    let mut profile = p.profile;
    profile.last_used = now();
    file.put(profile);
    profiles::save(&file)
}

fn rename(old: &str, new: &str) -> Result<(), String> {
    let new = new.trim();
    if new.is_empty() {
        return Err("A profile needs a name.".into());
    }
    change(|f| {
        if new != old && f.profiles.iter().any(|p| p.name == new) {
            return Err(format!("There's already a profile called “{new}”."));
        }
        let p = f.profiles.iter_mut().find(|p| p.name == old).ok_or(format!("no profile called “{old}”"))?;
        p.name = new.to_owned();
        Ok(())
    })
}

fn delete(name: &str) -> Result<(), String> {
    change(|f| {
        let n = f.profiles.len();
        f.profiles.retain(|p| p.name != name);
        if f.profiles.len() == n { Err(format!("no profile called “{name}”")) } else { Ok(()) }
    })
}

fn name_screen(screen: &str, name: &str) -> Result<(), String> {
    let setup = read()?;
    let s = &setup.screens[find(&setup, screen)?];
    change(|f| {
        f.set_name(s, name);
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modes_parse() {
        assert_eq!(parse_mode("1920x1080@59.94"), Some(Mode::new(1920, 1080, 59.94)));
        assert_eq!(parse_mode("800x600"), Some(Mode::new(800, 600, 60.0)));
        for bad in ["", "x", "0x0", "1920", "1920x1080@", "1920x1080@-1", "1920x1080@NaN"] {
            assert_eq!(parse_mode(bad), None, "{bad}");
        }
    }
}

//! Profiles (`displays.toml`) and finding the one that fits the screens.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::{Mode, Monitor, Rotation, Screen, Setup};

/// One arrangement for one set of monitors.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Profile {
    pub name: String,
    /// When it was last applied (Unix time): the newest wins if several fit.
    #[serde(default)]
    pub last_used: u64,
    #[serde(rename = "screen", default)]
    pub screens: Vec<Placed>,
}

/// A monitor in a profile.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Placed {
    #[serde(flatten)]
    pub monitor: Monitor,
    pub socket: String,
    pub on: bool,
    #[serde(default)]
    pub main: bool,
    pub width: u32,
    pub height: u32,
    pub hz: f64,
    pub x: i32,
    pub y: i32,
    #[serde(default)]
    pub rotation: Rotation,
}

impl Placed {
    pub fn mode(&self) -> Mode {
        Mode::new(self.width, self.height, self.hz)
    }

    /// `screen` as it is now; a screen that's off gets its best mode for later.
    pub fn from_screen(s: &Screen) -> Option<Placed> {
        let mode = s.active.map(|a| a.mode).or_else(|| s.best_mode())?;
        let (x, y, rotation) = s.active.map(|a| (a.x, a.y, a.rotation)).unwrap_or_default();
        Some(Placed {
            monitor: s.monitor.clone(),
            socket: s.socket.clone(),
            on: s.active.is_some(),
            main: s.primary && s.active.is_some(),
            width: mode.width,
            height: mode.height,
            hz: mode.hz(),
            x,
            y,
            rotation,
        })
    }
}

/// How sure we are which monitor is which.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Fit {
    /// Every monitor is in the socket the profile knows.
    Exact,
    /// Same monitors, some in other sockets, but it's clear which is which.
    Moved,
    /// Identical monitors changed sockets: which is which is a guess.
    Guess,
}

/// `to[i]`: the connected screen that is the profile's i-th.
#[derive(Clone, Debug, PartialEq)]
pub struct Match {
    pub to: Vec<usize>,
    pub fit: Fit,
}

impl Profile {
    /// The screens as they are now, as a profile.
    pub fn from_setup(name: &str, setup: &Setup) -> Profile {
        let mut screens: Vec<Placed> = setup.screens.iter().filter_map(Placed::from_screen).collect();
        // No primary set: the first one that's on.
        if !screens.iter().any(|s| s.main) {
            if let Some(s) = screens.iter_mut().find(|s| s.on) {
                s.main = true;
            }
        }
        Profile { name: name.to_owned(), last_used: 0, screens }
    }

    /// For `papershell displays try`.
    pub fn to_toml(&self) -> Result<String, String> {
        toml::to_string(self).map_err(|e| e.to_string())
    }

    /// Does this profile describe exactly the connected monitors?
    pub fn matches(&self, screens: &[Screen]) -> Option<Match> {
        if self.screens.len() != screens.len() {
            return None;
        }
        let mut to: Vec<Option<usize>> = vec![None; self.screens.len()];
        let mut taken = vec![false; screens.len()];
        // Same monitor in the same socket first.
        for (i, p) in self.screens.iter().enumerate() {
            let hit = (0..screens.len())
                .find(|&j| !taken[j] && screens[j].socket == p.socket && screens[j].monitor.same(&p.monitor));
            if let Some(j) = hit {
                to[i] = Some(j);
                taken[j] = true;
            }
        }
        // Then the same monitor elsewhere. If more than one twin is left over,
        // pair them in socket order: a guess, but always the same guess.
        let mut fit = Fit::Exact;
        for i in 0..to.len() {
            if to[i].is_some() {
                continue;
            }
            let twins: Vec<usize> =
                (0..screens.len()).filter(|&j| !taken[j] && screens[j].monitor.same(&self.screens[i].monitor)).collect();
            let j = *twins.iter().min_by_key(|&&j| &screens[j].socket)?;
            fit = fit.max(if twins.len() > 1 { Fit::Guess } else { Fit::Moved });
            to[i] = Some(j);
            taken[j] = true;
        }
        // All found: the counts are equal, so nothing connected is left out.
        Some(Match { to: to.into_iter().flatten().collect(), fit })
    }
}

/// The profile to use for these screens: the surest match, then the newest.
pub fn choose<'a>(profiles: &'a [Profile], screens: &[Screen]) -> Option<(&'a Profile, Match)> {
    profiles
        .iter()
        .filter_map(|p| p.matches(screens).map(|m| (p, m)))
        .min_by_key(|(p, m)| (m.fit, std::cmp::Reverse(p.last_used)))
}

/// A name for a new profile, after its monitors: "2 × HKC 27E6QC".
pub fn default_name(screens: &[Screen], taken: &[Profile]) -> String {
    let mut counted: Vec<(String, usize)> = Vec::new();
    for s in screens {
        let l = s.monitor.label();
        match counted.iter_mut().find(|(n, _)| *n == l) {
            Some((_, c)) => *c += 1,
            None => counted.push((l, 1)),
        }
    }
    let base = counted
        .iter()
        .map(|(n, c)| if *c > 1 { format!("{c} × {n}") } else { n.clone() })
        .collect::<Vec<_>>()
        .join(" + ");
    (1..)
        .map(|i| if i == 1 { base.clone() } else { format!("{base} ({i})") })
        .find(|n| !taken.iter().any(|p| p.name == *n))
        .unwrap_or(base)
}

// ───────────────────────────── File ─────────────────────────────

const VERSION: u32 = 1;

#[derive(Serialize, Deserialize)]
struct Raw {
    version: u32,
    #[serde(default)]
    automatic: bool,
    #[serde(default)]
    live: bool,
    #[serde(rename = "name", default)]
    names: Vec<Named>,
    #[serde(rename = "profile", default)]
    profiles: Vec<Profile>,
}

/// What you call a screen, e.g. "Left".
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Named {
    #[serde(flatten)]
    pub monitor: Monitor,
    pub socket: String,
    pub called: String,
}

/// Everything in `displays.toml`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct File {
    /// React to screens being plugged in and out.
    pub automatic: bool,
    /// Change real screens right away. Off unless the owner says so.
    pub live: bool,
    pub names: Vec<Named>,
    pub profiles: Vec<Profile>,
}

impl File {
    /// What this screen is called: the given name, else the monitor's.
    pub fn name_of(&self, s: &Screen) -> String {
        self.names
            .iter()
            .find(|n| n.socket == s.socket && n.monitor.same(&s.monitor))
            .map(|n| n.called.clone())
            .unwrap_or_else(|| s.monitor.label())
    }

    /// Name a screen; an empty name takes it back.
    pub fn set_name(&mut self, s: &Screen, called: &str) {
        self.names.retain(|n| !(n.socket == s.socket && n.monitor.same(&s.monitor)));
        if !called.trim().is_empty() {
            self.names.push(Named {
                monitor: s.monitor.clone(),
                socket: s.socket.clone(),
                called: called.trim().to_owned(),
            });
        }
    }

    /// Add the profile, or replace the one of that name.
    pub fn put(&mut self, p: Profile) {
        match self.profiles.iter_mut().find(|q| q.name == p.name) {
            Some(q) => *q = p,
            None => self.profiles.push(p),
        }
    }
}

/// Seconds since 1970.
pub fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or_default()
}

pub fn path() -> PathBuf {
    crate::config::path().with_file_name("displays.toml")
}

fn parse(text: &str) -> Result<File, String> {
    let f: Raw = toml::from_str(text).map_err(|e| e.to_string())?;
    if f.version > VERSION {
        return Err(format!("written by a newer papershell (version {})", f.version));
    }
    Ok(File { automatic: f.automatic, live: f.live, names: f.names, profiles: f.profiles })
}

fn render(f: &File) -> Result<String, String> {
    let raw =
        Raw { version: VERSION, automatic: f.automatic, live: f.live, names: f.names.clone(), profiles: f.profiles.clone() };
    let body = toml::to_string(&raw).map_err(|e| e.to_string())?;
    Ok(format!("# Screen profiles, written by papershell. Change them in papershell settings.\n\n{body}"))
}

/// The saved file; empty if there's none yet. One that doesn't parse is an
/// error, so it's never mistaken for empty and overwritten.
pub fn load() -> Result<File, String> {
    match std::fs::read_to_string(path()) {
        Ok(t) => parse(&t).map_err(|e| format!("{}: {e}", path().display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(File::default()),
        Err(e) => Err(format!("{}: {e}", path().display())),
    }
}

/// Only the shell program calls this (see [`super::pending::lock`]).
pub fn save(f: &File) -> Result<(), String> {
    let text = render(f)?;
    parse(&text)?;
    if let Some(dir) = path().parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    crate::config::write_atomic(&path(), &text).map_err(|e| format!("{}: {e}", path().display()))
}

#[cfg(test)]
mod tests {
    use super::super::fake::*;
    use super::*;

    fn desk_profile() -> Profile {
        Profile::from_setup("Desk", &desk())
    }

    #[test]
    fn current_layout_becomes_a_profile() {
        let p = desk_profile();
        let main = &p.screens[0];
        assert!(main.main && main.on && (main.x, main.hz) == (2560, 144.0));
        assert!(!p.screens[1].main && p.screens[1].x == 0);
    }

    #[test]
    fn same_screens_fit_exactly_in_any_order() {
        let p = desk_profile();
        let mut s = desk().screens;
        s.reverse();
        let m = p.matches(&s).unwrap();
        assert_eq!((m.to, m.fit), (vec![1, 0], Fit::Exact));
    }

    #[test]
    fn a_renamed_connector_is_still_the_same_screen() {
        let mut s = desk().screens;
        s[0].connector = "DP-1".into();
        assert_eq!(desk_profile().matches(&s).unwrap().fit, Fit::Exact);
    }

    #[test]
    fn one_twin_moving_is_clear_two_are_a_guess() {
        let p = desk_profile();
        let mut s = desk().screens;
        s[0].socket = "displayport-0".into();
        let m = p.matches(&s).unwrap();
        assert_eq!((m.to, m.fit), (vec![0, 1], Fit::Moved));
        s[1].socket = "displayport-9".into();
        assert_eq!(p.matches(&s).unwrap().fit, Fit::Guess);
    }

    #[test]
    fn swapped_cables_follow_the_socket() {
        // Identical monitors: swapping their cables can't be noticed, so the
        // socket decides and the fit counts as exact.
        let mut s = desk().screens;
        s.swap(0, 1);
        let m = desk_profile().matches(&s).unwrap();
        assert_eq!(m.fit, Fit::Exact);
        assert_eq!(s[m.to[0]].socket, "displayport-2");
    }

    #[test]
    fn different_monitors_can_move_freely() {
        let before = setup(vec![on(screen("DP-0", "a", monitor("m")), 0, 0, true), on(other("HDMI-0", "b", 1920, 1080), 2560, 0, false)]);
        let p = Profile::from_setup("x", &before);
        let mut s = before.screens.clone();
        (s[0].socket, s[1].socket) = ("b".into(), "a".into());
        let m = p.matches(&s).unwrap();
        assert_eq!((m.to, m.fit), (vec![0, 1], Fit::Moved));
    }

    #[test]
    fn other_sets_do_not_match() {
        let p = desk_profile();
        assert!(p.matches(&desk().screens[..1]).is_none());
        let mut s = desk().screens;
        s.push(other("HDMI-0", "hdmi-3", 1920, 1080));
        assert!(p.matches(&s).is_none());
        let mut s = desk().screens;
        s[1] = other("HDMI-0", "hdmi-3", 1920, 1080);
        assert!(p.matches(&s).is_none());
        assert!(p.matches(&[]).is_none());
    }

    #[test]
    fn surest_then_newest_profile_wins() {
        let (mut a, mut b) = (desk_profile(), desk_profile());
        (a.name, a.last_used) = ("old".into(), 1);
        (b.name, b.last_used) = ("new".into(), 2);
        let mut moved = desk_profile();
        (moved.name, moved.last_used) = ("moved".into(), 99);
        moved.screens[0].socket = "elsewhere".into();
        let all = [a, moved, b];
        assert_eq!(choose(&all, &desk().screens).unwrap().0.name, "new");
        assert!(choose(&all, &[]).is_none());
    }

    #[test]
    fn file_round_trips() {
        let mut p = desk_profile();
        p.name = "Schreibtisch „A“ + \"B\"".into();
        p.screens[1].rotation = Rotation::Left;
        p.screens[1].hz = 59.94;
        let mut f = File { automatic: true, live: true, names: vec![], profiles: vec![p] };
        f.set_name(&desk().screens[1], "  Links  ");
        assert_eq!(parse(&render(&f).unwrap()).unwrap(), f);
        assert!(parse("version = 99").is_err());
        assert!(parse("[[profile").is_err());
        assert_eq!(parse(&render(&File::default()).unwrap()).unwrap(), File::default());
    }

    #[test]
    fn rates_survive_the_file_exactly() {
        for m in [Mode::new(1, 1, 59.94), Mode::new(1, 1, 143.998), Mode::new(1, 1, 119.879)] {
            let mut p = desk_profile();
            p.screens[0].hz = m.hz();
            let back = parse(&render(&File { profiles: vec![p], ..File::default() }).unwrap()).unwrap().profiles;
            assert_eq!(back[0].screens[0].mode().mhz, m.mhz);
        }
    }

    #[test]
    fn names() {
        let s = desk().screens;
        assert_eq!(default_name(&s, &[]), "2 × HKC 27E6QC");
        let mut p = desk_profile();
        p.name = "2 × HKC 27E6QC".into();
        assert_eq!(default_name(&s, &[p]), "2 × HKC 27E6QC (2)");
        assert_eq!(default_name(&[s[0].clone(), other("H", "h", 800, 600)], &[]), "HKC 27E6QC + DEL P2419H");
    }

    #[test]
    fn screens_can_be_named() {
        let mut f = File::default();
        let d = desk().screens;
        assert_eq!(f.name_of(&d[0]), "HKC 27E6QC");
        f.set_name(&d[0], "Right");
        f.set_name(&d[1], "Left");
        assert_eq!((f.name_of(&d[0]), f.name_of(&d[1])), ("Right".into(), "Left".into()));
        f.set_name(&d[0], " ");
        assert_eq!(f.name_of(&d[0]), "HKC 27E6QC");
        assert_eq!(f.names.len(), 1);
    }
}

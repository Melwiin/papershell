//! bspwm desktops: which exist, where they are, and where they belong.
//!
//! Every desktop has a *home*, the monitor it was made for. When that monitor
//! goes away its desktops move, windows and all, to the main one; when it comes
//! back they move home. [`next_ops`] decides, [`apply`] does it.
//!
//! Two things about bspwm shape this: a desktop can be *transferred* with its
//! windows untouched (but not a monitor's last one), while removing a monitor
//! drops whatever is still on it. So monitors are only removed once empty.

use std::collections::BTreeMap;
use std::process::Command;

use serde::{Deserialize, Serialize};

use crate::config::Workspaces;
use crate::displays::{profiles, server};

/// Stands in on a monitor whose desktops all leave.
const PLACEHOLDER: &str = "papershell-empty";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Desk {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mon {
    pub name: String,
    pub desks: Vec<Desk>,
}

/// Where a desktop belongs: the `slot`-th of its home (see [`Place::home`]).
/// Without a slot there's one too many of them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Seat {
    pub home: String,
    pub slot: Option<usize>,
}

/// Desktop id → its seat.
pub type Homes = BTreeMap<String, Seat>;

/// The monitors there are.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Place {
    /// Showing a picture now (bspwm names), the main one first.
    pub active: Vec<String>,
    /// Not showing anything anyone sees, but bspwm must keep them: it would only
    /// make them anew (their output is still switched on).
    pub keep: Vec<String>,
    /// Homes in numbering order, including absent ones that count.
    pub homes: Vec<String>,
    /// bspwm name → home, where they differ (the socket, so a renamed
    /// connector keeps its desktops).
    pub aliases: BTreeMap<String, String>,
}

impl Place {
    pub fn home(&self, monitor: &str) -> String {
        self.aliases.get(monitor).cloned().unwrap_or_else(|| monitor.to_owned())
    }
    /// The active monitor that is this home.
    fn monitor(&self, home: &str) -> Option<&String> {
        self.active.iter().find(|m| self.home(m) == home)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Op {
    Add { monitor: String, name: String },
    Transfer { desk: String, monitor: String },
    Rename { desk: String, name: String },
    /// Its windows join a neighbour.
    Remove { desk: String },
    /// Only for monitors whose desktops are all gone.
    RemoveMonitor { monitor: String },
    /// Names, in order.
    Order { monitor: String, names: Vec<String> },
}

impl Op {
    fn args(&self) -> Vec<&str> {
        match self {
            Op::Add { monitor, name } => vec!["monitor", monitor, "-a", name],
            Op::Transfer { desk, monitor } => vec!["desktop", desk, "-m", monitor],
            Op::Rename { desk, name } => vec!["desktop", desk, "-n", name],
            Op::Remove { desk } => vec!["desktop", desk, "-r"],
            Op::RemoveMonitor { monitor } => vec!["monitor", monitor, "-r"],
            Op::Order { monitor, names } => {
                let mut v = vec!["monitor", monitor.as_str(), "-o"];
                v.extend(names.iter().map(String::as_str));
                v
            }
        }
    }
}

/// What the `i`-th desktop of a home is called. Away from home with numbering
/// that restarts, the labels would repeat, so they count on.
fn label(cfg: &Workspaces, place: &Place, home: &str, i: usize) -> String {
    let pos = place.homes.iter().position(|h| h == home).unwrap_or(0);
    if cfg.restart_per_monitor && place.monitor(home).is_none() {
        let n = pos * cfg.per_monitor + i;
        return cfg.labels.get(n).cloned().unwrap_or_else(|| (n + 1).to_string());
    }
    cfg.label(pos, i)
}

/// Give desktops without a seat one: the one their label says, else a free one
/// on the monitor they're on.
fn settle_homes(cfg: &Workspaces, place: &Place, mons: &[Mon], homes: &mut Homes) {
    let per = cfg.per_monitor.max(1);
    let all = || mons.iter().flat_map(|m| m.desks.iter().map(move |d| (m, d)));
    homes.retain(|id, _| all().any(|(_, d)| d.id == *id));
    let new: Vec<(&Mon, &Desk)> =
        all().filter(|(_, d)| d.name != PLACEHOLDER && !homes.contains_key(&d.id)).collect();
    let free = |homes: &Homes, home: &str, slot: usize| {
        !homes.values().any(|s| s.home == home && s.slot == Some(slot))
    };
    let mut rest = Vec::new();
    for (m, d) in new {
        let here = place.home(&m.name);
        // Its own monitor's label, or that of an absent one (just made by us).
        let absent = place.homes.iter().filter(|h| place.monitor(h).is_none() && **h != here);
        let seat = std::iter::once(&here).chain(absent).find_map(|h| {
            (0..per)
                .find(|&i| label(cfg, place, h, i) == d.name && free(homes, h, i))
                .map(|i| Seat { home: h.clone(), slot: Some(i) })
        });
        match seat {
            Some(s) => {
                homes.insert(d.id.clone(), s);
            }
            None => rest.push((here, d)),
        }
    }
    for (home, d) in rest {
        let slot = (0..per).find(|&i| free(homes, &home, i));
        homes.insert(d.id.clone(), Seat { home, slot });
    }
}

/// The next things to do; empty when everything is as it should be. Call again
/// after doing them (new desktops only get their ids then).
pub fn next_ops(cfg: &Workspaces, place: &Place, mons: &[Mon], homes: &mut Homes) -> Vec<Op> {
    let Some(main) = place.active.first().filter(|m| mons.iter().any(|x| x.name == **m)) else {
        return Vec::new(); // no monitor we know: hands off
    };
    let per = cfg.per_monitor.max(1);
    settle_homes(cfg, place, mons, homes);

    // 1. Everything on the right monitor.
    let mut moves: Vec<(String, &Mon, String)> = Vec::new(); // desk, from, to
    for m in mons {
        for d in m.desks.iter().filter(|d| d.name != PLACEHOLDER) {
            let Some(seat) = homes.get(&d.id) else { continue };
            let to = match place.monitor(&seat.home) {
                // Its monitor is there — but does bspwm know it yet?
                Some(h) if mons.iter().any(|x| x.name == *h) => h,
                // Absent: wherever it is, unless that's absent too.
                _ if place.active.contains(&m.name) => &m.name,
                _ => main,
            };
            if *to != m.name {
                moves.push((d.id.clone(), m, to.clone()));
            }
        }
    }
    if !moves.is_empty() {
        let mut ops = Vec::new();
        for m in mons {
            let leaving = moves.iter().filter(|(_, from, _)| from.name == m.name).count();
            if leaving > 0 && leaving == m.desks.len() {
                ops.push(Op::Add { monitor: m.name.clone(), name: PLACEHOLDER.into() });
            }
        }
        ops.extend(moves.into_iter().map(|(desk, _, monitor)| Op::Transfer { desk, monitor }));
        return ops;
    }

    // 2. Monitors that are gone, now that nothing is left on them.
    let gone: Vec<Op> = mons
        .iter()
        .filter(|m| !place.active.contains(&m.name) && !place.keep.contains(&m.name))
        .filter(|m| m.desks.iter().all(|d| d.name == PLACEHOLDER))
        .map(|m| Op::RemoveMonitor { monitor: m.name.clone() })
        .collect();
    if !gone.is_empty() {
        return gone;
    }

    // 3. Every seat taken, once.
    let seated = |home: &str, slot: usize| homes.values().any(|s| s.home == home && s.slot == Some(slot));
    let mut ops = Vec::new();
    for home in &place.homes {
        let at = match place.monitor(home) {
            Some(m) if mons.iter().any(|x| x.name == *m) => m,
            Some(_) => continue, // bspwm hasn't noticed this monitor yet
            None => main,
        };
        for slot in (0..per).filter(|&i| !seated(home, i)) {
            ops.push(Op::Add { monitor: at.clone(), name: label(cfg, place, home, slot) });
        }
    }
    if !ops.is_empty() {
        return ops;
    }
    for m in mons {
        let spare = |d: &Desk| d.name == PLACEHOLDER || homes.get(&d.id).is_none_or(|s| s.slot.is_none_or(|i| i >= per));
        let mut left = m.desks.len();
        for d in m.desks.iter().filter(|d| spare(d)) {
            if left > 1 {
                ops.push(Op::Remove { desk: d.id.clone() });
                left -= 1;
            }
        }
    }
    if !ops.is_empty() {
        return ops;
    }

    // 4. Names.
    for d in mons.iter().flat_map(|m| &m.desks) {
        let Some(Seat { home, slot: Some(i) }) = homes.get(&d.id) else { continue };
        // Guests from a screen that isn't ours keep the names they came with.
        if !place.homes.contains(home) {
            continue;
        }
        let name = label(cfg, place, home, *i);
        if d.name != name {
            ops.push(Op::Rename { desk: d.id.clone(), name });
        }
    }
    if !ops.is_empty() {
        return ops;
    }

    // 5. Order: own desktops, then guests by home. bspwm orders by name, so
    // names have to be unique.
    let mut names: Vec<&str> = mons.iter().flat_map(|m| &m.desks).map(|d| d.name.as_str()).collect();
    names.sort_unstable();
    if names.windows(2).any(|w| w[0] == w[1]) {
        return Vec::new();
    }
    for m in mons {
        let here = place.home(&m.name);
        let rank = |d: &Desk| {
            let Some(s) = homes.get(&d.id) else { return (true, usize::MAX, usize::MAX) };
            let pos = place.homes.iter().position(|h| *h == s.home).unwrap_or(usize::MAX);
            (s.home != here, pos, s.slot.unwrap_or(usize::MAX))
        };
        let mut want: Vec<&Desk> = m.desks.iter().collect();
        want.sort_by_key(|d| rank(d));
        if want.iter().zip(&m.desks).any(|(a, b)| a.id != b.id) {
            ops.push(Op::Order { monitor: m.name.clone(), names: want.iter().map(|d| d.name.clone()).collect() });
        }
    }
    ops
}

// ───────────────────────────── The real bspwm ─────────────────────────────

fn bspc(args: &[&str]) -> Option<String> {
    let o = Command::new("bspc").args(args).output().ok()?;
    if !o.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&o.stdout).trim_end().to_owned())
}

fn lines(args: &[&str]) -> Vec<String> {
    bspc(args).map(|s| s.lines().map(str::to_owned).collect()).unwrap_or_default()
}

/// bspwm's monitors and their desktops.
pub fn read() -> Vec<Mon> {
    lines(&["query", "-M", "--names"])
        .into_iter()
        .map(|name| {
            let ids = lines(&["query", "-D", "-m", &name]);
            let names = lines(&["query", "-D", "-m", &name, "--names"]);
            let desks = ids.into_iter().zip(names).map(|(id, name)| Desk { id, name }).collect();
            Mon { name, desks }
        })
        .collect()
}

/// The monitors as the X server, the config and the profiles see them.
pub fn place(cfg: &Workspaces) -> Place {
    let known = lines(&["query", "-M", "--names"]);
    let (setup, file) = (server::read().ok(), profiles::load().unwrap_or_default());
    let mut p = place_from(cfg, &known, setup.as_ref(), &file.profiles);
    // Not automatic: a screen that only dropped off (asleep, say) keeps its desktops.
    if let Some(s) = setup.filter(|_| !file.automatic) {
        p.active.extend(s.stale.iter().filter(|o| known.contains(o)).cloned());
        for o in &s.stale {
            let h = p.home(o);
            if known.contains(o) && !p.homes.contains(&h) {
                p.homes.push(h);
            }
        }
    }
    p
}

fn place_from(
    cfg: &Workspaces,
    known: &[String],
    setup: Option<&crate::displays::Setup>,
    saved: &[profiles::Profile],
) -> Place {
    let Some(setup) = setup else {
        // No idea what's on: trust bspwm.
        let mut homes: Vec<String> = cfg.monitors.iter().filter(|m| known.contains(m)).cloned().collect();
        homes.extend(known.iter().filter(|m| !homes.contains(m)).cloned().collect::<Vec<_>>());
        return Place { active: known.to_vec(), keep: vec![], homes, aliases: BTreeMap::new() };
    };
    let aliases: BTreeMap<String, String> = setup.sockets.iter().cloned().collect();
    let home = |m: &str| aliases.get(m).cloned().unwrap_or_else(|| m.to_owned());
    // On, the main one first; of duplicates only the first counts.
    let mut on: Vec<_> = setup.screens.iter().filter(|s| s.active.is_some()).collect();
    on.sort_by_key(|s| !s.primary);
    let mut active: Vec<String> = Vec::new();
    let mut spots = Vec::new();
    for s in on {
        let Some(a) = s.active else { continue };
        if !spots.contains(&(a.x, a.y)) {
            spots.push((a.x, a.y));
            active.push(s.connector.clone());
        }
    }
    let mut homes: Vec<String> = Vec::new();
    for m in &cfg.monitors {
        let h = home(m);
        // An absent one counts if it's really one of this machine's screens.
        let mine = active.iter().any(|a| home(a) == h)
            || saved.iter().any(|p| p.screens.iter().any(|s| s.socket == h));
        if mine && !homes.contains(&h) {
            homes.push(h);
        }
    }
    for m in &active {
        let h = home(m);
        if !homes.contains(&h) {
            homes.push(h);
        }
    }
    Place { active, keep: setup.stale.clone(), homes, aliases }
}

fn homes_path() -> std::path::PathBuf {
    let dir = std::env::var_os("XDG_RUNTIME_DIR").map(std::path::PathBuf::from).unwrap_or_else(|| "/tmp".into());
    dir.join("papershell-homes.json")
}

fn load_homes() -> Homes {
    std::fs::read_to_string(homes_path()).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

/// Bring bspwm's desktops in line with the config and the monitors.
pub fn apply(cfg: &Workspaces) {
    let place = place(cfg);
    let mut homes = load_homes();
    // Each round settles one kind of thing; far fewer than this are needed.
    for _ in 0..12 {
        let ops = next_ops(cfg, &place, &read(), &mut homes);
        if ops.is_empty() {
            break;
        }
        for op in &ops {
            if bspc(&op.args()).is_none() {
                eprintln!("papershell: bspc {} failed", op.args().join(" "));
                // Never remove anything on top of a step that didn't work.
                return save_homes(&homes);
            }
        }
    }
    save_homes(&homes);
}

fn save_homes(homes: &Homes) {
    if let Ok(s) = serde_json::to_string(homes) {
        let _ = std::fs::write(homes_path(), s);
    }
}

/// What [`apply`] would start with, for people.
pub fn dry_run(cfg: &Workspaces) -> Vec<String> {
    let place = place(cfg);
    let mut homes = load_homes();
    next_ops(cfg, &place, &read(), &mut homes).iter().map(|o| format!("bspc {}", o.args().join(" "))).collect()
}

/// Monitors in configured order (falls back to bspwm's order).
pub fn monitors(cfg: &Workspaces) -> Vec<String> {
    let connected = lines(&["query", "-M", "--names"]);
    if cfg.monitors.is_empty() {
        return connected;
    }
    let mut out: Vec<String> = cfg.monitors.iter().filter(|m| connected.contains(m)).cloned().collect();
    // Connected monitors missing from the config go last, so they still get desktops.
    out.extend(connected.into_iter().filter(|m| !cfg.monitors.contains(m)));
    out
}

/// bspc desktop selector for workspace number `n` (1-based, as labeled).
///   restart_per_monitor = true  → desktop n of the focused monitor
///   restart_per_monitor = false → numbering runs across monitors; the desktop
///                                 is found by its label, wherever it is now
pub fn selector(cfg: &Workspaces, n: usize) -> Option<String> {
    if cfg.restart_per_monitor {
        return restarting(cfg, n);
    }
    // On every key press, so: no screens, no files, two quick questions.
    let name = continuing(cfg, n)?;
    let ids = lines(&["query", "-D"]);
    ids.into_iter().zip(lines(&["query", "-D", "--names"])).find(|(_, d)| *d == name).map(|(id, _)| id)
}

fn restarting(cfg: &Workspaces, n: usize) -> Option<String> {
    // Guests come after a monitor's own, so a few more can be reachable.
    (n >= 1 && n <= cfg.per_monitor.max(9)).then(|| format!("focused:^{n}"))
}

/// The label of workspace `n`: numbering runs on, whatever the monitors.
fn continuing(cfg: &Workspaces, n: usize) -> Option<String> {
    let i = n.checked_sub(1)?;
    Some(cfg.labels.get(i).cloned().unwrap_or_else(|| n.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::displays::fake;

    // ── A bspwm that follows the real one's rules (read from its source) ──

    #[derive(Clone, Debug)]
    struct Fake {
        mons: Vec<Mon>,
        /// Window → desktop.
        windows: BTreeMap<&'static str, String>,
        next: u32,
    }

    impl Fake {
        fn new(mons: &[(&str, &[&str])]) -> Self {
            let mut f = Fake { mons: vec![], windows: BTreeMap::new(), next: 1 };
            for (m, desks) in mons {
                f.mons.push(Mon { name: m.to_string(), desks: vec![] });
                for d in *desks {
                    f.add(m, d);
                }
            }
            f
        }
        fn add(&mut self, mon: &str, name: &str) {
            let id = format!("0x{:08}", self.next);
            self.next += 1;
            self.mon(mon).desks.push(Desk { id, name: name.into() });
        }
        fn mon(&mut self, name: &str) -> &mut Mon {
            self.mons.iter_mut().find(|m| m.name == name).unwrap_or_else(|| panic!("no monitor {name}"))
        }
        fn at(&self, id: &str) -> (usize, usize) {
            self.mons
                .iter()
                .enumerate()
                .find_map(|(i, m)| m.desks.iter().position(|d| d.id == id).map(|j| (i, j)))
                .unwrap_or_else(|| panic!("no desktop {id}"))
        }
        /// Put a window on the desktop of that name.
        fn open(&mut self, w: &'static str, desk: &str) {
            let id = self.mons.iter().flat_map(|m| &m.desks).find(|d| d.name == desk).unwrap().id.clone();
            self.windows.insert(w, id);
        }
        fn run(&mut self, op: &Op) {
            match op {
                Op::Add { monitor, name } => self.add(monitor, name),
                Op::Transfer { desk, monitor } => {
                    let (i, j) = self.at(desk);
                    assert!(self.mons[i].desks.len() > 1, "bspwm refuses to move a last desktop");
                    assert_ne!(self.mons[i].name, *monitor);
                    let d = self.mons[i].desks.remove(j);
                    self.mon(monitor).desks.push(d);
                }
                Op::Rename { desk, name } => {
                    let (i, j) = self.at(desk);
                    self.mons[i].desks[j].name = name.clone();
                }
                Op::Remove { desk } => {
                    let (i, j) = self.at(desk);
                    assert!(self.mons[i].desks.len() > 1, "bspwm refuses to remove a last desktop");
                    let to = self.mons[i].desks[if j == 0 { 1 } else { j - 1 }].id.clone();
                    self.mons[i].desks.remove(j);
                    for d in self.windows.values_mut().filter(|d| *d == desk) {
                        *d = to.clone();
                    }
                }
                Op::RemoveMonitor { monitor } => {
                    assert!(self.mons.len() > 1);
                    let i = self.mons.iter().position(|m| m.name == *monitor).unwrap();
                    let m = self.mons.remove(i);
                    for d in &m.desks {
                        assert!(!self.windows.values().any(|x| *x == d.id), "windows lost with {monitor}");
                    }
                }
                Op::Order { monitor, names } => {
                    let m = self.mon(monitor);
                    assert_eq!(names.len(), m.desks.len());
                    m.desks.sort_by_key(|d| names.iter().position(|n| *n == d.name).expect("known name"));
                }
            }
        }
        /// Until nothing is left to do.
        fn settle(&mut self, cfg: &Workspaces, place: &Place, homes: &mut Homes) -> usize {
            let before: Vec<_> = self.windows.keys().copied().collect();
            let mut done = 0;
            for round in 0.. {
                assert!(round < 12, "never settles: {self:?}");
                let ops = next_ops(cfg, place, &self.mons, homes);
                if ops.is_empty() {
                    break;
                }
                done += ops.len();
                ops.iter().for_each(|o| self.run(o));
            }
            for w in before {
                self.at(&self.windows[w]); // its desktop still exists
            }
            done
        }
        fn show(&self) -> String {
            self.mons
                .iter()
                .map(|m| format!("{} {}", m.name, m.desks.iter().map(|d| d.name.as_str()).collect::<Vec<_>>().join("")))
                .collect::<Vec<_>>()
                .join(" | ")
        }
        fn window(&self, w: &str) -> String {
            let (i, j) = self.at(&self.windows[w]);
            format!("{}:{}", self.mons[i].name, self.mons[i].desks[j].name)
        }
    }

    fn cfg() -> Workspaces {
        Workspaces { restart_per_monitor: false, monitors: vec!["DP-0".into(), "DP-2".into()], ..Workspaces::default() }
    }
    fn place(active: &[&str]) -> Place {
        Place {
            active: active.iter().map(|s| s.to_string()).collect(),
            keep: vec![],
            homes: vec!["DP-0".into(), "DP-2".into()],
            aliases: BTreeMap::new(),
        }
    }
    fn desk() -> Fake {
        Fake::new(&[("DP-2", &["四", "五", "六"]), ("DP-0", &["一", "二", "三"])])
    }

    #[test]
    fn a_settled_desk_is_left_alone() {
        let (mut f, mut h) = (desk(), Homes::new());
        assert_eq!(f.settle(&cfg(), &place(&["DP-0", "DP-2"]), &mut h), 0);
        assert_eq!(h.len(), 6);
    }

    #[test]
    fn fresh_bspwm_gets_its_desktops() {
        let (mut f, mut h) = (Fake::new(&[("DP-2", &["Desktop"]), ("DP-0", &["Desktop"])]), Homes::new());
        f.settle(&cfg(), &place(&["DP-0", "DP-2"]), &mut h);
        assert_eq!(f.show(), "DP-2 四五六 | DP-0 一二三");
    }

    #[test]
    fn a_lost_monitor_sends_its_desktops_over_and_gets_them_back() {
        let (mut f, mut h) = (desk(), Homes::new());
        f.open("mail", "四");
        f.open("game", "六");
        f.open("code", "二");
        f.settle(&cfg(), &place(&["DP-0", "DP-2"]), &mut h);
        // Left one unplugged.
        f.settle(&cfg(), &place(&["DP-0"]), &mut h);
        assert_eq!(f.show(), "DP-0 一二三四五六");
        assert_eq!((f.window("mail"), f.window("game"), f.window("code")), ("DP-0:四".into(), "DP-0:六".into(), "DP-0:二".into()));
        // Back again: bspwm makes a new monitor with one desktop.
        f.mons.push(Mon { name: "DP-2".into(), desks: vec![] });
        f.add("DP-2", "Desktop");
        f.settle(&cfg(), &place(&["DP-0", "DP-2"]), &mut h);
        assert_eq!(f.show(), "DP-0 一二三 | DP-2 四五六");
        assert_eq!((f.window("mail"), f.window("game"), f.window("code")), ("DP-2:四".into(), "DP-2:六".into(), "DP-0:二".into()));
    }

    #[test]
    fn losing_the_main_monitor_works_the_same() {
        let (mut f, mut h) = (desk(), Homes::new());
        f.open("code", "二");
        f.settle(&cfg(), &place(&["DP-0", "DP-2"]), &mut h);
        f.settle(&cfg(), &place(&["DP-2"]), &mut h);
        assert_eq!(f.show(), "DP-2 四五六一二三");
        assert_eq!(f.window("code"), "DP-2:二");
        assert_eq!(continuing(&cfg(), 2).as_deref(), Some("二"));
        f.mons.push(Mon { name: "DP-0".into(), desks: vec![] });
        f.add("DP-0", "Desktop");
        f.settle(&cfg(), &place(&["DP-0", "DP-2"]), &mut h);
        assert_eq!(f.show(), "DP-2 四五六 | DP-0 一二三");
        assert_eq!(f.window("code"), "DP-0:二");
    }

    #[test]
    fn windows_opened_on_the_new_monitor_first_are_not_lost() {
        let (mut f, mut h) = (desk(), Homes::new());
        f.settle(&cfg(), &place(&["DP-0", "DP-2"]), &mut h);
        f.settle(&cfg(), &place(&["DP-0"]), &mut h);
        f.mons.push(Mon { name: "DP-2".into(), desks: vec![] });
        f.add("DP-2", "Desktop");
        f.open("quick", "Desktop");
        f.settle(&cfg(), &place(&["DP-0", "DP-2"]), &mut h);
        assert_eq!(f.show(), "DP-0 一二三 | DP-2 四五六");
        assert!(f.window("quick").starts_with("DP-2:"));
    }

    #[test]
    fn starting_with_one_screen_still_gives_all_workspaces() {
        let (mut f, mut h) = (Fake::new(&[("DP-0", &["Desktop"])]), Homes::new());
        f.settle(&cfg(), &place(&["DP-0"]), &mut h);
        assert_eq!(f.show(), "DP-0 一二三四五六");
        f.open("w", "五");
        f.mons.push(Mon { name: "DP-2".into(), desks: vec![] });
        f.add("DP-2", "Desktop");
        f.settle(&cfg(), &place(&["DP-0", "DP-2"]), &mut h);
        assert_eq!((f.show().as_str(), f.window("w").as_str()), ("DP-0 一二三 | DP-2 四五六", "DP-2:五"));
    }

    #[test]
    fn numbering_that_restarts() {
        let c = Workspaces { restart_per_monitor: true, ..cfg() };
        let mut f = Fake::new(&[("DP-0", &["一", "二", "三"]), ("DP-2", &["一", "二", "三"])]);
        let mut h = Homes::new();
        assert_eq!(f.settle(&c, &place(&["DP-0", "DP-2"]), &mut h), 0);
        let left = f.mons[1].desks[1].id.clone();
        f.windows.insert("w", left);
        f.settle(&c, &place(&["DP-0"]), &mut h);
        assert_eq!((f.show().as_str(), f.window("w").as_str()), ("DP-0 一二三四五六", "DP-0:五"));
        f.mons.push(Mon { name: "DP-2".into(), desks: vec![] });
        f.add("DP-2", "Desktop");
        f.settle(&c, &place(&["DP-0", "DP-2"]), &mut h);
        assert_eq!((f.show().as_str(), f.window("w").as_str()), ("DP-0 一二三 | DP-2 一二三", "DP-2:二"));
    }

    #[test]
    fn a_renamed_connector_keeps_its_desktops() {
        let (mut f, mut h) = (desk(), Homes::new());
        let sockets = [("DP-0", "s2"), ("DP-1", "s2"), ("DP-2", "s1")];
        let p = |active: &[&str]| Place {
            aliases: sockets.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect(),
            homes: vec!["s2".into(), "s1".into()],
            ..place(active)
        };
        f.open("code", "二");
        f.settle(&cfg(), &p(&["DP-0", "DP-2"]), &mut h);
        // Same socket, other name: bspwm sees one go and one come.
        f.mons.push(Mon { name: "DP-1".into(), desks: vec![] });
        f.add("DP-1", "Desktop");
        f.settle(&cfg(), &p(&["DP-1", "DP-2"]), &mut h);
        assert_eq!(f.show(), "DP-2 四五六 | DP-1 一二三");
        assert_eq!(f.window("code"), "DP-1:二");
    }

    #[test]
    fn more_and_fewer_workspaces_keep_every_window() {
        let (mut f, mut h) = (desk(), Homes::new());
        for (w, d) in [("a", "一"), ("c", "三"), ("f", "六")] {
            f.open(w, d);
        }
        for per in [2, 5, 1, 3] {
            let c = Workspaces { per_monitor: per, ..cfg() };
            f.settle(&c, &place(&["DP-0", "DP-2"]), &mut h);
            assert!(f.mons.iter().all(|m| m.desks.len() == per), "{}", f.show());
        }
        assert_eq!(f.show(), "DP-2 四五六 | DP-0 一二三");
        assert!(f.window("f").starts_with("DP-2"));
    }

    #[test]
    fn a_borrowed_screen_takes_its_desktops_back() {
        let (mut f, mut h) = (desk(), Homes::new());
        let with = Place { homes: vec!["DP-0".into(), "DP-2".into(), "TV".into()], ..place(&["DP-0", "DP-2", "TV"]) };
        f.mons.push(Mon { name: "TV".into(), desks: vec![] });
        f.add("TV", "Desktop");
        f.settle(&cfg(), &with, &mut h);
        assert_eq!(f.show(), "DP-2 四五六 | DP-0 一二三 | TV 七八九");
        f.open("film", "八");
        // Gone, and not one of this machine's screens.
        f.settle(&cfg(), &place(&["DP-0", "DP-2"]), &mut h);
        assert_eq!((f.show().as_str(), f.window("film").as_str()), ("DP-2 四五六 | DP-0 一二三七八九", "DP-0:八"));
        f.mons.push(Mon { name: "TV".into(), desks: vec![] });
        f.add("TV", "Desktop");
        f.settle(&cfg(), &with, &mut h);
        assert_eq!((f.show().as_str(), f.window("film").as_str()), ("DP-2 四五六 | DP-0 一二三 | TV 七八九", "TV:八"));
    }

    #[test]
    fn a_dropped_screen_that_is_still_switched_on_stays_empty() {
        let (mut f, mut h) = (desk(), Homes::new());
        f.open("mail", "四");
        f.settle(&cfg(), &place(&["DP-0", "DP-2"]), &mut h);
        let gone = Place { keep: vec!["DP-2".into()], ..place(&["DP-0"]) };
        f.settle(&cfg(), &gone, &mut h);
        assert_eq!(f.show(), format!("DP-2 {PLACEHOLDER} | DP-0 一二三四五六"));
        assert_eq!(f.window("mail"), "DP-0:四");
        // Nothing more to do, however often we're asked.
        assert_eq!(f.settle(&cfg(), &gone, &mut h), 0);
        f.settle(&cfg(), &place(&["DP-0", "DP-2"]), &mut h);
        assert_eq!((f.show().as_str(), f.window("mail").as_str()), ("DP-2 四五六 | DP-0 一二三", "DP-2:四"));
    }

    #[test]
    fn swapping_the_numbering_order_renames() {
        let (mut f, mut h) = (desk(), Homes::new());
        f.open("code", "二");
        f.settle(&cfg(), &place(&["DP-0", "DP-2"]), &mut h);
        let p = Place { homes: vec!["DP-2".into(), "DP-0".into()], ..place(&["DP-0", "DP-2"]) };
        f.settle(&cfg(), &p, &mut h);
        assert_eq!((f.show().as_str(), f.window("code").as_str()), ("DP-2 一二三 | DP-0 四五六", "DP-0:五"));
    }

    #[test]
    fn nothing_active_or_unknown_means_hands_off() {
        let mut h = Homes::new();
        assert!(next_ops(&cfg(), &place(&[]), &desk().mons, &mut h).is_empty());
        assert!(next_ops(&cfg(), &place(&["HDMI-0"]), &desk().mons, &mut h).is_empty());
        assert!(next_ops(&cfg(), &place(&["DP-0"]), &[], &mut h).is_empty());
        // On, but bspwm hasn't noticed DP-2 yet: nothing is moved for it.
        let one = Fake::new(&[("DP-0", &["一", "二", "三"])]);
        assert!(next_ops(&cfg(), &place(&["DP-0", "DP-2"]), &one.mons, &mut h).is_empty());
    }

    /// Any sequence of screens coming and going: never a lost window, and all
    /// desktops are home again in the end.
    #[test]
    fn coming_and_going_never_loses_anything() {
        let c = Workspaces { monitors: vec!["A".into(), "B".into(), "C".into()], ..cfg() };
        let all = ["A", "B", "C"];
        let sets: Vec<Vec<&str>> =
            (1..8u32).map(|b| all.iter().enumerate().filter(|(i, _)| b >> i & 1 == 1).map(|(_, m)| *m).collect()).collect();
        let p = |active: &[&str]| Place { homes: all.map(String::from).to_vec(), ..place(active) };
        for restart in [false, true] {
            let c = Workspaces { restart_per_monitor: restart, ..c.clone() };
            for x in &sets {
                for y in &sets {
                    for z in &sets {
                        let mut f = Fake::new(&[("A", &["Desktop"]), ("B", &["Desktop"]), ("C", &["Desktop"])]);
                        let mut h = Homes::new();
                        f.settle(&c, &p(&all), &mut h);
                        let (wa, wb, wc) =
                            (f.mons[0].desks[0].id.clone(), f.mons[1].desks[1].id.clone(), f.mons[2].desks[2].id.clone());
                        f.windows.extend([("a", wa), ("b", wb), ("c", wc)]);
                        let start = (f.window("a"), f.window("b"), f.window("c"));
                        for set in [x, y, z, &all.to_vec()] {
                            for m in set.iter() {
                                if !f.mons.iter().any(|o| o.name == *m) {
                                    f.mons.push(Mon { name: m.to_string(), desks: vec![] });
                                    f.add(m, "Desktop");
                                }
                            }
                            f.settle(&c, &p(set), &mut h);
                            assert_eq!(f.mons.len(), set.len());
                            assert_eq!(f.mons.iter().map(|m| m.desks.len()).sum::<usize>(), 9, "{}", f.show());
                        }
                        assert_eq!((f.window("a"), f.window("b"), f.window("c")), start);
                    }
                }
            }
        }
    }

    #[test]
    fn the_place_is_read_from_screens_and_profiles() {
        let mut d = fake::desk();
        d.sockets = vec![("DP-0".into(), "displayport-2".into()), ("DP-1".into(), "displayport-2".into()), ("DP-2".into(), "displayport-1".into())];
        let known = ["DP-2".to_string(), "DP-0".to_string()];
        let saved = [profiles::Profile::from_setup("Desk", &d)];
        let p = place_from(&cfg(), &known, Some(&d), &saved);
        assert_eq!(p.active, ["DP-0", "DP-2"]); // main first
        assert_eq!(p.homes, ["displayport-2", "displayport-1"]);
        // One gone: its home still counts, because a profile knows it …
        let mut one = d.clone();
        one.screens.remove(1);
        assert_eq!(place_from(&cfg(), &known, Some(&one), &saved).homes.len(), 2);
        // … but monitors that only appear in the config don't.
        assert_eq!(place_from(&cfg(), &known, Some(&one), &[]).homes, ["displayport-2"]);
        // Duplicates are one place.
        let mut dup = d.clone();
        dup.screens[0].active.as_mut().unwrap().x = 0;
        assert_eq!(place_from(&cfg(), &known, Some(&dup), &saved).active, ["DP-0"]);
        // Screens unreadable: what bspwm knows.
        assert_eq!(place_from(&cfg(), &known, None, &[]).homes, ["DP-0", "DP-2"]);
    }

    #[test]
    fn restart_numbering_targets_focused_monitor() {
        let w = Workspaces { restart_per_monitor: true, ..Workspaces::default() };
        assert_eq!(restarting(&w, 2).as_deref(), Some("focused:^2"));
        assert_eq!(restarting(&w, 0), None);
        assert_eq!(restarting(&w, 10), None);
    }

    #[test]
    fn continuing_numbers_find_their_label() {
        // The same label a desktop gets from its home and seat.
        let (c, p) = (cfg(), place(&["DP-0"]));
        for n in 1..=6 {
            let seat = label(&c, &p, &p.homes[(n - 1) / 3], (n - 1) % 3);
            assert_eq!(continuing(&c, n), Some(seat));
        }
        assert_eq!(continuing(&c, 11).as_deref(), Some("11"));
        assert_eq!(continuing(&c, 0), None);
    }
}

//! Arranging screens nobody has arranged yet, checking a layout, and working
//! out what would have to change.

use super::profiles::{Fit, Match, Placed, Profile, choose, default_name};
use super::{Mode, Rotation, Setup, hz};

/// Where one screen's picture goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Spot {
    pub mode: Mode,
    pub x: i32,
    pub y: i32,
    pub rotation: Rotation,
}

impl Spot {
    /// Size on the desktop (rotation swaps the sides).
    pub fn size(&self) -> (i32, i32) {
        let (w, h) = (self.mode.width as i32, self.mode.height as i32);
        if self.rotation.sideways() { (h, w) } else { (w, h) }
    }
    fn right(&self) -> i32 {
        self.x + self.size().0
    }
    fn bottom(&self) -> i32 {
        self.y + self.size().1
    }
    fn overlaps(&self, o: &Spot) -> bool {
        self.x < o.right() && o.x < self.right() && self.y < o.bottom() && o.y < self.bottom()
    }
    /// Showing the same part of the desktop.
    fn duplicates(&self, o: &Spot) -> bool {
        (self.x, self.y, self.size()) == (o.x, o.y, o.size())
    }
    /// Share an edge, so the pointer can cross.
    fn touches(&self, o: &Spot) -> bool {
        let beside = (self.right() == o.x || o.right() == self.x) && self.y < o.bottom() && o.y < self.bottom();
        let above = (self.bottom() == o.y || o.bottom() == self.y) && self.x < o.right() && o.x < self.right();
        beside || above || self.overlaps(o)
    }
}

/// What a screen should do; same order as `Setup::screens`.
#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    /// `None`: off.
    pub spot: Option<Spot>,
    pub main: bool,
}

/// Move the whole layout so it starts at 0,0.
fn to_origin(spots: &mut [&mut Spot]) {
    let (x, y) = (spots.iter().map(|s| s.x).min().unwrap_or(0), spots.iter().map(|s| s.y).min().unwrap_or(0));
    for s in spots {
        s.x -= x;
        s.y -= y;
    }
}

/// Can the pointer get from every screen to every other?
fn connected(spots: &[Spot]) -> bool {
    let mut seen = vec![false; spots.len()];
    let mut todo = vec![0];
    while let Some(i) = todo.pop() {
        if i < spots.len() && !std::mem::replace(&mut seen[i], true) {
            todo.extend((0..spots.len()).filter(|&j| !seen[j] && spots[i].touches(&spots[j])));
        }
    }
    seen.iter().all(|s| *s)
}

fn clashing(spots: &[Spot]) -> bool {
    spots.iter().enumerate().any(|(i, a)| spots[..i].iter().any(|b| a.overlaps(b) && !a.duplicates(b)))
}

/// Start at 0,0, and if screens overlap or have gaps between them, line them up
/// left to right in the order they had.
pub fn tidy(targets: &mut [Target]) {
    let spots: Vec<Spot> = targets.iter().filter_map(|t| t.spot).collect();
    let broken = clashing(&spots) || !connected(&spots);
    let mut on: Vec<&mut Spot> = targets.iter_mut().filter_map(|t| t.spot.as_mut()).collect();
    if broken {
        on.sort_by_key(|s| (s.x, s.y));
        let mut x = 0;
        for s in &mut on {
            (s.x, s.y) = (x, 0);
            x = s.right();
        }
    }
    to_origin(&mut on);
}

/// The screens as they are now.
pub fn current(setup: &Setup) -> Vec<Target> {
    setup
        .screens
        .iter()
        .map(|s| Target {
            spot: s.active.map(|a| Spot { mode: a.mode, x: a.x, y: a.y, rotation: a.rotation }),
            main: s.primary && s.active.is_some(),
        })
        .collect()
}

/// A profile of `targets`. Screens that are off keep their best mode for later.
pub fn to_profile(name: &str, setup: &Setup, targets: &[Target]) -> Profile {
    let screens = setup
        .screens
        .iter()
        .zip(targets)
        .filter_map(|(s, t)| {
            let mode = t.spot.map(|p| p.mode).or_else(|| s.best_mode())?;
            let (x, y, rotation) = t.spot.map(|p| (p.x, p.y, p.rotation)).unwrap_or_default();
            Some(Placed {
                monitor: s.monitor.clone(),
                socket: s.socket.clone(),
                on: t.spot.is_some(),
                main: t.main,
                width: mode.width,
                height: mode.height,
                hz: mode.hz(),
                x,
                y,
                rotation,
            })
        })
        .collect();
    Profile { name: name.to_owned(), last_used: 0, screens }
}

/// The four ways to use several screens, as in Win+P.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Use {
    Extend,
    Duplicate,
    /// Only this one.
    Only(usize),
}

/// What the layout amounts to; `None` with a single screen.
pub fn in_use(setup: &Setup, targets: &[Target]) -> Option<Use> {
    let on: Vec<usize> = (0..targets.len()).filter(|&i| targets[i].spot.is_some()).collect();
    match on.as_slice() {
        _ if setup.screens.len() < 2 => None,
        [] => None,
        [one] => Some(Use::Only(*one)),
        [first, rest @ ..] => {
            let a = targets[*first].spot?;
            let dup = rest.iter().all(|&i| targets[i].spot.is_some_and(|b| a.duplicates(&b)));
            Some(if dup { Use::Duplicate } else { Use::Extend })
        }
    }
}

/// `targets` changed to another use. Coming back to Extend puts screens where
/// `home` (the last extended layout) had them.
pub fn reuse(setup: &Setup, targets: &[Target], home: &[Target], to: Use) -> Vec<Target> {
    let mut out = targets.to_vec();
    let usable = |i: usize| setup.screens[i].best_mode();
    match to {
        Use::Only(i) => {
            let Some(mode) = usable(i) else { return out };
            let spot = out[i].spot.or(home.get(i).and_then(|t| t.spot));
            let spot = spot.unwrap_or(Spot { mode, x: 0, y: 0, rotation: Rotation::Normal });
            for t in &mut out {
                *t = Target { spot: None, main: false };
            }
            out[i] = Target { spot: Some(spot), main: true };
        }
        Use::Duplicate => {
            // The largest picture everyone can show, at each one's fastest rate.
            let all: Vec<usize> = (0..out.len()).filter(|&i| usable(i).is_some()).collect();
            let sizes = |i: usize| setup.screens[i].modes.iter().map(|m| (m.width, m.height)).collect::<Vec<_>>();
            // Not larger than any panel's own resolution, if that's possible.
            let fits = |(w, h): (u32, u32)| {
                all.iter().all(|&i| usable(i).is_none_or(|b| w <= b.width && h <= b.height))
            };
            let common: Vec<(u32, u32)> = all
                .first()
                .map(|&i| sizes(i))
                .unwrap_or_default()
                .into_iter()
                .filter(|s| all.iter().all(|&i| sizes(i).contains(s)))
                .collect();
            let best = common
                .iter()
                .copied()
                .filter(|s| fits(*s))
                .max_by_key(|(w, h)| w * h)
                .or_else(|| common.iter().copied().min_by_key(|(w, h)| w * h));
            let Some((w, h)) = best else { return out };
            for &i in &all {
                let mode = setup.screens[i]
                    .modes
                    .iter()
                    .copied()
                    .filter(|m| (m.width, m.height) == (w, h))
                    .max_by_key(|m| m.mhz);
                if let Some(mode) = mode {
                    out[i].spot = Some(Spot { mode, x: 0, y: 0, rotation: Rotation::Normal });
                }
            }
        }
        Use::Extend => {
            for i in 0..out.len() {
                let Some(mode) = usable(i) else { continue };
                let at_home = home.get(i).and_then(|t| t.spot);
                out[i].spot = Some(at_home.unwrap_or_else(|| {
                    let x = out.iter().filter_map(|t| t.spot).map(|s| s.right()).max().unwrap_or(0);
                    Spot { mode, x, y: 0, rotation: Rotation::Normal }
                }));
            }
            // Still on top of each other: side by side.
            let spots: Vec<Spot> = out.iter().filter_map(|t| t.spot).collect();
            if spots.iter().enumerate().any(|(i, a)| spots[..i].iter().any(|b| a.overlaps(b))) {
                let mut x = 0;
                for t in &mut out {
                    if let Some(s) = &mut t.spot {
                        (s.x, s.y) = (x, 0);
                        x = s.right();
                    }
                }
            }
            if home.iter().any(|t| t.main) {
                for (t, h) in out.iter_mut().zip(home) {
                    t.main = h.main;
                }
            }
        }
    }
    fix_main(&mut out);
    tidy(&mut out);
    out
}

/// Exactly one main screen, and it's on.
pub fn fix_main(targets: &mut [Target]) {
    let keep = (0..targets.len()).find(|&i| targets[i].main && targets[i].spot.is_some());
    let main = keep.or_else(|| (0..targets.len()).find(|&i| targets[i].spot.is_some()));
    for (i, t) in targets.iter_mut().enumerate() {
        t.main = Some(i) == main;
    }
}

/// Where screen `i` ends up when it's dropped with its corner at `x`,`y`:
/// against the nearest edge of another screen, never on top of one, with tops,
/// bottoms or middles lined up when they nearly are.
pub fn place(targets: &[Target], i: usize, x: i32, y: i32) -> Option<(i32, i32)> {
    let me = Spot { x, y, ..targets[i].spot? };
    let (w, h) = me.size();
    let others: Vec<Spot> =
        targets.iter().enumerate().filter(|(j, _)| *j != i).filter_map(|(_, t)| t.spot).collect();
    if others.is_empty() {
        return Some((0, 0));
    }
    // Line up when within this; keep at least this much shared edge.
    let near = 160;
    let share = |a: i32, b: i32| (a.min(b) / 4).max(1);
    let line_up = |v: i32, at: [i32; 3]| {
        at.into_iter().min_by_key(|a| (a - v).abs()).filter(|a| (a - v).abs() <= near).unwrap_or(v)
    };
    let mut best: Option<(i64, (i32, i32))> = None;
    for o in &others {
        let (ow, oh) = o.size();
        let slide_y = line_up(y, [o.y, o.y + oh - h, o.y + (oh - h) / 2])
            .clamp(o.y - h + share(h, oh), o.bottom() - share(h, oh));
        let slide_x = line_up(x, [o.x, o.x + ow - w, o.x + (ow - w) / 2])
            .clamp(o.x - w + share(w, ow), o.right() - share(w, ow));
        for (cx, cy) in [(o.right(), slide_y), (o.x - w, slide_y), (slide_x, o.bottom()), (slide_x, o.y - h)] {
            let there = Spot { x: cx, y: cy, ..me };
            if others.iter().any(|o| there.overlaps(o)) {
                continue;
            }
            let d = ((cx - x) as i64).pow(2) + ((cy - y) as i64).pow(2);
            if best.is_none_or(|(b, _)| d < b) {
                best = Some((d, (cx, cy)));
            }
        }
    }
    best.map(|(_, at)| at)
}

/// Change a screen's mode or rotation; its neighbours make room or close up.
pub fn resize(targets: &mut [Target], i: usize, mode: Mode, rotation: Rotation) {
    let Some(old) = targets[i].spot else { return };
    let new = Spot { mode, rotation, ..old };
    let ((ow, oh), (nw, nh)) = (old.size(), new.size());
    let was_dup = targets.iter().enumerate().any(|(j, t)| j != i && t.spot.is_some_and(|s| s.duplicates(&old)));
    if !was_dup {
        for (j, t) in targets.iter_mut().enumerate() {
            let Some(s) = t.spot.as_mut().filter(|_| j != i) else { continue };
            if s.x >= old.right() {
                s.x += nw - ow;
            } else if s.y >= old.bottom() {
                s.y += nh - oh;
            }
        }
    }
    targets[i].spot = Some(new);
    tidy(targets);
}

/// Why this can't (`Err`-worthy) or shouldn't be shown.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Problems {
    /// Must not be applied.
    pub errors: Vec<String>,
    /// Works, but worth knowing.
    pub warnings: Vec<String>,
}

pub fn check(setup: &Setup, targets: &[Target]) -> Problems {
    let mut p = Problems::default();
    let mut err = |s: String| p.errors.push(s);
    if targets.len() != setup.screens.len() {
        err("The layout is for a different set of screens.".into());
        return p;
    }
    let on: Vec<Spot> = targets.iter().filter_map(|t| t.spot).collect();
    if on.is_empty() {
        err("Every screen would be off.".into());
        return p;
    }
    if on.len() > setup.max_active {
        err(format!("The graphics card can only drive {} screens at once.", setup.max_active));
    }
    match targets.iter().filter(|t| t.main).collect::<Vec<_>>().as_slice() {
        [one] if one.spot.is_some() => {}
        [_] => err("The main screen would be off.".into()),
        [] => err("There's no main screen.".into()),
        _ => err("There's more than one main screen.".into()),
    }
    for (s, t) in setup.screens.iter().zip(targets) {
        if let Some(spot) = t.spot.filter(|spot| !s.modes.contains(&spot.mode)) {
            err(format!("{} can't show {}.", s.connector, spot.mode));
        }
    }
    if clashing(&on) {
        err("Screens overlap without showing the same picture.".into());
    }
    if on.iter().any(|s| s.x < 0 || s.y < 0) {
        err("A screen is left of or above the desktop.".into());
    }
    let (w, h) = (on.iter().map(Spot::right).max().unwrap_or(0), on.iter().map(Spot::bottom).max().unwrap_or(0));
    if w > setup.max_size.0 as i32 || h > setup.max_size.1 as i32 {
        err(format!("The desktop would be {w}×{h}, more than the X server allows."));
    }
    if !connected(&on) {
        p.warnings.push("There's a gap between screens the pointer can't cross.".into());
    }
    p
}

/// The profile applied to the screens it was matched to. Modes a screen doesn't
/// have (another cable, say) become the closest it does; the second value says so.
pub fn resolve(profile: &Profile, m: &Match, setup: &Setup) -> (Vec<Target>, Vec<String>) {
    let mut out = vec![Target { spot: None, main: false }; setup.screens.len()];
    let mut notes = Vec::new();
    for (p, &j) in profile.screens.iter().zip(&m.to) {
        let s = &setup.screens[j];
        if !p.on {
            continue;
        }
        let Some(mode) = s.closest_mode(p.mode()) else {
            notes.push(format!("{} reports no modes and stays off", s.connector));
            continue;
        };
        if mode != p.mode() {
            notes.push(format!("{} can't show {} right now, using {mode}", s.connector, p.mode()));
        }
        out[j] = Target { spot: Some(Spot { mode, x: p.x, y: p.y, rotation: p.rotation }), main: p.main };
    }
    // The main screen dropped out: the first one that's on takes over.
    if !out.iter().any(|t| t.main && t.spot.is_some()) {
        out.iter_mut().for_each(|t| t.main = false);
        if let Some(t) = out.iter_mut().find(|t| t.spot.is_some()) {
            t.main = true;
        }
    }
    tidy(&mut out);
    if m.fit == Fit::Guess {
        notes.push("identical monitors changed sockets, so left and right are a guess".into());
    }
    (out, notes)
}

/// A layout for screens no profile fits: everything on, native resolution,
/// fastest rate. Screens known from other profiles keep their place and
/// settings; new ones go to the right of them.
pub fn automatic(setup: &Setup, profiles: &[Profile]) -> Profile {
    // For each profile: which of its screens are here (socket first, then the
    // monitor anywhere), never using a connected screen twice.
    let here = |p: &Profile| -> Vec<(usize, Placed)> {
        let mut used: Vec<usize> = Vec::new();
        let mut v = Vec::new();
        for strict in [true, false] {
            for q in p.screens.iter().filter(|q| q.on) {
                if v.iter().any(|(_, o): &(usize, Placed)| o.socket == q.socket && o.monitor == q.monitor) {
                    continue;
                }
                let hit = setup.screens.iter().enumerate().position(|(j, s)| {
                    !used.contains(&j) && s.monitor.same(&q.monitor) && (!strict || s.socket == q.socket)
                });
                if let Some(j) = hit {
                    used.push(j);
                    v.push((j, q.clone()));
                }
            }
        }
        v
    };
    let mut known: Vec<_> = profiles.iter().map(|p| (p.last_used, here(p))).filter(|(_, v)| !v.is_empty()).collect();
    known.sort_by_key(|(used, v)| std::cmp::Reverse((v.len(), *used)));

    let mut targets: Vec<Target> = vec![Target { spot: None, main: false }; setup.screens.len()];
    let base = known.first().map(|(_, v)| v.clone()).unwrap_or_default();
    for (j, q) in &base {
        targets[*j] = Target {
            spot: setup.screens[*j]
                .closest_mode(q.mode())
                .map(|mode| Spot { mode, x: q.x, y: q.y, rotation: q.rotation }),
            main: q.main,
        };
    }
    tidy(&mut targets);
    // The rest, in the order they're showing now, then by socket.
    let mut rest: Vec<usize> = (0..targets.len()).filter(|&j| targets[j].spot.is_none()).collect();
    rest.sort_by_key(|&j| {
        let s = &setup.screens[j];
        (s.active.map_or((1, 0, 0), |a| (0, a.x, a.y)), s.socket.clone())
    });
    for j in rest {
        let s = &setup.screens[j];
        // Settings (not the place) from whichever profile knows it.
        let seen = known.iter().flat_map(|(_, v)| v).find(|(i, _)| *i == j).map(|(_, q)| q.clone());
        let mode = match &seen {
            Some(q) => s.closest_mode(q.mode()),
            None => s.best_mode(),
        };
        let Some(mode) = mode else { continue };
        let x = targets.iter().filter_map(|t| t.spot).map(|t| t.right()).max().unwrap_or(0);
        let rotation = seen.map(|q| q.rotation).unwrap_or_default();
        targets[j].spot = Some(Spot { mode, x, y: 0, rotation });
        if targets.iter().filter(|t| t.spot.is_some()).count() > setup.max_active {
            targets[j].spot = None;
        }
    }
    tidy(&mut targets);
    // Main: as known, else the current primary, else the leftmost.
    let on: Vec<usize> = (0..targets.len()).filter(|&j| targets[j].spot.is_some()).collect();
    let main = (on.iter().copied().find(|&j| targets[j].main))
        .or_else(|| on.iter().copied().find(|&j| setup.screens[j].primary))
        .or_else(|| on.iter().copied().min_by_key(|&j| targets[j].spot.map(|s| (s.x, s.y))));
    for (j, t) in targets.iter_mut().enumerate() {
        t.main = Some(j) == main;
    }

    to_profile(&default_name(&setup.screens, profiles), setup, &targets)
}

/// What papershell would do about the connected screens.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub profile: Profile,
    /// How it fits; `None`: a new profile, made up for these screens.
    pub fit: Option<Fit>,
    pub targets: Vec<Target>,
    pub notes: Vec<String>,
    pub problems: Problems,
}

/// `None`: no usable screen is connected, so leave everything alone.
pub fn plan(setup: &Setup, profiles: &[Profile]) -> Option<Plan> {
    if setup.screens.iter().all(|s| s.modes.is_empty()) {
        return None;
    }
    let (profile, fit, m) = match choose(profiles, &setup.screens) {
        Some((p, m)) => (p.clone(), Some(m.fit), m),
        None => {
            let p = automatic(setup, profiles);
            // Made from these screens; those without any mode aren't in it.
            let to = (0..setup.screens.len()).filter(|&j| setup.screens[j].best_mode().is_some()).collect();
            (p, None, Match { to, fit: Fit::Exact })
        }
    };
    let (targets, notes) = resolve(&profile, &m, setup);
    let problems = check(setup, &targets);
    Some(Plan { profile, fit, targets, notes, problems })
}

/// What would change, screen by screen, in words. Empty: nothing.
pub fn differences(setup: &Setup, targets: &[Target]) -> Vec<String> {
    let mut out = Vec::new();
    for (s, t) in setup.screens.iter().zip(targets) {
        let mut d = Vec::new();
        match (s.active, t.spot) {
            (None, Some(n)) => d.push(format!("turn on, {} at {},{}", n.mode, n.x, n.y)),
            (Some(_), None) => d.push("turn off".into()),
            (Some(a), Some(n)) => {
                if (a.mode.width, a.mode.height) != (n.mode.width, n.mode.height) {
                    d.push(format!("{} → {}", a.mode, n.mode));
                } else if a.mode != n.mode {
                    d.push(format!("{} → {} Hz", hz(a.mode.hz()), hz(n.mode.hz())));
                }
                if (a.x, a.y) != (n.x, n.y) {
                    d.push(format!("move {},{} → {},{}", a.x, a.y, n.x, n.y));
                }
                if a.rotation != n.rotation {
                    d.push(format!("rotate {} → {}", a.rotation.arg(), n.rotation.arg()));
                }
            }
            (None, None) => {}
        }
        if t.main && !s.primary {
            d.push("make main".into());
        }
        if !d.is_empty() {
            out.push(format!("{}: {}", s.connector, d.join(", ")));
        }
    }
    out.extend(setup.stale.iter().map(|o| format!("{o}: switch off (nothing is connected)")));
    out
}

/// The whole change as one xrandr call, so the server never sees half of it.
/// Empty if there's nothing to change.
pub fn xrandr_args(setup: &Setup, targets: &[Target]) -> Vec<String> {
    if differences(setup, targets).is_empty() {
        return Vec::new();
    }
    let mut a: Vec<String> = Vec::new();
    let mut push = |v: &[&str]| a.extend(v.iter().map(|s| s.to_string()));
    for o in &setup.stale {
        push(&["--output", o, "--off"]);
    }
    for (s, t) in setup.screens.iter().zip(targets) {
        push(&["--output", &s.connector]);
        match t.spot {
            None => push(&["--off"]),
            Some(p) => {
                let (mode, rate) = (format!("{}x{}", p.mode.width, p.mode.height), hz(p.mode.hz()));
                push(&["--mode", &mode, "--rate", &rate, "--pos", &format!("{}x{}", p.x, p.y)]);
                push(&["--rotate", p.rotation.arg()]);
                if t.main {
                    push(&["--primary"]);
                }
            }
        }
    }
    a
}

#[cfg(test)]
mod tests {
    use super::super::fake::*;
    use super::*;

    fn desk_profile() -> Profile {
        Profile::from_setup("Desk", &desk())
    }
    fn spots(p: &Plan) -> Vec<Option<(i32, i32, String)>> {
        p.targets.iter().map(|t| t.spot.map(|s| (s.x, s.y, hz(s.mode.hz())))).collect()
    }
    fn good(p: &Plan) {
        assert_eq!(p.problems.errors, Vec::<String>::new());
        assert_eq!(p.problems.warnings, Vec::<String>::new());
    }

    #[test]
    fn the_desk_as_it_is_needs_nothing() {
        let d = desk();
        let p = plan(&d, &[desk_profile()]).unwrap();
        assert_eq!((p.fit, p.profile.name.as_str()), (Some(Fit::Exact), "Desk"));
        good(&p);
        assert!(differences(&d, &p.targets).is_empty());
        assert!(xrandr_args(&d, &p.targets).is_empty());
    }

    #[test]
    fn a_known_layout_is_restored() {
        // Fresh login: 60 Hz, both at 0,0, nothing primary.
        let mut d = desk();
        for s in &mut d.screens {
            s.primary = false;
            s.active.as_mut().unwrap().x = 0;
            s.active.as_mut().unwrap().mode = Mode::new(2560, 1440, 60.0);
        }
        let p = plan(&d, &[desk_profile()]).unwrap();
        good(&p);
        assert_eq!(
            differences(&d, &p.targets),
            ["DP-0: 60 → 144 Hz, move 0,0 → 2560,0, make main", "DP-2: 60 → 144 Hz"]
        );
        assert_eq!(
            xrandr_args(&d, &p.targets).join(" "),
            "--output DP-0 --mode 2560x1440 --rate 144 --pos 2560x0 --rotate normal --primary \
             --output DP-2 --mode 2560x1440 --rate 144 --pos 0x0 --rotate normal"
        );
    }

    #[test]
    fn one_screen_left_moves_to_the_origin_and_becomes_main() {
        for gone in [0, 1] {
            let mut d = desk();
            let lost = d.screens.remove(gone);
            d.stale.push(lost.connector.clone());
            let p = plan(&d, &[desk_profile()]).unwrap();
            good(&p);
            assert_eq!(p.fit, None);
            assert_eq!(spots(&p), [Some((0, 0, "144".into()))]);
            assert!(p.targets[0].main);
            let cmd = xrandr_args(&d, &p.targets).join(" ");
            assert!(cmd.starts_with(&format!("--output {} --off", lost.connector)), "{cmd}");
        }
    }

    #[test]
    fn a_new_screen_goes_to_the_right_and_the_rest_stays() {
        let mut d = desk();
        d.screens.insert(0, other("HDMI-0", "hdmi-3", 1920, 1080));
        let p = plan(&d, &[desk_profile()]).unwrap();
        good(&p);
        assert_eq!(
            spots(&p),
            [Some((5120, 0, "60".into())), Some((2560, 0, "144".into())), Some((0, 0, "144".into()))]
        );
        assert!(p.targets[1].main && !p.targets[0].main);
        assert_eq!(differences(&d, &p.targets), ["HDMI-0: turn on, 1920×1080 @ 60 Hz at 5120,0"]);
    }

    #[test]
    fn never_seen_before_keeps_the_current_order() {
        let d = desk();
        let p = plan(&d, &[]).unwrap();
        good(&p);
        assert_eq!(spots(&p), [Some((2560, 0, "144".into())), Some((0, 0, "144".into()))]);
        assert!(p.targets[0].main);
        assert_eq!(p.profile.name, "2 × HKC 27E6QC");
    }

    #[test]
    fn a_fresh_machine_gets_native_resolution_and_full_rate() {
        let d = setup(vec![screen("DP-0", "a", monitor("m")), other("HDMI-0", "b", 1920, 1080)]);
        let p = plan(&d, &[]).unwrap();
        good(&p);
        assert_eq!(spots(&p), [Some((0, 0, "144".into())), Some((2560, 0, "60".into()))]);
        assert!(p.targets[0].main);
    }

    #[test]
    fn losing_the_middle_of_three_closes_the_gap() {
        let three = setup(vec![
            on(screen("A", "a", monitor("m")), 0, 0, false),
            on(other("B", "b", 1920, 1080), 2560, 0, true),
            on(screen("C", "c", monitor("m")), 4480, 0, false),
        ]);
        let profile = Profile::from_setup("Three", &three);
        let mut d = three.clone();
        d.screens.remove(1);
        let p = plan(&d, &[profile]).unwrap();
        good(&p);
        assert_eq!(spots(&p), [Some((0, 0, "144".into())), Some((2560, 0, "144".into()))]);
    }

    #[test]
    fn vertical_offsets_and_rotation_survive() {
        let mut d = desk();
        {
            let a = d.screens[1].active.as_mut().unwrap();
            a.rotation = Rotation::Left; // 1440 wide, 2560 tall
            d.screens[0].active.as_mut().unwrap().x = 1440;
            d.screens[0].active.as_mut().unwrap().y = 500;
        }
        let profile = Profile::from_setup("Tall", &d);
        let p = plan(&d, &[profile]).unwrap();
        good(&p);
        assert!(differences(&d, &p.targets).is_empty());
    }

    #[test]
    fn a_screen_that_was_off_stays_off() {
        let mut profile = desk_profile();
        profile.screens[1].on = false;
        let d = desk();
        let p = plan(&d, &[profile]).unwrap();
        good(&p);
        assert_eq!(p.targets[1].spot, None);
        // Only one is left, so it starts at the origin.
        assert_eq!(spots(&p)[0], Some((0, 0, "144".into())));
        assert!(xrandr_args(&d, &p.targets).join(" ").ends_with("--output DP-2 --off"));
    }

    #[test]
    fn duplicates_are_allowed_and_kept() {
        let mut profile = desk_profile();
        profile.screens[0].x = 0;
        let p = plan(&desk(), &[profile]).unwrap();
        good(&p);
        assert_eq!(spots(&p)[0], spots(&p)[1]);
    }

    #[test]
    fn a_worse_cable_uses_the_closest_mode_and_says_so() {
        let mut d = desk();
        d.screens[0].modes.retain(|m| m.mhz <= 120_000);
        let p = plan(&d, &[desk_profile()]).unwrap();
        good(&p);
        assert_eq!(spots(&p)[0].as_ref().unwrap().2, "120");
        assert!(p.notes[0].contains("using 2560×1440 @ 120 Hz"), "{:?}", p.notes);
    }

    #[test]
    fn a_smaller_fallback_mode_leaves_no_gap() {
        let mut d = desk();
        // The left one can only do 1920×1080 now.
        d.screens[1].modes.retain(|m| m.width == 1920);
        d.screens[1].native = Some((1920, 1080));
        let p = plan(&d, &[desk_profile()]).unwrap();
        good(&p);
        assert_eq!((spots(&p)[1].as_ref().unwrap().0, spots(&p)[0].as_ref().unwrap().0), (0, 1920));
    }

    #[test]
    fn guesses_are_announced() {
        let mut d = desk();
        d.screens[0].socket = "x".into();
        d.screens[1].socket = "y".into();
        let p = plan(&d, &[desk_profile()]).unwrap();
        assert_eq!(p.fit, Some(Fit::Guess));
        assert!(p.notes.iter().any(|n| n.contains("guess")));
    }

    #[test]
    fn nothing_connected_means_hands_off() {
        assert!(plan(&setup(vec![]), &[desk_profile()]).is_none());
        let mut blind = desk();
        blind.screens.iter_mut().for_each(|s| s.modes.clear());
        assert!(plan(&blind, &[desk_profile()]).is_none());
    }

    #[test]
    fn a_screen_without_modes_is_skipped() {
        let mut d = desk();
        d.screens[1].modes.clear();
        for profiles in [vec![desk_profile()], vec![]] {
            let p = plan(&d, &profiles).unwrap();
            good(&p);
            assert_eq!(p.targets[1].spot, None);
            assert!(p.targets[0].main);
        }
    }

    #[test]
    fn unreadable_monitors_still_work() {
        let mut d = desk();
        d.screens.iter_mut().for_each(|s| s.monitor = Default::default());
        let profile = Profile::from_setup("x", &d);
        let p = plan(&d, &[profile]).unwrap();
        assert_eq!(p.fit, Some(Fit::Exact));
        assert!(differences(&d, &p.targets).is_empty());
    }

    #[test]
    fn more_screens_than_the_card_can_drive() {
        let mut d = setup((0..5).map(|i| screen(&format!("DP-{i}"), &format!("s{i}"), monitor("m"))).collect());
        d.max_active = 4;
        let p = plan(&d, &[]).unwrap();
        good(&p);
        assert_eq!(p.targets.iter().filter(|t| t.spot.is_some()).count(), 4);
    }

    #[test]
    fn dangerous_layouts_are_refused() {
        let d = desk();
        let at = |x, main| Target {
            spot: Some(Spot { mode: Mode::new(2560, 1440, 144.0), x, y: 0, rotation: Rotation::Normal }),
            main,
        };
        let off = Target { spot: None, main: false };
        let has = |t: &[Target], s: &str| {
            let p = check(&d, t);
            assert!(p.errors.iter().any(|e| e.contains(s)), "{s}: {p:?}");
        };
        has(&[off.clone(), off.clone()], "Every screen would be off");
        has(&[at(0, false), at(2560, false)], "no main");
        has(&[at(0, true), at(2560, true)], "more than one main");
        has(&[at(0, false), Target { spot: None, main: true }], "main screen would be off");
        has(&[at(0, true), at(100, false)], "overlap");
        has(&[at(-5, true), at(2555, false)], "left of");
        has(&[at(0, true), at(40000, false)], "more than the X server allows");
        has(&[at(0, true)], "different set");
        let mut odd = at(0, true);
        odd.spot.as_mut().unwrap().mode = Mode::new(1234, 567, 60.0);
        has(&[odd, off.clone()], "can't show");
        assert!(check(&d, &[at(0, true), at(3000, false)]).warnings[0].contains("gap"));
        let mut few = d.clone();
        few.max_active = 1;
        assert!(check(&few, &[at(0, true), at(2560, false)]).errors[0].contains("only drive 1"));
    }

    /// Whatever is plugged in: a plan is always safe to apply, and applying it
    /// leads to a state that needs no further change.
    #[test]
    fn plans_are_always_safe_and_stable() {
        let pool = || {
            vec![
                on(screen("DP-0", "displayport-2", monitor("27E6QC")), 2560, 0, true),
                on(screen("DP-2", "displayport-1", monitor("27E6QC")), 0, 0, false),
                other("HDMI-0", "hdmi-3", 1920, 1080),
                screen("DP-4", "displayport-0", monitor("27E6QC")),
            ]
        };
        let mut profiles = vec![desk_profile()];
        for round in 0..2 {
            for bits in 1u32..16 {
                let d = setup(pool().into_iter().enumerate().filter(|(i, _)| bits >> i & 1 == 1).map(|(_, s)| s).collect());
                let p = plan(&d, &profiles).unwrap();
                good(&p);
                // Pretend it was applied.
                let mut after = d.clone();
                for (s, t) in after.screens.iter_mut().zip(&p.targets) {
                    s.primary = t.main;
                    s.active = t.spot.map(|n| super::super::Active {
                        mode: n.mode, x: n.x, y: n.y, rotation: n.rotation, scaled: false,
                    });
                }
                if p.fit.is_none() {
                    assert_eq!(round, 0, "set {bits:04b} should be known by now");
                    profiles.push(p.profile.clone());
                }
                let again = plan(&after, &profiles).unwrap();
                assert!(again.fit.is_some());
                assert_eq!(differences(&after, &again.targets), Vec::<String>::new(), "set {bits:04b}");
            }
        }
    }

    fn at(p: &[Target]) -> Vec<Option<(i32, i32)>> {
        p.iter().map(|t| t.spot.map(|s| (s.x, s.y))).collect()
    }

    #[test]
    fn only_duplicate_and_back_to_extend() {
        let d = desk();
        let home = current(&d);
        assert_eq!(in_use(&d, &home), Some(Use::Extend));
        for i in [0, 1] {
            let only = reuse(&d, &home, &home, Use::Only(i));
            assert_eq!(in_use(&d, &only), Some(Use::Only(i)));
            assert_eq!(only[i].spot.unwrap().x, 0);
            assert!(only[i].main && check(&d, &only).errors.is_empty());
            assert_eq!(reuse(&d, &only, &home, Use::Extend), home);
        }
        let dup = reuse(&d, &home, &home, Use::Duplicate);
        assert_eq!(in_use(&d, &dup), Some(Use::Duplicate));
        assert_eq!(dup[0].spot.unwrap().mode, Mode::new(2560, 1440, 144.0));
        assert!(check(&d, &dup).errors.is_empty());
        assert_eq!(reuse(&d, &dup, &home, Use::Extend), home);
        // Without a remembered layout: side by side.
        let ext = reuse(&d, &dup, &dup, Use::Extend);
        assert_eq!(in_use(&d, &ext), Some(Use::Extend));
        assert!(check(&d, &ext).errors.is_empty());
    }

    #[test]
    fn duplicating_unequal_screens_uses_a_common_size() {
        let mut d = setup(vec![on(screen("A", "a", monitor("m")), 0, 0, true), on(other("B", "b", 1920, 1080), 2560, 0, false)]);
        let dup = reuse(&d, &current(&d), &current(&d), Use::Duplicate);
        assert_eq!(dup[0].spot.unwrap().mode, Mode::new(1920, 1080, 119.88));
        assert_eq!(dup[1].spot.unwrap().mode, Mode::new(1920, 1080, 60.0));
        assert!(check(&d, &dup).errors.is_empty());
        // Nothing in common: left as it was.
        d.screens[1].modes = vec![Mode::new(1234, 777, 60.0)];
        let same = reuse(&d, &current(&d), &current(&d), Use::Duplicate);
        assert_eq!(at(&same), at(&current(&d)));
    }

    #[test]
    fn dropping_snaps_to_edges() {
        let t = current(&desk()); // 0 is at 2560,0; 1 at 0,0
        // Nearly beside, a bit too low and too far: beside, tops lined up.
        assert_eq!(place(&t, 0, 2700, 90), Some((2560, 0)));
        // On top of the other, towards its left: goes left of it.
        assert_eq!(place(&t, 0, -2000, 10), Some((-2560, 0)));
        // Above and below.
        assert_eq!(place(&t, 0, 100, -1500), Some((0, -1440)));
        assert_eq!(place(&t, 0, 900, 1600), Some((900, 1440)));
        // Clearly lower on purpose: stays lower.
        assert_eq!(place(&t, 0, 2600, 600), Some((2560, 600)));
        // Far away corner: still shares an edge.
        let (x, y) = place(&t, 0, 9000, 9000).unwrap();
        let mut moved = t.clone();
        (moved[0].spot.as_mut().unwrap().x, moved[0].spot.as_mut().unwrap().y) = (x, y);
        assert!(check(&desk(), &moved).warnings.is_empty());
    }

    /// Wherever a screen is dropped, the result is a valid layout.
    #[test]
    fn dropping_anywhere_is_valid() {
        let d = setup(vec![
            on(screen("A", "a", monitor("m")), 0, 0, true),
            on(other("B", "b", 1920, 1080), 2560, 0, false),
            on(screen("C", "c", monitor("m")), 4480, 0, false),
        ]);
        for i in 0..3 {
            for x in (-9000..9000).step_by(700) {
                for y in (-6000..6000).step_by(500) {
                    let mut t = current(&d);
                    let (nx, ny) = place(&t, i, x, y).unwrap();
                    let s = t[i].spot.as_mut().unwrap();
                    (s.x, s.y) = (nx, ny);
                    tidy(&mut t);
                    let p = check(&d, &t);
                    assert!(p.errors.is_empty() && p.warnings.is_empty(), "{i} {x},{y}: {p:?}");
                }
            }
        }
    }

    #[test]
    fn resizing_keeps_neighbours_attached() {
        let d = desk();
        let mut t = current(&d);
        resize(&mut t, 1, Mode::new(1920, 1080, 60.0), Rotation::Normal);
        assert_eq!(at(&t), [Some((1920, 0)), Some((0, 0))]);
        resize(&mut t, 1, Mode::new(2560, 1440, 144.0), Rotation::Left);
        assert_eq!(at(&t), [Some((1440, 0)), Some((0, 0))]);
        resize(&mut t, 1, Mode::new(2560, 1440, 144.0), Rotation::Normal);
        assert_eq!(t, current(&d));
    }
}

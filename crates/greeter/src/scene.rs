//! What moves: the same as in the boot splash (plymouth/papershell.script), and
//! from its last picture on. No drawing here.

use crate::login::Mode;

pub const WIDTH: i32 = 440;
pub const HEAD: i32 = 45;
pub const BODY: i32 = 226;
pub const FOOT: i32 = 49;
pub const HEIGHT: i32 = HEAD + BODY + FOOT;
pub const CELLS: usize = 28;
pub const CELL_STEP: i32 = 14;
pub const PAD: i32 = 25;
pub const BULLETS: usize = 24;
pub const BULLET_STEP: i32 = 12;

/// The splash moves 50 times a second.
const FRAME: f32 = 0.02;
/// How long the splash's last picture stays.
const HOLD: f32 = 0.5;
/// How long the cells take to fill after the right password.
const FILL: f32 = 0.45;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Stage {
    Splash,
    Mode(Mode),
}

pub struct Scene {
    stage: Stage,
    /// Seconds in this stage.
    since: f32,
    pub shown: f32,
    pub asking: f32,
    pub welcome: f32,
    pub checking: f32,
    pub wrong: f32,
    pub cells: [f32; CELLS],
}

fn ease(now: f32, goal: f32, step: f32) -> f32 {
    if now < goal { (now + step).min(goal) } else { (now - step).max(goal) }
}

fn on(b: bool) -> f32 {
    if b { 1.0 } else { 0.0 }
}

impl Scene {
    /// `splash`: the boot splash was just there.
    pub fn new(splash: bool) -> Scene {
        Scene {
            stage: if splash { Stage::Splash } else { Stage::Mode(Mode::Login) },
            since: 0.0,
            shown: on(splash),
            asking: on(!splash),
            welcome: 0.0,
            checking: 0.0,
            wrong: 0.0,
            cells: [on(splash); CELLS],
        }
    }

    /// `dt` seconds later.
    pub fn step(&mut self, dt: f32, mode: Mode, wrong: bool) {
        // A slow frame isn't a jump.
        let dt = dt.min(0.1);
        self.since += dt;
        let stage = match self.stage {
            Stage::Splash if self.since < HOLD => Stage::Splash,
            _ => Stage::Mode(mode),
        };
        if stage != self.stage {
            self.stage = stage;
            self.since = 0.0;
        }
        let k = dt / FRAME;
        let is = |m: Mode| stage == Stage::Mode(m);
        self.shown = ease(self.shown, 1.0, 0.05 * k);
        self.asking = ease(self.asking, on(is(Mode::Login) || is(Mode::Checking)), 0.1 * k);
        self.welcome = ease(self.welcome, on(is(Mode::Welcome)), 0.1 * k);
        self.checking = ease(self.checking, on(is(Mode::Checking)), 0.1 * k);
        self.wrong = ease(self.wrong, on(wrong), 0.15 * k);
        let round = ((self.since / FRAME / 3.0) as usize) % (CELLS + 6);
        for (i, c) in self.cells.iter_mut().enumerate() {
            let goal = match stage {
                Stage::Splash => true,
                Stage::Mode(Mode::Login) => false,
                // A few cells going round.
                Stage::Mode(Mode::Checking) => i <= round && i + 6 > round,
                Stage::Mode(Mode::Welcome) => (i as f32 + 0.5) / CELLS as f32 <= self.since / FILL,
            };
            *c = ease(*c, on(goal), 0.15 * k);
        }
    }

    /// Nothing moves any more: no need to draw.
    pub fn still(&self, mode: Mode, wrong: bool) -> bool {
        self.stage == Stage::Mode(Mode::Login)
            && mode == Mode::Login
            && self.shown == 1.0
            && self.asking == 1.0
            && self.checking == 0.0
            && self.wrong == on(wrong)
            && self.cells.iter().all(|c| *c == 0.0)
    }

    /// The welcome is complete.
    pub fn done(&self) -> bool {
        self.stage == Stage::Mode(Mode::Welcome) && self.welcome == 1.0 && self.cells.iter().all(|c| *c == 1.0)
    }
}

/// Where the card goes on a screen, as the splash rounds it.
pub fn corner(w: i32, h: i32) -> (i32, i32) {
    ((w - WIDTH) / 2, (h - HEIGHT) / 2)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCRIPT: &str = include_str!("../../../plymouth/papershell.script");

    #[test]
    fn same_sizes_as_the_splash() {
        let n = |name: &str| -> i32 {
            let line = SCRIPT.lines().find(|l| l.starts_with(&format!("{name} = "))).expect(name);
            line.split(['=', ';']).nth(1).unwrap().trim().parse().unwrap()
        };
        assert_eq!([WIDTH, HEAD, BODY, FOOT, PAD, CELL_STEP], ["WIDTH", "HEAD", "BODY", "FOOT", "PAD", "CELL_STEP"].map(n));
        assert_eq!((CELLS as i32, BULLETS as i32), (n("CELLS"), n("BULLETS")));
        assert!(SCRIPT.contains(&format!("step = {BULLET_STEP};")));
    }

    fn run(s: &mut Scene, seconds: f32, mode: Mode, wrong: bool) {
        for _ in 0..(seconds / 0.01) as usize {
            s.step(0.01, mode, wrong);
        }
    }

    #[test]
    fn from_splash_to_desktop() {
        let mut s = Scene::new(true);
        s.step(0.016, Mode::Login, false);
        // The splash's last picture, whole.
        assert!(s.shown == 1.0 && s.asking == 0.0 && s.cells.iter().all(|c| *c == 1.0));
        run(&mut s, 0.4, Mode::Login, false);
        assert_eq!(s.asking, 0.0);
        run(&mut s, 1.0, Mode::Login, false);
        assert!(s.still(Mode::Login, false) && !s.done());
        run(&mut s, 0.3, Mode::Checking, false);
        assert!(!s.still(Mode::Checking, false) && s.cells.iter().any(|c| *c > 0.5) && s.cells[27] == 0.0);
        run(&mut s, 0.2, Mode::Login, true);
        assert_eq!(s.wrong, 1.0);
        run(&mut s, 0.2, Mode::Welcome, false);
        assert!(s.cells[0] > s.cells[27] && !s.done());
        run(&mut s, 1.0, Mode::Welcome, false);
        assert!(s.done() && s.asking == 0.0);
    }

    #[test]
    fn after_logging_out() {
        let mut s = Scene::new(false);
        assert!(s.shown == 0.0 && s.asking == 1.0);
        run(&mut s, 0.6, Mode::Login, false);
        assert!(s.still(Mode::Login, false));
        // A very slow frame.
        s.step(30.0, Mode::Checking, false);
        assert!(s.checking <= 0.5 + f32::EPSILON);
    }

    #[test]
    fn middle() {
        assert_eq!(corner(2560, 1440), (1060, 560));
        assert_eq!(corner(1367, 769), (463, 224));
    }
}

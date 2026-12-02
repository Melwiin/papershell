//! Screens: which monitors are connected, which profile fits them, and what
//! would have to change.
//!
//! * [`randr`] reads the real screens (and only reads),
//! * [`server`] is the X server or a simulated one, for reading and changing,
//! * [`pending`] is a change waiting for "keep these changes?",
//! * [`profiles`] is `displays.toml` and the matching,
//! * [`layout`] arranges screens nobody has arranged yet, and checks layouts.
//!
//! Everything but `randr` is plain data in, plain data out, so it's tested with
//! made-up screens.

pub mod edid;
pub mod layout;
pub mod nvidia;
pub mod pending;
pub mod profiles;
pub mod randr;
pub mod server;

use serde::{Deserialize, Serialize};

/// Which monitor this is, as far as it tells us. Cheap monitors share serial
/// numbers, so two of the same model can have the same `Monitor` — the socket
/// they're plugged into is what tells those apart.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Monitor {
    /// Three letters, e.g. "HKC". Empty: no readable EDID.
    pub vendor: String,
    pub product: u16,
    pub serial: String,
    /// For people, e.g. "27E6QC".
    pub name: String,
}

impl Monitor {
    /// The same monitor (or an indistinguishable twin)? The name is only a label.
    pub fn same(&self, o: &Monitor) -> bool {
        self.vendor == o.vendor && self.product == o.product && self.serial == o.serial
    }

    pub fn label(&self) -> String {
        match (self.vendor.is_empty(), self.name.is_empty()) {
            (true, _) => "Unknown monitor".into(),
            (_, true) => format!("{} {}", self.vendor, self.product),
            _ => format!("{} {}", self.vendor, self.name),
        }
    }
}

/// A resolution and refresh rate. The rate is in millihertz, so 59.94 and 60
/// stay different and modes can be compared exactly.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Mode {
    pub width: u32,
    pub height: u32,
    pub mhz: u32,
}

impl Mode {
    pub fn new(width: u32, height: u32, hz: f64) -> Self {
        Mode { width, height, mhz: (hz * 1000.0).round() as u32 }
    }
    pub fn hz(self) -> f64 {
        self.mhz as f64 / 1000.0
    }
}

impl std::fmt::Display for Mode {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{}×{} @ {} Hz", self.width, self.height, hz(self.hz()))
    }
}

/// "144", "59.94"
pub fn hz(v: f64) -> String {
    let s = format!("{v:.2}");
    s.trim_end_matches('0').trim_end_matches('.').to_owned()
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Rotation {
    #[default]
    Normal,
    Left,
    Right,
    Inverted,
}

impl Rotation {
    /// As xrandr spells it.
    pub fn arg(self) -> &'static str {
        match self {
            Rotation::Normal => "normal",
            Rotation::Left => "left",
            Rotation::Right => "right",
            Rotation::Inverted => "inverted",
        }
    }
    pub fn sideways(self) -> bool {
        matches!(self, Rotation::Left | Rotation::Right)
    }
}

/// How a screen is being used right now.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Active {
    pub mode: Mode,
    pub x: i32,
    pub y: i32,
    pub rotation: Rotation,
    /// The picture is scaled (an xrandr transform); papershell doesn't do that.
    pub scaled: bool,
}

/// A connected monitor.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Screen {
    /// What xrandr and bspwm call it, e.g. "DP-0". Can change with the cable.
    pub connector: String,
    /// The physical socket, e.g. "displayport-2"; the same whatever the
    /// connector is called at the moment.
    pub socket: String,
    pub monitor: Monitor,
    pub modes: Vec<Mode>,
    /// The panel's own resolution, if it says so.
    pub native: Option<(u32, u32)>,
    pub primary: bool,
    /// `None`: connected but off.
    pub active: Option<Active>,
}

impl Screen {
    /// The fastest mode at the panel's own resolution. Not simply the biggest
    /// mode (monitors accept more than they can show) and not the "preferred"
    /// one (often 60 Hz on a 144 Hz panel).
    pub fn best_mode(&self) -> Option<Mode> {
        let (w, h) = self
            .native
            .or_else(|| self.modes.iter().max_by_key(|m| m.width * m.height).map(|m| (m.width, m.height)))?;
        self.modes.iter().copied().filter(|m| (m.width, m.height) == (w, h)).max_by_key(|m| m.mhz)
    }

    /// The closest this screen has to `want`: the mode itself, else the nearest
    /// rate at that resolution, else its best.
    pub fn closest_mode(&self, want: Mode) -> Option<Mode> {
        self.modes
            .iter()
            .copied()
            .filter(|m| (m.width, m.height) == (want.width, want.height))
            .min_by_key(|m| m.mhz.abs_diff(want.mhz))
            .or_else(|| self.best_mode())
    }
}

/// Everything connected, and what the graphics card can drive.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Setup {
    pub screens: Vec<Screen>,
    /// Disconnected outputs that still show a picture nobody sees.
    #[serde(default)]
    pub stale: Vec<String>,
    /// Every output there is and its socket, connected or not.
    #[serde(default)]
    pub sockets: Vec<(String, String)>,
    /// Screens that can be on at once.
    pub max_active: usize,
    /// Largest desktop the X server allows.
    pub max_size: (u32, u32),
}

#[cfg(test)]
pub(crate) mod fake {
    use super::*;

    pub fn monitor(name: &str) -> Monitor {
        Monitor { vendor: "HKC".into(), product: 10038, serial: "1".into(), name: name.into() }
    }

    /// A 2560×1440 screen like the real ones: 60 Hz "preferred", 144 possible,
    /// and a 4K mode it only accepts.
    pub fn screen(connector: &str, socket: &str, m: Monitor) -> Screen {
        Screen {
            connector: connector.into(),
            socket: socket.into(),
            monitor: m,
            modes: vec![
                Mode::new(2560, 1440, 60.0),
                Mode::new(2560, 1440, 144.0),
                Mode::new(2560, 1440, 120.0),
                Mode::new(3840, 2160, 59.94),
                Mode::new(1920, 1080, 119.88),
                Mode::new(1920, 1080, 60.0),
            ],
            native: Some((2560, 1440)),
            primary: false,
            active: None,
        }
    }

    pub fn other(connector: &str, socket: &str, w: u32, h: u32) -> Screen {
        Screen {
            connector: connector.into(),
            socket: socket.into(),
            monitor: Monitor { vendor: "DEL".into(), product: 7, serial: "ABC".into(), name: "P2419H".into() },
            modes: vec![Mode::new(w, h, 60.0), Mode::new(w, h, 50.0)],
            native: Some((w, h)),
            primary: false,
            active: None,
        }
    }

    pub fn on(mut s: Screen, x: i32, y: i32, primary: bool) -> Screen {
        s.active =
            Some(Active { mode: s.best_mode().unwrap(), x, y, rotation: Rotation::Normal, scaled: false });
        s.primary = primary;
        s
    }

    pub fn setup(screens: Vec<Screen>) -> Setup {
        Setup { screens, stale: vec![], sockets: vec![], max_active: 4, max_size: (32767, 32767) }
    }

    /// The desk this was written for: twins, main one on the right.
    pub fn desk() -> Setup {
        setup(vec![
            on(screen("DP-0", "displayport-2", monitor("27E6QC")), 2560, 0, true),
            on(screen("DP-2", "displayport-1", monitor("27E6QC")), 0, 0, false),
        ])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn best_mode_is_native_and_fast() {
        let s = fake::screen("DP-0", "x", fake::monitor("a"));
        assert_eq!(s.best_mode(), Some(Mode::new(2560, 1440, 144.0)));
    }

    #[test]
    fn closest_mode_prefers_the_resolution() {
        let s = fake::screen("DP-0", "x", fake::monitor("a"));
        assert_eq!(s.closest_mode(Mode::new(1920, 1080, 144.0)), Some(Mode::new(1920, 1080, 119.88)));
        assert_eq!(s.closest_mode(Mode::new(800, 600, 60.0)), s.best_mode());
    }

    #[test]
    fn rates_read_well() {
        assert_eq!(Mode::new(2560, 1440, 144.0).to_string(), "2560×1440 @ 144 Hz");
        assert_eq!(Mode::new(1920, 1080, 59.94).to_string(), "1920×1080 @ 59.94 Hz");
    }
}

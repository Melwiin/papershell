//! The bytes. Layouts as in the kernel's hid-playstation driver; trigger
//! effects as documented by the community.

use super::{Bus, rainbow};
use crate::config::{Controller as Settings, Trigger};

// ───────────── What it sends ─────────────

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Input {
    /// -1 to 1; y grows downwards.
    pub left: (f64, f64),
    pub right: (f64, f64),
    /// 0 to 1.
    pub l2: f64,
    pub r2: f64,
    pub buttons: Buttons,
    /// Fingers on the touchpad, 0 to 1 each way.
    pub touch: [Option<(f64, f64)>; 2],
    /// Counts up by one with every report.
    pub seq: u8,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Buttons {
    pub up: bool,
    pub right: bool,
    pub down: bool,
    pub left: bool,
    pub square: bool,
    pub cross: bool,
    pub circle: bool,
    pub triangle: bool,
    pub l1: bool,
    pub r1: bool,
    pub l2: bool,
    pub r2: bool,
    pub create: bool,
    pub options: bool,
    pub l3: bool,
    pub r3: bool,
    pub ps: bool,
    pub pad: bool,
    pub mute: bool,
}

impl Input {
    pub fn parse(b: &[u8]) -> Option<Input> {
        let d = match (b.first()?, b.len()) {
            (0x01, 64) => &b[1..],
            (0x31, 78) => &b[2..],
            _ => return None,
        };
        let stick = |i: usize| ((d[i] as f64 - 128.0) / 127.0).clamp(-1.0, 1.0);
        let (b0, b1, b2) = (d[7], d[8], d[9]);
        // Clockwise from up; 8: nothing.
        let hat = b0 & 0x0f;
        let touch = |i: usize| {
            let p = &d[i..i + 4];
            (p[0] & 0x80 == 0).then(|| {
                let x = p[1] as u32 | (p[2] as u32 & 0x0f) << 8;
                let y = (p[2] as u32) >> 4 | (p[3] as u32) << 4;
                ((x as f64 / 1919.0).min(1.0), (y as f64 / 1079.0).min(1.0))
            })
        };
        Some(Input {
            left: (stick(0), stick(1)),
            right: (stick(2), stick(3)),
            l2: d[4] as f64 / 255.0,
            r2: d[5] as f64 / 255.0,
            seq: d[6],
            buttons: Buttons {
                up: matches!(hat, 7 | 0 | 1),
                right: matches!(hat, 1..=3),
                down: matches!(hat, 3..=5),
                left: matches!(hat, 5..=7),
                square: b0 & 0x10 != 0,
                cross: b0 & 0x20 != 0,
                circle: b0 & 0x40 != 0,
                triangle: b0 & 0x80 != 0,
                l1: b1 & 0x01 != 0,
                r1: b1 & 0x02 != 0,
                l2: b1 & 0x04 != 0,
                r2: b1 & 0x08 != 0,
                create: b1 & 0x10 != 0,
                options: b1 & 0x20 != 0,
                l3: b1 & 0x40 != 0,
                r3: b1 & 0x80 != 0,
                ps: b2 & 0x01 != 0,
                pad: b2 & 0x02 != 0,
                mute: b2 & 0x04 != 0,
            },
            touch: [touch(32), touch(36)],
        })
    }
}

// ───────────── What it's told ─────────────

/// The part that's the same over USB and Bluetooth.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Output([u8; 47]);

// Which fields count.
const F0: usize = 0;
const F1: usize = 1;
const F2: usize = 38;
const MOTORS: usize = 2;
const R2: usize = 10;
const L2: usize = 21;
const REDUCE: usize = 36;
const LED_BRIGHTNESS: usize = 42;
const LEDS: usize = 43;
const RGB: usize = 44;

/// The driver's colour for the first player.
const SYSTEM_BLUE: (u8, u8, u8) = (0, 0, 0x40);

/// "#rrggbb"
pub fn color(s: &str) -> Option<(u8, u8, u8)> {
    let h = s.strip_prefix('#').filter(|h| h.len() == 6 && h.is_ascii())?;
    let n = u32::from_str_radix(h, 16).ok()?;
    Some(((n >> 16) as u8, (n >> 8) as u8, n as u8))
}

/// What the light shows with these settings. `None`: the system's choice.
pub fn light(s: &Settings, battery: Option<u32>) -> Option<(u8, u8, u8)> {
    let c = match s.light.as_str() {
        "color" => color(&s.color)?,
        "battery" => match battery.unwrap_or(100) {
            0..=20 => (255, 0, 0),
            21..=50 => (255, 110, 0),
            _ => (0, 255, 60),
        },
        "rainbow" => rainbow::hue(rainbow::clock(rainbow::period(s.rainbow_speed))),
        "off" => return Some((0, 0, 0)),
        _ => return None,
    };
    Some(dimmed(c, s.brightness))
}

pub fn dimmed((r, g, b): (u8, u8, u8), percent: u32) -> (u8, u8, u8) {
    let dim = |v: u8| ((v as u32 * percent.min(100) + 50) / 100) as u8;
    (dim(r), dim(g), dim(b))
}

/// The five lights under the touchpad, leftmost in the lowest bit.
pub fn leds(player: &str) -> Option<u8> {
    Some(match player {
        "off" => 0,
        "1" => 0b00100,
        "2" => 0b01010,
        "3" => 0b10101,
        "4" => 0b11011,
        "5" => 0b11111,
        _ => return None,
    })
}

fn trigger(t: &Trigger) -> [u8; 11] {
    let mut out = [0; 11];
    let strength = t.strength.clamp(1, 8);
    let start = t.start.min(8);
    // Ten zones along the way, three bits of force each.
    let (mut zones, mut force) = (0u16, 0u32);
    for i in start..10 {
        zones |= 1 << i;
        force |= (strength - 1) << (3 * i);
    }
    match t.effect.as_str() {
        "resistance" | "vibration" => {
            out[0] = if t.effect == "resistance" { 0x21 } else { 0x26 };
            out[1..3].copy_from_slice(&zones.to_le_bytes());
            out[3..7].copy_from_slice(&force.to_le_bytes());
            if t.effect == "vibration" {
                out[9] = 30; // Hz
            }
        }
        "click" => {
            let from = start.clamp(2, 7);
            let zones: u16 = 1 << from | 1 << (from + 1);
            out[0] = 0x25;
            out[1..3].copy_from_slice(&zones.to_le_bytes());
            out[3] = (strength - 1) as u8;
        }
        _ => out[0] = 0x05,
    }
    out
}

impl Output {
    fn new() -> Self {
        Output([0; 47])
    }

    pub fn rumble(strong: u8, weak: u8) -> Self {
        let mut o = Output::new();
        o.0[F0] = 0b11;
        // Newer firmware listens to this one.
        o.0[F2] = 0b100;
        (o.0[MOTORS], o.0[MOTORS + 1]) = (weak, strong);
        o
    }

    /// Only the colour of the light.
    pub fn lamp((r, g, b): (u8, u8, u8)) -> Self {
        let mut o = Output::new();
        o.0[F1] = 1 << 2;
        o.0[RGB..RGB + 3].copy_from_slice(&[r, g, b]);
        o
    }

    /// `None`: there's nothing to change.
    pub fn from(new: &Settings, old: Option<&Settings>, battery: Option<u32>) -> Option<Self> {
        let mut o = Output::new();
        let b = &mut o.0;
        let was = |f: fn(&Settings) -> bool| old.is_some_and(f);

        let rgb = light(new, battery).or(was(|s| light(s, None).is_some()).then_some(SYSTEM_BLUE));
        if let Some((r, g, bl)) = rgb {
            b[F1] |= 1 << 2;
            // (The driver ended the fade-in when it was connected.)
            b[RGB..RGB + 3].copy_from_slice(&[r, g, bl]);
        }
        let lights = leds(&new.player).or(was(|s| leds(&s.player).is_some()).then_some(0b00100));
        if let Some(l) = lights {
            b[F1] |= 1 << 4;
            b[F2] |= 1 << 0;
            // Bit 5: at once instead of fading.
            b[LEDS] = l | 1 << 5;
            b[LED_BRIGHTNESS] = match new.player_brightness.as_str() {
                "low" => 2,
                "medium" => 1,
                _ => 0,
            };
        }
        if new.rumble < 8 || was(|s| s.rumble < 8) {
            let less = 8 - new.rumble.clamp(1, 8) as u8;
            b[F1] |= 1 << 6;
            b[REDUCE] = less << 4 | less;
        }
        let triggers = [
            (R2, 1 << 2, &new.right_trigger, old.map(|s| &s.right_trigger)),
            (L2, 1 << 3, &new.left_trigger, old.map(|s| &s.left_trigger)),
        ];
        for (at, flag, t, before) in triggers {
            if t.on() || before.is_some_and(Trigger::on) {
                b[F0] |= flag;
                b[at..at + 11].copy_from_slice(&trigger(t));
            }
        }
        (b[F0] | b[F1] | b[F2] != 0).then_some(o)
    }

    /// As it goes over the wire.
    pub fn wire(&self, bus: Bus) -> Vec<u8> {
        match bus {
            Bus::Usb => {
                let mut v = vec![0x02];
                v.extend(self.0);
                v.resize(63, 0);
                v
            }
            Bus::Bluetooth => {
                let mut v = vec![0x31, 0x00, 0x10];
                v.extend(self.0);
                v.resize(74, 0);
                // The checksum also covers a byte that isn't sent.
                let crc = crc32(std::iter::once(0xa2).chain(v.iter().copied()));
                v.extend(crc.to_le_bytes());
                v
            }
        }
    }
}

fn crc32(bytes: impl Iterator<Item = u8>) -> u32 {
    !bytes.fold(!0u32, |mut c, b| {
        c ^= b as u32;
        for _ in 0..8 {
            c = (c >> 1) ^ (0xedb8_8320 & (c & 1).wrapping_neg());
        }
        c
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn idle() -> Vec<u8> {
        let mut v = vec![0u8; 64];
        v[0] = 1;
        v[1..5].fill(128);
        v[8] = 8;
        v[33] = 0x80;
        v[37] = 0x80;
        v
    }

    #[test]
    fn reads_reports() {
        let i = Input::parse(&idle()).unwrap();
        assert_eq!(i, Input::default());
        let mut v = idle();
        v[1] = 255;
        v[2] = 0;
        v[5] = 255;
        v[7] = 9;
        v[8] = 0x20 | 1; // cross, up-right
        v[9] = 0x21; // L1, options
        v[10] = 0x03; // PS, touchpad
        // x = 0x77f (1919), y = 0x437 (1079)
        v[33..37].copy_from_slice(&[0x05, 0x7f, 0x77, 0x43]);
        let i = Input::parse(&v).unwrap();
        assert_eq!((i.left, i.l2, i.seq), ((1.0, -1.0), 1.0, 9));
        let b = i.buttons;
        assert!(b.cross && b.up && b.right && !b.down && !b.left && b.l1 && b.options && b.ps && b.pad && !b.mute);
        assert_eq!(i.touch, [Some((1.0, 1.0)), None]);
        // Bluetooth: the same, shifted by one.
        let mut bt = vec![0x31, 0x10];
        bt.extend(&v[1..]);
        bt.resize(78, 0);
        assert_eq!(Input::parse(&bt), Some(i));
        assert_eq!(Input::parse(&[1; 10]), None); // the short Bluetooth report
        assert_eq!(Input::parse(&[]), None);
    }

    #[test]
    fn nothing_changes_by_default() {
        let d = Settings::default();
        assert_eq!(Output::from(&d, None, None), None);
        assert_eq!(Output::from(&d, Some(&d), Some(5)), None);
    }

    #[test]
    fn light_and_back() {
        let on = Settings { light: "color".into(), color: "#ff8000".into(), brightness: 50, ..Default::default() };
        let o = Output::from(&on, None, None).unwrap().0;
        assert_eq!((o[F0], o[F1], o[F2], &o[RGB..]), (0, 4, 0, &[128, 64, 0][..]));
        let o = Output::from(&Settings::default(), Some(&on), None).unwrap().0;
        assert_eq!(&o[RGB..], &[0, 0, 0x40]);
        let off = Settings { light: "off".into(), ..Default::default() };
        assert_eq!(light(&off, None), Some((0, 0, 0)));
        let bat = Settings { light: "battery".into(), ..Default::default() };
        assert_eq!(light(&bat, Some(10)), Some((255, 0, 0)));
        for bad in ["", "#12345", "112233", "#zzzzzz", "#ééé"] {
            assert_eq!(color(bad), None);
        }
    }

    #[test]
    fn a_lamp_touches_nothing_else() {
        let o = Output::lamp((1, 2, 3)).0;
        let set: Vec<usize> = (0..47).filter(|i| o[*i] != 0).collect();
        assert_eq!(set, [F1, RGB, RGB + 1, RGB + 2]);
        let r = Settings { light: "rainbow".into(), brightness: 50, ..Default::default() };
        let (r, g, b) = light(&r, None).unwrap();
        assert_eq!((r.max(g).max(b), r.min(g).min(b)), (128, 0));
    }

    #[test]
    fn triggers() {
        let t = |effect: &str, strength, start| trigger(&Trigger { effect: effect.into(), strength, start });
        assert_eq!(t("off", 1, 0)[0], 0x05);
        let r = t("resistance", 8, 0);
        assert_eq!(&r[..7], &[0x21, 0xff, 0x03, 0xff, 0xff, 0xff, 0x3f]);
        let c = t("click", 3, 0);
        assert_eq!(&c[..4], &[0x25, 0b1100, 0, 2]);
        assert_eq!(&t("click", 3, 99)[..4], &[0x25, 0x80, 0x01, 2]);
        assert_eq!(t("vibration", 1, 9)[9], 30);
    }

    #[test]
    fn on_the_wire() {
        let o = Output::rumble(1, 2);
        let usb = o.wire(Bus::Usb);
        assert_eq!((usb.len(), usb[0], usb[3], usb[4]), (63, 2, 2, 1));
        let bt = o.wire(Bus::Bluetooth);
        assert_eq!((bt.len(), bt[0], bt[2]), (78, 0x31, 0x10));
        assert_eq!(crc32(b"123456789".iter().copied()), 0xcbf4_3926);
    }
}

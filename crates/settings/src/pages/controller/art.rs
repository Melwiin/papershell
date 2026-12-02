//! The controller as a line drawing that shows what it's doing.
//!
//! Drawn in millimetres: x = 0 is the middle, y grows downwards from the
//! trigger tips. The left half is the right half mirrored.

use std::f64::consts::TAU;

use gtk::{cairo, gdk, gsk};
use papershell_core::controller::report::{Buttons, Input};

/// Size of the drawing in millimetres.
pub const SIZE: (f64, f64) = (176.0, 120.0);

const BODY: &str = "M0,15 L33.4,15 C34.6,12.6 38,11.6 45,11.4 C57,11.2 64,14.5 67,22 C72,35 76.4,52 79,72 C81,89 79.6,103 73.4,108 C68,111.6 61.4,109 58,101.6 C54,92.6 50.6,84.4 45.4,80.8 C42,78.6 38,78.6 34,78.6 L0,78.6";
const SPLIT: &str = "M34.2,15.2 C34.4,26 32.4,38 30.2,46.6 C29.6,49.6 31.6,51 35,52 C41.6,54.2 45.6,60 46.4,67 C46.8,72 46.4,77 46.8,81.8";
const PAD: &str = "M0,15 L31.4,15 C31.6,26 29.6,38 27.2,46 C26.4,48.4 24.8,49.4 22,49.4 L0,49.4";
const LIGHT: &str = "M32.9,18 C32.7,27.6 31,38 28.8,46.2 C28.6,47 28.4,47.6 28,48.2";
const SHOULDER: &str = "M39.4,11.6 C39.4,8.6 41,7.4 45,7.3 C55,7.2 62.6,8.6 65.4,18.4 C61,12.6 54,11.2 45,11.4 C43,11.4 41,11.5 39.4,11.8";
const TRIGGER: &str = "M42.4,7.3 C42.6,3.2 45,0.8 49.6,0.8 C56.6,0.8 60.6,4.4 62.2,11.6 C58,8.2 52,7.2 45,7.3 Z";
const PETAL: &str = "M-3.3,-9.6 C-3.3,-10.6 -2.6,-11.2 -1.8,-11.2 L1.8,-11.2 C2.6,-11.2 3.3,-10.6 3.3,-9.6 L3.3,-5.2 L0.5,-2.4 C0.2,-2.1 -0.2,-2.1 -0.5,-2.4 L-3.3,-5.2 Z";

const DPAD: (f64, f64) = (-52.5, 37.0);
const FACE: (f64, f64) = (52.5, 37.0);
const STICK_Y: f64 = 65.6;
const STICK_X: f64 = 26.5;

pub struct Ink {
    pub text: gdk::RGBA,
    pub muted: gdk::RGBA,
    pub bg: gdk::RGBA,
}

/// What it looks like right now.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Look {
    /// `None`: whatever the system or a game chose, which can't be asked.
    pub light: Option<(u8, u8, u8)>,
    pub leds: u8,
    pub input: Input,
}

struct Pen<'a> {
    c: &'a cairo::Context,
    ink: &'a Ink,
}

impl Pen<'_> {
    fn color(&self, k: &gdk::RGBA) {
        self.c.set_source_rgba(k.red().into(), k.green().into(), k.blue().into(), k.alpha().into());
    }
    fn trace(&self, d: &str) {
        self.c.new_path();
        if let Ok(p) = gsk::Path::parse(d) {
            p.to_cairo(self.c);
        }
    }
    fn stroke(&self, k: &gdk::RGBA) {
        self.color(k);
        let _ = self.c.stroke();
    }
    /// Right half, then left half.
    fn both(&self, f: impl Fn(&Self, bool)) {
        for left in [false, true] {
            let _ = self.c.save();
            if left {
                self.c.scale(-1.0, 1.0);
            }
            f(self, left);
            let _ = self.c.restore();
        }
    }
    fn circle(&self, x: f64, y: f64, r: f64) {
        self.c.new_path();
        self.c.arc(x, y, r, 0.0, TAU);
    }
    fn pill(&self, x: f64, y: f64, w: f64, h: f64) {
        let r = w.min(h) / 2.0;
        self.c.new_path();
        self.c.arc(x + w - r, y + r, r, -TAU / 4.0, 0.0);
        self.c.arc(x + w - r, y + h - r, r, 0.0, TAU / 4.0);
        self.c.arc(x + r, y + h - r, r, TAU / 4.0, TAU / 2.0);
        self.c.arc(x + r, y + r, r, TAU / 2.0, TAU * 0.75);
        self.c.close_path();
    }
    /// The current path: outlined, and filled while pressed.
    fn key(&self, pressed: bool) {
        if pressed {
            self.color(&self.ink.text);
            let _ = self.c.fill_preserve();
        }
        self.stroke(&self.ink.text);
    }
    /// The ink for a symbol on a key.
    fn on(&self, pressed: bool) -> &gdk::RGBA {
        if pressed { &self.ink.bg } else { &self.ink.muted }
    }
}

/// The light as the eye sees it: dim values still look like their colour.
pub fn glow((r, g, b): (u8, u8, u8)) -> Option<(f64, f64, f64)> {
    let max = r.max(g).max(b) as f64 / 255.0;
    if max == 0.0 {
        return None;
    }
    let k = (0.45 + 0.55 * max) / max / 255.0;
    Some((r as f64 * k, g as f64 * k, b as f64 * k))
}

pub fn draw(c: &cairo::Context, w: f64, h: f64, ink: &Ink, look: &Look) {
    let s = (w / SIZE.0).min(h / SIZE.1);
    let _ = c.save();
    c.translate(w / 2.0, (h - SIZE.1 * s) / 2.0 + 4.0 * s);
    c.scale(s, s);
    // Always the same hairline on screen.
    let hair = 1.3 / s;
    c.set_line_width(hair);
    c.set_line_cap(cairo::LineCap::Round);
    c.set_line_join(cairo::LineJoin::Round);
    let p = Pen { c, ink };
    let (i, b) = (&look.input, &look.input.buttons);

    triggers(&p, i);
    p.both(|p, left| {
        p.trace(SHOULDER);
        p.key(if left { b.l1 } else { b.r1 });
    });
    p.both(|p, _| {
        for d in [BODY, SPLIT] {
            p.trace(d);
            // No cap where the halves meet.
            c.set_line_cap(cairo::LineCap::Butt);
            p.stroke(&ink.text);
            c.set_line_cap(cairo::LineCap::Round);
        }
    });

    // The light, spilling onto the shell around it.
    if let Some((r, g, bl)) = look.light.and_then(glow) {
        p.both(|p, _| {
            for (width, alpha) in [(8.0, 0.05), (5.4, 0.08), (3.2, 0.16), (1.2, 1.0)] {
                p.trace(LIGHT);
                c.set_line_width(width);
                c.set_source_rgba(r, g, bl, alpha);
                let _ = c.stroke();
            }
        });
        c.set_line_width(hair);
    } else {
        p.both(|p, _| {
            p.trace(LIGHT);
            p.stroke(&ink.muted);
        });
    }

    touchpad(&p, i, b.pad);
    dpad(&p, b);
    face(&p, b);
    stick(&p, -STICK_X, i.left, b.l3);
    stick(&p, STICK_X, i.right, b.r3);

    for (x, tilt, on) in [(-39.2, -0.14, b.create), (39.2, 0.14, b.options)] {
        let _ = c.save();
        c.translate(x, 23.3);
        c.rotate(tilt);
        p.pill(-1.3, -3.3, 2.6, 6.6);
        let _ = c.restore();
        p.key(on);
    }

    // Player lights, speaker, PS and mute.
    for n in 0..5 {
        c.new_path();
        c.rectangle((n as f64 - 2.0) * 4.0 - 1.2, 50.6, 2.4, 0.9);
        if look.leds & 1 << n != 0 {
            p.color(&ink.text);
            let _ = c.fill_preserve();
        }
        c.set_line_width(hair * 0.6);
        p.stroke(&ink.muted);
        c.set_line_width(hair);
    }
    p.color(&ink.muted);
    for (y, n) in [(54.6, 9), (56.4, 8), (58.2, 7)] {
        for k in 0..n {
            p.circle((k as f64 - (n - 1) as f64 / 2.0) * 1.9, y, 0.36);
            let _ = c.fill();
        }
    }
    p.circle(0.0, 65.6, 3.6);
    p.key(b.ps);
    p.trace("M-1,67.7 L-1,63.6 C1.8,63.6 1.8,66 -1,66");
    p.stroke(p.on(b.ps));
    p.pill(-3.2, 72.2, 6.4, 1.9);
    p.key(b.mute);
    let _ = c.restore();
}

fn triggers(p: &Pen, i: &Input) {
    p.both(|p, left| {
        let v = if left { i.l2 } else { i.r2 };
        p.trace(TRIGGER);
        if v > 0.01 {
            // Fills up as it's pulled.
            let _ = p.c.save();
            p.c.clip_preserve();
            let (top, bottom) = (0.4, 12.0);
            p.c.new_path();
            p.c.rectangle(38.0, bottom - (bottom - top) * v, 30.0, bottom);
            p.color(&p.ink.text);
            let _ = p.c.fill();
            let _ = p.c.restore();
            p.trace(TRIGGER);
        }
        p.stroke(&p.ink.text);
    });
}

fn touchpad(p: &Pen, i: &Input, pressed: bool) {
    p.both(|p, _| {
        p.trace(PAD);
        p.color(&p.ink.bg);
        let _ = p.c.fill_preserve();
        if pressed {
            let mut k = p.ink.text;
            k.set_alpha(0.12);
            p.color(&k);
            let _ = p.c.fill_preserve();
        }
        p.c.set_line_cap(cairo::LineCap::Butt);
        p.stroke(&p.ink.text);
        p.c.set_line_cap(cairo::LineCap::Round);
    });
    for (x, y) in i.touch.iter().flatten() {
        // The pad narrows towards the bottom.
        let half = 29.5 - 4.5 * y;
        p.circle((x * 2.0 - 1.0) * half, 17.5 + y * 29.5, 2.4);
        p.color(&p.ink.text);
        let _ = p.c.fill();
    }
}

fn dpad(p: &Pen, b: &Buttons) {
    for (turn, on) in [(0.0, b.up), (0.25, b.right), (0.5, b.down), (0.75, b.left)] {
        let _ = p.c.save();
        p.c.translate(DPAD.0, DPAD.1);
        p.c.rotate(turn * TAU);
        p.trace(PETAL);
        p.key(on);
        let _ = p.c.restore();
    }
}

fn face(p: &Pen, b: &Buttons) {
    let keys = [
        (0.0, -10.4, b.triangle, "M0,-2.4 L2.3,1.6 L-2.3,1.6 Z"),
        (10.4, 0.0, b.circle, ""),
        (0.0, 10.4, b.cross, "M-1.8,-1.8 L1.8,1.8 M1.8,-1.8 L-1.8,1.8"),
        (-10.4, 0.0, b.square, "M-1.8,-1.8 L1.8,-1.8 L1.8,1.8 L-1.8,1.8 Z"),
    ];
    for (dx, dy, on, symbol) in keys {
        let _ = p.c.save();
        p.c.translate(FACE.0 + dx, FACE.1 + dy);
        p.circle(0.0, 0.0, 4.9);
        p.key(on);
        if symbol.is_empty() {
            p.circle(0.0, 0.0, 2.1);
        } else {
            p.trace(symbol);
        }
        p.stroke(p.on(on));
        let _ = p.c.restore();
    }
}

fn stick(p: &Pen, x: f64, (sx, sy): (f64, f64), pressed: bool) {
    p.circle(x, STICK_Y, 11.6);
    p.color(&p.ink.bg);
    let _ = p.c.fill_preserve();
    p.stroke(&p.ink.text);
    let (cx, cy) = (x + sx * 2.9, STICK_Y + sy * 2.9);
    p.circle(cx, cy, 8.4);
    p.color(&p.ink.bg);
    let _ = p.c.fill_preserve();
    p.key(pressed);
    p.circle(cx, cy, 6.2);
    p.stroke(p.on(pressed));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_path_parses() {
        for d in [BODY, SPLIT, PAD, LIGHT, SHOULDER, TRIGGER, PETAL] {
            assert!(gsk::Path::parse(d).is_ok(), "{d}");
        }
    }

    #[test]
    fn dim_light_keeps_its_hue() {
        assert_eq!(glow((0, 0, 0)), None);
        let (r, _, b) = glow((0, 0, 64)).unwrap();
        assert!(r == 0.0 && b > 0.5 && b < 1.0);
        assert_eq!(glow((255, 0, 0)).unwrap().0, 1.0);
    }
}

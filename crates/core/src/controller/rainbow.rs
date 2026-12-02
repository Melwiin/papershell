//! The light running through all colours.
//!
//! The shell drives the controller and the settings app draws a preview. Both
//! follow the clock, so they show the same colour without talking.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Seconds for one round, from 30 (speed 1) to 1 (speed 100).
pub fn period(speed: u32) -> f64 {
    let s = (speed.clamp(1, 100) - 1) as f64 / 99.0;
    30.0 * (1.0f64 / 30.0).powf(s)
}

/// A hue (0–1) at full strength.
pub fn hue(h: f64) -> (u8, u8, u8) {
    let f = |n: f64| {
        let k = (n + h * 6.0) % 6.0;
        ((1.0 - k.min(4.0 - k).clamp(0.0, 1.0)) * 255.0).round() as u8
    };
    (f(5.0), f(3.0), f(1.0))
}

/// Where on the round the clock is.
pub fn clock(period: f64) -> f64 {
    let t = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0);
    (t / period).fract()
}

/// Follows the clock, but glides when the speed changes instead of jumping.
pub struct Phase(f64);

impl Phase {
    pub fn new(period: f64) -> Self {
        Phase(clock(period))
    }

    pub fn advance(&mut self, by: Duration, period: f64) -> f64 {
        self.towards(by, period, clock(period))
    }

    fn towards(&mut self, by: Duration, period: f64, target: f64) -> f64 {
        let dt = by.as_secs_f64().min(0.25);
        self.0 += dt / period;
        // The shorter way round.
        let off = (target - self.0 + 0.5).rem_euclid(1.0) - 0.5;
        self.0 = (self.0 + off * (1.0 - (-1.5 * dt).exp())).rem_euclid(1.0);
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speeds() {
        assert!((period(1) - 30.0).abs() < 1e-9 && (period(100) - 1.0).abs() < 1e-9);
        assert_eq!(period(0), period(1));
        assert_eq!(period(999), period(100));
        for s in 2..=100 {
            assert!(period(s) < period(s - 1));
        }
    }

    #[test]
    fn glides_to_the_clock_without_jumps() {
        let (mut p, mut t) = (Phase(0.0), 0.45);
        let step = Duration::from_millis(33);
        let mut before = p.0;
        for _ in 0..200 {
            t = (t + 0.033 / 4.0) % 1.0;
            let now = p.towards(step, 4.0, t);
            let moved = (now - before + 0.5).rem_euclid(1.0) - 0.5;
            assert!(moved.abs() < 0.04, "{moved}");
            before = now;
        }
        assert!(((t - p.0 + 0.5).rem_euclid(1.0) - 0.5).abs() < 0.01);
    }
}

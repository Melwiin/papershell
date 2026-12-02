//! Dragging windows with Super + left button.
//!
//! A tiled window is lifted out of the layout while it's held and tiled again where
//! it's let go: in the half of the window under the pointer that the pointer is in.
//! Floating windows just move.
//!
//! bspwm can't: during its own drags it answers nobody. Our grab is on the root
//! window, which comes before bspwm's on the windows, so bspwm's settings stay as
//! they are and its own drag is back as soon as this is off.

use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;
use x11rb::connection::Connection;
use x11rb::protocol::Event;
use x11rb::protocol::xproto::*;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

use crate::x11::Rect;

/// Less isn't a drag.
const SLACK: i32 = 8;
/// Of its tiled size, while it's held.
const SHRINK: f64 = 0.85;
/// Mice report up to 8000 times a second; screens don't show that many.
const PACE: Duration = Duration::from_millis(4);
/// On a window while it's held, so that picom doesn't animate every step.
const HELD: &[u8] = b"_PAPERSHELL_HELD";

type Res<T> = Result<T, Box<dyn std::error::Error>>;

fn bspc(args: &[&str]) -> Option<String> {
    let out = Command::new("bspc").args(args).stderr(Stdio::null()).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

fn tree(args: &[&str]) -> Option<Value> {
    serde_json::from_str(&bspc(args)?).ok()
}

fn rect(v: &Value) -> Option<Rect> {
    let n = |k: &str| v[k].as_i64();
    Some(Rect { x: n("x")? as i32, y: n("y")? as i32, w: n("width")? as u32, h: n("height")? as u32 })
}

fn inside(r: &Rect, (x, y): (i32, i32)) -> bool {
    x >= r.x && y >= r.y && x < r.x + r.w as i32 && y < r.y + r.h as i32
}

/// Squared distance to a rectangle.
fn distance(r: &Rect, (x, y): (i32, i32)) -> i64 {
    let off = |v: i32, from: i32, len: u32| (from - v).max(v - (from + len as i32)).max(0) as i64;
    off(x, r.x, r.w).pow(2) + off(y, r.y, r.h).pow(2)
}

// ───────────────────────────── Where it goes ─────────────────────────────

#[derive(Debug, PartialEq)]
enum Goal {
    /// Beside this window, on that side.
    Split(u64, &'static str),
    /// Somewhere on this desktop: there's nothing to split.
    Desktop(u64),
}

/// The tiled windows of a desktop, where the layout has them.
fn leaves(node: &Value, out: &mut Vec<(u64, Rect)>) {
    if node.is_null() {
        return;
    }
    let state = node["client"]["state"].as_str().unwrap_or("");
    let shown = node["vacant"] != true && node["hidden"] != true;
    if let (true, "tiled" | "pseudo_tiled", Some(id), Some(r)) = (shown, state, node["id"].as_u64(), rect(&node["rectangle"])) {
        out.push((id, r));
    }
    leaves(&node["firstChild"], out);
    leaves(&node["secondChild"], out);
}

/// The half of `r` the point is in, along the longer side.
fn side(r: &Rect, (x, y): (i32, i32)) -> &'static str {
    if r.w >= r.h {
        if x < r.x + r.w as i32 / 2 { "west" } else { "east" }
    } else if y < r.y + r.h as i32 / 2 {
        "north"
    } else {
        "south"
    }
}

fn goal(desktop: &Value, held: u64, at: (i32, i32)) -> Option<Goal> {
    let id = desktop["id"].as_u64()?;
    let mut all = Vec::new();
    leaves(&desktop["root"], &mut all);
    all.retain(|(n, _)| *n != held);
    // The one under the pointer, or (in the gaps) the nearest.
    let best = all.iter().min_by_key(|(_, r)| if inside(r, at) { -1 } else { distance(r, at) });
    Some(match best {
        // In monocle they're all in the same place; sides mean nothing.
        Some((n, r)) if desktop["layout"] != "monocle" => Goal::Split(*n, side(r, at)),
        _ => Goal::Desktop(id),
    })
}

/// The desktop shown where the point is.
fn desktop_at(monitors: &[Value], at: (i32, i32)) -> Option<&Value> {
    let m = monitors.iter().find(|m| rect(&m["rectangle"]).is_some_and(|r| inside(&r, at)))?;
    m["desktops"].as_array()?.iter().find(|d| d["id"] == m["focusedDesktopId"])
}

/// Where to hold it: the pointer stays at the same spot of the smaller window.
fn shrunk(r: &Rect, (x, y): (i32, i32)) -> Rect {
    let k = |v: u32| ((v as f64 * SHRINK) as u32).max(1);
    let (w, h) = (k(r.w), k(r.h));
    let at = |v: i32, from: i32, old: u32, new: u32| v - ((v - from) as f64 / old.max(1) as f64 * new as f64) as i32;
    Rect { x: at(x, r.x, r.w, w), y: at(y, r.y, r.h, h), w, h }
}

// ───────────────────────────── A window in the hand ─────────────────────────────

struct Held {
    id: u32,
    /// "tiled" or "pseudo_tiled": goes back into the layout.
    tiled: Option<String>,
    /// Where it was when the pointer was at `from`.
    base: Rect,
    from: (i32, i32),
}

impl Held {
    fn node(&self) -> String {
        format!("0x{:08X}", self.id)
    }

    /// Take a window in the hand, if it's one that can be dragged.
    fn find(id: u32, from: (i32, i32)) -> Option<Held> {
        let n = tree(&["query", "-T", "-n", &format!("0x{id:08X}")])?;
        let c = &n["client"];
        let state = c["state"].as_str()?;
        let (tiled, base) = match state {
            "tiled" | "pseudo_tiled" => (Some(state.to_owned()), rect(&c["tiledRectangle"])?),
            "floating" => (None, rect(&c["floatingRectangle"])?),
            _ => return None,
        };
        Some(Held { id, tiled, base, from })
    }

    fn lift(&mut self, conn: &RustConnection, now: (i32, i32)) -> Res<()> {
        let held = conn.intern_atom(false, HELD)?.reply()?.atom;
        conn.change_property32(PropMode::REPLACE, self.id, held, AtomEnum::CARDINAL, &[1])?;
        if self.tiled.is_some() {
            bspc(&["node", &self.node(), "-t", "floating"]);
            self.base = shrunk(&self.base, self.from);
            let to = self.at(now);
            let size = ConfigureWindowAux::new().x(to.0).y(to.1).width(self.base.w).height(self.base.h);
            conn.configure_window(self.id, &size)?;
        }
        conn.flush()?;
        Ok(())
    }

    fn at(&self, now: (i32, i32)) -> (i32, i32) {
        (self.base.x + now.0 - self.from.0, self.base.y + now.1 - self.from.1)
    }

    /// bspwm gets the request and moves the window, to other screens as well.
    fn follow(&self, conn: &RustConnection, now: (i32, i32)) -> Res<()> {
        let (x, y) = self.at(now);
        conn.configure_window(self.id, &ConfigureWindowAux::new().x(x).y(y))?;
        conn.flush()?;
        Ok(())
    }

    /// Let go. `None`: nowhere in particular.
    fn release(&self, conn: &RustConnection, goal: Option<Goal>) -> Res<()> {
        let held = conn.intern_atom(false, HELD)?.reply()?.atom;
        conn.delete_property(self.id, held)?;
        conn.sync()?;
        let Some(state) = &self.tiled else { return Ok(()) };
        let me = self.node();
        match goal {
            Some(Goal::Split(n, side)) => {
                let n = format!("0x{n:08X}");
                bspc(&["node", &n, "-p", side, "-o", "0.5"]);
                if bspc(&["node", &me, "-n", &n]).is_none() {
                    bspc(&["node", &n, "-p", "cancel"]);
                }
            }
            Some(Goal::Desktop(d)) => {
                bspc(&["node", &me, "-d", &format!("0x{d:08X}")]);
            }
            None => {}
        }
        bspc(&["node", &me, "-t", state]);
        Ok(())
    }
}

/// All monitors with everything on them.
fn monitors() -> Vec<Value> {
    bspc(&["query", "-M"])
        .unwrap_or_default()
        .lines()
        .filter_map(|m| tree(&["query", "-T", "-m", m]))
        .collect()
}

// ───────────────────────────── The mouse ─────────────────────────────

fn point(x: i16, y: i16) -> (i32, i32) {
    (x as i32, y as i32)
}

/// From the press until the button is let go (the grab lasts that long).
fn drag(conn: &RustConnection, press: &ButtonPressEvent) -> Res<()> {
    let from = point(press.root_x, press.root_y);
    let mut held = if press.child == 0 { None } else { Held::find(press.child, from) };
    let (mut now, mut lifted) = (from, false);
    loop {
        // Only the latest position counts.
        let mut ev = conn.wait_for_event()?;
        let mut over = false;
        loop {
            match ev {
                Event::MotionNotify(e) => now = point(e.root_x, e.root_y),
                Event::ButtonRelease(e) if e.detail == press.detail => {
                    now = point(e.root_x, e.root_y);
                    over = true;
                }
                _ => {}
            }
            match conn.poll_for_event()? {
                Some(next) if !over => ev = next,
                _ => break,
            }
        }
        if let Some(h) = held.as_mut() {
            let far = (now.0 - from.0).abs().max((now.1 - from.1).abs()) >= SLACK;
            if !lifted && far {
                lifted = true;
                h.lift(conn, now)?;
            }
            if lifted {
                h.follow(conn, now)?;
            }
        }
        if over {
            break;
        }
        std::thread::sleep(PACE);
    }
    if let Some(h) = held.filter(|_| lifted) {
        let goal = h.tiled.as_ref().and_then(|_| goal(desktop_at(&monitors(), now)?, h.id as u64, now));
        h.release(conn, goal)?;
        bspc(&["node", &h.node(), "-f"]);
    }
    Ok(())
}

fn modifier(name: &str) -> Option<ModMask> {
    Some(match name.trim() {
        "shift" => ModMask::SHIFT,
        "control" => ModMask::CONTROL,
        "mod1" => ModMask::M1,
        "mod2" => ModMask::M2,
        "mod3" => ModMask::M3,
        "mod4" => ModMask::M4,
        "mod5" => ModMask::M5,
        _ => return None,
    })
}

pub struct Drag {
    conn: Arc<RustConnection>,
    root: Window,
    modifier: ModMask,
    on: std::cell::Cell<bool>,
}

impl Drag {
    pub fn start() -> Res<Drag> {
        let (conn, screen) = x11rb::connect(None)?;
        let root = conn.setup().roots[screen].root;
        let conn = Arc::new(conn);
        let name = bspc(&["config", "pointer_modifier"]).unwrap_or_default();
        let modifier = modifier(&name).unwrap_or(ModMask::M4);
        let c = conn.clone();
        std::thread::Builder::new().name("drag".into()).spawn(move || {
            loop {
                let ev = match c.wait_for_event() {
                    Ok(ev) => ev,
                    Err(e) => return eprintln!("papershell: dragging: {e}"),
                };
                match ev {
                    Event::ButtonPress(e) => {
                        if let Err(e) = drag(&c, &e) {
                            eprintln!("papershell: dragging: {e}");
                        }
                    }
                    // A window that went away, or a grab someone else has.
                    Event::Error(e) => eprintln!("papershell: dragging: {:?}", e.error_kind),
                    _ => {}
                }
            }
        })?;
        Ok(Drag { conn, root, modifier, on: Default::default() })
    }

    pub fn set(&self, on: bool) {
        if self.on.replace(on) == on {
            return;
        }
        let r = || -> Res<()> {
            // With Caps Lock and Num Lock, too.
            for locks in [ModMask::default(), ModMask::LOCK, ModMask::M2, ModMask::LOCK | ModMask::M2] {
                let mods = self.modifier | locks;
                if on {
                    let events = EventMask::BUTTON_PRESS | EventMask::BUTTON_RELEASE | EventMask::BUTTON_MOTION;
                    let mode = GrabMode::ASYNC;
                    self.conn.grab_button(false, self.root, events, mode, mode, 0u32, 0u32, ButtonIndex::M1, mods)?;
                } else {
                    self.conn.ungrab_button(ButtonIndex::M1, self.root, mods)?;
                }
            }
            self.conn.flush()?;
            Ok(())
        };
        if let Err(e) = r() {
            eprintln!("papershell: dragging: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn leaf(id: u64, state: &str, x: i32, y: i32, w: u32, h: u32) -> Value {
        json!({"id": id, "vacant": state == "floating", "hidden": false, "firstChild": null, "secondChild": null,
            "rectangle": {"x": x, "y": y, "width": w, "height": h},
            "client": {"state": state}})
    }

    /// 1 | 2 over 3, and a floating 4.
    fn desktop() -> Value {
        let split = |a: Value, b: Value| json!({"id": 99, "client": null, "firstChild": a, "secondChild": b});
        let right = split(leaf(2, "tiled", 500, 0, 500, 400), leaf(3, "pseudo_tiled", 500, 400, 500, 600));
        let root = split(leaf(1, "tiled", 0, 0, 500, 1000), split(right, leaf(4, "floating", 0, 0, 1000, 1000)));
        json!({"id": 7, "layout": "tiled", "root": root})
    }

    #[test]
    fn goals() {
        let d = desktop();
        let g = |x, y| goal(&d, 4, (x, y)).unwrap();
        // Tall: over or under. Wide: left or right.
        assert_eq!(g(250, 100), Goal::Split(1, "north"));
        assert_eq!(g(250, 900), Goal::Split(1, "south"));
        assert_eq!(g(600, 200), Goal::Split(2, "west"));
        assert_eq!(g(900, 200), Goal::Split(2, "east"));
        assert_eq!(g(700, 950), Goal::Split(3, "south"));
        // Outside: the nearest. Never itself.
        assert_eq!(g(1200, 100), Goal::Split(2, "east"));
        assert_eq!(goal(&d, 1, (100, 500)), Some(Goal::Split(3, "north")));
    }

    #[test]
    fn nothing_to_split() {
        let empty = json!({"id": 7, "layout": "tiled", "root": null});
        assert_eq!(goal(&empty, 1, (0, 0)), Some(Goal::Desktop(7)));
        let mut mono = desktop();
        mono["layout"] = json!("monocle");
        assert_eq!(goal(&mono, 4, (10, 10)), Some(Goal::Desktop(7)));
        let alone = json!({"id": 7, "layout": "tiled", "root": leaf(1, "tiled", 0, 0, 10, 10)});
        assert_eq!(goal(&alone, 1, (5, 5)), Some(Goal::Desktop(7)));
        let full = json!({"id": 7, "layout": "tiled", "root": leaf(2, "fullscreen", 0, 0, 10, 10)});
        assert_eq!(goal(&full, 1, (5, 5)), Some(Goal::Desktop(7)));
    }

    #[test]
    fn screens() {
        let m = |x: i32, shown: u64| {
            json!({"rectangle": {"x": x, "y": 0, "width": 100, "height": 100}, "focusedDesktopId": shown,
                "desktops": [{"id": shown - 1}, {"id": shown}]})
        };
        let all = [m(0, 2), m(100, 4)];
        assert_eq!(desktop_at(&all, (50, 50)).unwrap()["id"], 2);
        assert_eq!(desktop_at(&all, (100, 50)).unwrap()["id"], 4);
        assert!(desktop_at(&all, (300, 50)).is_none());
    }

    #[test]
    fn in_the_hand() {
        let r = shrunk(&Rect { x: 0, y: 0, w: 1000, h: 400 }, (500, 400));
        assert_eq!((r.x, r.y, r.w, r.h), (75, 60, 850, 340));
        // Grabbed at the corner, it stays there.
        let r = shrunk(&Rect { x: 10, y: 20, w: 100, h: 100 }, (10, 20));
        assert_eq!((r.x, r.y), (10, 20));
    }

    /// Against the running bspwm, with windows of its own on a desktop nobody sees:
    ///   DRAG_DESKTOP=六 DRAG_WINDOW=0x… cargo test -p papershell drag_live -- --ignored
    #[test]
    #[ignore = "moves a window"]
    fn drag_live() {
        let (Ok(d), Ok(w)) = (std::env::var("DRAG_DESKTOP"), std::env::var("DRAG_WINDOW")) else { panic!("which?") };
        let id = u32::from_str_radix(w.trim_start_matches("0x"), 16).unwrap();
        let (conn, _) = x11rb::connect(None).unwrap();
        let desk = || tree(&["query", "-T", "-d", &d]).unwrap();
        let count = |v: &Value| {
            let mut l = Vec::new();
            leaves(&v["root"], &mut l);
            l.len()
        };
        let n = count(&desk());
        let mut from = (0, 0);
        let mut h = Held::find(id, from).expect("tiled");
        from = (h.base.x + 50, h.base.y + 50);
        h.from = from;
        let now = (from.0 + 60, from.1 + 40);
        h.lift(&conn, now).unwrap();
        for i in 0..20 {
            h.follow(&conn, (now.0 + i, now.1)).unwrap();
        }
        conn.sync().unwrap();
        std::thread::sleep(Duration::from_millis(300));
        // bspwm knows where it is.
        let c = tree(&["query", "-T", "-n", &h.node()]).unwrap();
        assert_eq!(c["client"]["state"], "floating");
        let r = rect(&c["client"]["floatingRectangle"]).unwrap();
        assert_eq!(((r.x, r.y), r.w, r.h), (h.at((now.0 + 19, now.1)), h.base.w, h.base.h));
        assert_eq!(count(&desk()), n - 1, "the others close up");
        // Over the last one, at its lower right.
        let mut l = Vec::new();
        leaves(&desk()["root"], &mut l);
        let (target, t) = l.last().unwrap();
        let spot = (t.x + t.w as i32 - 5, t.y + t.h as i32 - 5);
        let g = goal(&desk(), id as u64, spot).unwrap();
        assert_eq!(g, Goal::Split(*target, side(t, spot)));
        h.release(&conn, Some(g)).unwrap();
        std::thread::sleep(Duration::from_millis(200));
        l.clear();
        leaves(&desk()["root"], &mut l);
        let mine = l.iter().find(|(n, _)| *n == id as u64).expect("tiled again").1;
        assert!(inside(&mine, spot), "where it was let go");
    }
}

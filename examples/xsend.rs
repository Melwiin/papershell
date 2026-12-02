//! Dev tool: simulate input on the live X display to test papershell's UI.
//!
//!   cargo run --example xsend -- key <Right|Left|Return|Escape|Tab|t|...> [--focus <title-prefix>]
//!   cargo run --example xsend -- click <x> <y> [button]
//!   cargo run --example xsend -- scroll <x> <y> <up|down>
//!   cargo run --example xsend -- focus        (print the focused window's title)
//!
//! `key` refuses to type unless the focused window's title starts with the
//! --focus prefix (default "papershell"), so keys never land in other apps.

use std::error::Error;

use x11rb::connection::Connection;
use x11rb::protocol::xproto::{self, AtomEnum, ConnectionExt as _};
use x11rb::protocol::xtest::ConnectionExt as _;
use x11rb::wrapper::ConnectionExt as _;

type Res<T> = Result<T, Box<dyn Error>>;

fn keysym(name: &str) -> Option<u32> {
    Some(match name {
        "Left" => 0xff51,
        "Up" => 0xff52,
        "Right" => 0xff53,
        "Down" => 0xff54,
        "Return" => 0xff0d,
        "Escape" => 0xff1b,
        "Tab" => 0xff09,
        "Home" => 0xff50,
        "End" => 0xff57,
        "space" => 0x20,
        "BackSpace" => 0xff08,
        s if s.len() == 1 && s.is_ascii() => s.as_bytes()[0] as u32,
        _ => return None,
    })
}

fn title(conn: &impl Connection, win: u32) -> String {
    let net = conn.intern_atom(false, b"_NET_WM_NAME").ok().and_then(|c| c.reply().ok()).map(|r| r.atom);
    let utf8 = conn.intern_atom(false, b"UTF8_STRING").ok().and_then(|c| c.reply().ok()).map(|r| r.atom);
    for (prop, ty) in [(net, utf8), (Some(AtomEnum::WM_NAME.into()), Some(AtomEnum::STRING.into()))] {
        let (Some(prop), Some(ty)) = (prop, ty) else { continue };
        if let Ok(Ok(r)) = conn.get_property(false, win, prop, ty, 0, 256).map(|c| c.reply()) {
            if !r.value.is_empty() {
                return String::from_utf8_lossy(&r.value).into_owned();
            }
        }
    }
    String::new()
}

fn focused(conn: &impl Connection) -> Res<(u32, String)> {
    let win = conn.get_input_focus()?.reply()?.focus;
    Ok((win, title(conn, win)))
}

fn main() -> Res<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (conn, screen) = x11rb::connect(None)?;
    let root = conn.setup().roots[screen].root;
    let arg = |i: usize| args.get(i).map(String::as_str).unwrap_or("");

    match arg(0) {
        "focus" => {
            let (w, t) = focused(&conn)?;
            println!("0x{w:x} {t:?}");
        }
        "geom" => {
            // Geometry + map state of the focused window (or a given id).
            let win = match arg(1) {
                "" => focused(&conn)?.0,
                id => u32::from_str_radix(id.trim_start_matches("0x"), 16)?,
            };
            let g = conn.get_geometry(win)?.reply()?;
            let t = conn.translate_coordinates(win, root, 0, 0)?.reply()?;
            let a = conn.get_window_attributes(win)?.reply()?;
            println!(
                "0x{win:x} {:?} at {},{} size {}x{} map={:?} override_redirect={}",
                title(&conn, win), t.dst_x, t.dst_y, g.width, g.height, a.map_state, a.override_redirect
            );
        }
        "key" => {
            // Optional modifiers: ctrl+k, shift+Tab, ctrl+shift+x
            let mut parts: Vec<&str> = arg(1).split('+').collect();
            let key_name = parts.pop().unwrap_or("");
            let mods: Vec<u32> = parts
                .iter()
                .map(|m| match *m {
                    "ctrl" => Ok(0xffe3u32),
                    "shift" => Ok(0xffe1),
                    "alt" => Ok(0xffe9),
                    _ => Err("unknown modifier"),
                })
                .collect::<Result<_, _>>()?;
            let sym = keysym(key_name).ok_or("unknown key")?;
            let prefix = args.iter().position(|a| a == "--focus").and_then(|i| args.get(i + 1)).map(String::as_str).unwrap_or("papershell");
            let (w, t) = focused(&conn)?;
            if !t.starts_with(prefix) {
                return Err(format!("refusing: focus is 0x{w:x} {t:?}, not {prefix:?}").into());
            }
            let setup = conn.setup();
            let (min, max) = (setup.min_keycode, setup.max_keycode);
            let map = conn.get_keyboard_mapping(min, max - min + 1)?.reply()?;
            let per = map.keysyms_per_keycode as usize;
            let code_of = |sym: u32| -> Res<u8> {
                map.keysyms
                    .chunks(per)
                    .position(|ks| ks.first() == Some(&sym))
                    .map(|i| min + i as u8)
                    .ok_or_else(|| "no keycode for keysym".into())
            };
            let mod_codes: Vec<u8> = mods.iter().map(|m| code_of(*m)).collect::<Res<_>>()?;
            let code = code_of(sym)?;
            for m in &mod_codes {
                conn.xtest_fake_input(xproto::KEY_PRESS_EVENT, *m, 0, root, 0, 0, 0)?;
            }
            conn.xtest_fake_input(xproto::KEY_PRESS_EVENT, code, 0, root, 0, 0, 0)?;
            conn.xtest_fake_input(xproto::KEY_RELEASE_EVENT, code, 0, root, 0, 0, 0)?;
            for m in mod_codes.iter().rev() {
                conn.xtest_fake_input(xproto::KEY_RELEASE_EVENT, *m, 0, root, 0, 0, 0)?;
            }
        }
        "click" | "scroll" => {
            let x: i16 = arg(1).parse()?;
            let y: i16 = arg(2).parse()?;
            let button: u8 = match (arg(0), arg(3)) {
                ("scroll", "up") => 4,
                ("scroll", _) => 5,
                (_, "") => 1,
                (_, b) => b.parse()?,
            };
            conn.xtest_fake_input(xproto::MOTION_NOTIFY_EVENT, 0, 0, root, x, y, 0)?;
            conn.sync()?;
            conn.xtest_fake_input(xproto::BUTTON_PRESS_EVENT, button, 0, root, 0, 0, 0)?;
            conn.xtest_fake_input(xproto::BUTTON_RELEASE_EVENT, button, 0, root, 0, 0, 0)?;
        }
        _ => return Err("usage: xsend key <name> [--focus prefix] | click x y [button] | scroll x y up|down | focus".into()),
    }
    conn.sync()?;
    Ok(())
}

//! XSETTINGS manager: tells running GTK (and other toolkit) apps which theme,
//! icon theme and cursor theme to use — live, the way GNOME's settings daemon
//! does. A bare bspwm session has no such manager.
//!
//! Protocol: own the `_XSETTINGS_S<screen>` selection with a hidden window,
//! announce it with a MANAGER client message on the root window, and keep the
//! encoded settings in that window's `_XSETTINGS_SETTINGS` property. Clients
//! watch the property and re-read it on change. Ownership lasts as long as our
//! X connection, so this struct must stay alive.

use std::error::Error;

use x11rb::connection::Connection;
use x11rb::protocol::xproto::{
    ClientMessageEvent, ConnectionExt, CreateWindowAux, EventMask, PropMode, WindowClass,
};
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

type Res<T> = Result<T, Box<dyn Error>>;

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Int(i32),
    Str(String),
}

pub struct XSettings {
    conn: RustConnection,
    window: u32,
    property: u32,
    serial: u32,
}

/// Encode settings in the XSETTINGS wire format (little-endian).
pub fn encode(serial: u32, settings: &[(&str, Value)]) -> Vec<u8> {
    fn pad4(v: &mut Vec<u8>) {
        while v.len() % 4 != 0 {
            v.push(0);
        }
    }
    let mut b = vec![0u8, 0, 0, 0]; // byte order: LSBFirst (0) + 3 unused
    b.extend(serial.to_le_bytes());
    b.extend((settings.len() as u32).to_le_bytes());
    for (name, value) in settings {
        b.push(match value {
            Value::Int(_) => 0,
            Value::Str(_) => 1,
        });
        b.push(0);
        b.extend((name.len() as u16).to_le_bytes());
        b.extend(name.as_bytes());
        pad4(&mut b);
        b.extend(serial.to_le_bytes()); // last-change serial
        match value {
            Value::Int(i) => b.extend(i.to_le_bytes()),
            Value::Str(s) => {
                b.extend((s.len() as u32).to_le_bytes());
                b.extend(s.as_bytes());
                pad4(&mut b);
            }
        }
    }
    b
}

impl XSettings {
    /// Become the XSETTINGS manager. Fails (harmlessly) if another one is running.
    pub fn start() -> Res<Self> {
        let (conn, screen_num) = x11rb::connect(None)?;
        let root = conn.setup().roots[screen_num].root;
        let atom = |n: &str| -> Res<u32> { Ok(conn.intern_atom(false, n.as_bytes())?.reply()?.atom) };
        let selection = atom(&format!("_XSETTINGS_S{screen_num}"))?;
        let property = atom("_XSETTINGS_SETTINGS")?;
        let manager = atom("MANAGER")?;

        let current = conn.get_selection_owner(selection)?.reply()?.owner;
        if current != x11rb::NONE {
            return Err(format!("another XSETTINGS manager owns the selection (window 0x{current:x})").into());
        }

        let window = conn.generate_id()?;
        conn.create_window(
            0,
            window,
            root,
            -1,
            -1,
            1,
            1,
            0,
            WindowClass::INPUT_ONLY,
            0,
            &CreateWindowAux::new(),
        )?;
        conn.set_selection_owner(window, selection, x11rb::CURRENT_TIME)?;
        if conn.get_selection_owner(selection)?.reply()?.owner != window {
            return Err("could not take the XSETTINGS selection".into());
        }
        let ev = ClientMessageEvent::new(32, root, manager, [x11rb::CURRENT_TIME, selection, window, 0, 0]);
        conn.send_event(false, root, EventMask::STRUCTURE_NOTIFY, ev)?;
        conn.flush()?;
        Ok(XSettings { conn, window, property, serial: 0 })
    }

    /// Publish a new set of settings; running apps pick them up immediately.
    pub fn publish(&mut self, settings: &[(&str, Value)]) -> Res<()> {
        self.serial = self.serial.wrapping_add(1);
        let data = encode(self.serial, settings);
        self.conn.change_property8(PropMode::REPLACE, self.window, self.property, self.property, &data)?;
        self.conn.flush()?;
        Ok(())
    }
}

/// Settings for a theme: GTK theme, icons, cursor.
pub fn for_theme(dark: bool, cursor_theme: &str, cursor_size: i32) -> Vec<(&'static str, Value)> {
    vec![
        ("Net/ThemeName", Value::Str(if dark { "Adwaita-dark" } else { "Adwaita" }.into())),
        ("Net/IconThemeName", Value::Str("Adwaita".into())),
        ("Gtk/CursorThemeName", Value::Str(cursor_theme.into())),
        ("Gtk/CursorThemeSize", Value::Int(cursor_size)),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_like_the_spec() {
        let b = encode(7, &[("Net/ThemeName", Value::Str("Adwaita".into())), ("Gtk/CursorThemeSize", Value::Int(24))]);
        assert_eq!(&b[0..4], &[0, 0, 0, 0]);
        assert_eq!(u32::from_le_bytes(b[4..8].try_into().unwrap()), 7);
        assert_eq!(u32::from_le_bytes(b[8..12].try_into().unwrap()), 2);
        // first setting: type string, name length 13, name padded to 16
        assert_eq!(b[12], 1);
        assert_eq!(u16::from_le_bytes([b[14], b[15]]), 13);
        assert_eq!(&b[16..29], b"Net/ThemeName");
        let after_name = 16 + 16;
        assert_eq!(u32::from_le_bytes(b[after_name..after_name + 4].try_into().unwrap()), 7);
        assert_eq!(u32::from_le_bytes(b[after_name + 4..after_name + 8].try_into().unwrap()), 7); // "Adwaita".len()
        assert_eq!(b.len() % 4, 0);
    }
}

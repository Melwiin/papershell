//! The X server, which belongs to nobody yet: no window manager.

use gtk::prelude::*;
use x11rb::connection::{Connection, RequestConnection};
use x11rb::protocol::xproto::*;
use x11rb::wrapper::ConnectionExt as _;

type Res<T> = Result<T, Box<dyn std::error::Error>>;

fn pixel(color: &str) -> u32 {
    u32::from_str_radix(color.trim_start_matches('#'), 16).unwrap_or(0)
}

/// Cover the screen at once; GTK takes a moment.
pub fn background(color: &str) -> Res<()> {
    let (conn, n) = x11rb::connect(None)?;
    let root = conn.setup().roots[n].root;
    conn.change_window_attributes(root, &ChangeWindowAttributesAux::new().background_pixel(pixel(color)))?;
    conn.clear_area(false, root, 0, 0, 0, 0)?;
    conn.sync()?;
    Ok(())
}

pub fn size() -> Res<(i32, i32)> {
    let (conn, n) = x11rb::connect(None)?;
    let s = &conn.setup().roots[n];
    Ok((s.width_in_pixels as i32, s.height_in_pixels as i32))
}

fn id(w: &gtk::Window) -> Option<u32> {
    Some(w.surface()?.downcast_ref::<gdk4_x11::X11Surface>()?.xid() as u32)
}

/// Before it's shown: at the corner, whatever GTK thinks.
pub fn whole_screen(w: &gtk::Window) -> Res<()> {
    let Some(id) = id(w) else { return Ok(()) };
    let (conn, _) = x11rb::connect(None)?;
    conn.change_window_attributes(id, &ChangeWindowAttributesAux::new().override_redirect(1))?;
    conn.configure_window(id, &ConfigureWindowAux::new().x(0).y(0))?;
    conn.sync()?;
    Ok(())
}

pub fn focus(w: &gtk::Window) -> Res<()> {
    let Some(id) = id(w) else { return Ok(()) };
    let (conn, _) = x11rb::connect(None)?;
    conn.configure_window(id, &ConfigureWindowAux::new().x(0).y(0).stack_mode(StackMode::ABOVE))?;
    conn.set_input_focus(InputFocus::PARENT, id, x11rb::CURRENT_TIME)?.check()?;
    Ok(())
}

/// Leave a picture (BGRX) on the bare screen: it stays until the desktop is there.
pub fn leave(w: u32, h: u32, bgrx: &[u8]) -> Res<()> {
    let (conn, n) = x11rb::connect(None)?;
    conn.set_close_down_mode(CloseDown::RETAIN_PERMANENT)?;
    let setup = conn.setup();
    let s = &setup.roots[n];
    let (root, depth) = (s.root, s.root_depth);
    if setup.image_byte_order != ImageOrder::LSB_FIRST || !matches!(depth, 24 | 32) {
        return Ok(());
    }
    let pix = conn.generate_id()?;
    conn.create_pixmap(depth, pix, root, w as u16, h as u16)?;
    let gc = conn.generate_id()?;
    conn.create_gc(gc, pix, &CreateGCAux::new())?;
    let stride = w as usize * 4;
    let rows = (conn.maximum_request_bytes().saturating_sub(64) / stride).max(1);
    for (i, part) in bgrx.chunks(rows * stride).enumerate() {
        let y = (i * rows) as i16;
        let n = (part.len() / stride) as u16;
        conn.put_image(ImageFormat::Z_PIXMAP, pix, gc, w as u16, n, 0, y, 0, depth, part)?;
    }
    // Where the shell (and others) look for the wallpaper, to free it later.
    for name in ["_XROOTPMAP_ID", "ESETROOT_PMAP_ID"] {
        let atom = conn.intern_atom(false, name.as_bytes())?.reply()?.atom;
        conn.change_property32(PropMode::REPLACE, root, atom, AtomEnum::PIXMAP, &[pix])?;
    }
    conn.change_window_attributes(root, &ChangeWindowAttributesAux::new().background_pixmap(pix))?;
    conn.clear_area(false, root, 0, 0, 0, 0)?;
    conn.sync()?;
    Ok(())
}

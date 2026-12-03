//! The X server, which belongs to nobody yet: no window manager.

use gtk::prelude::*;
use x11rb::connection::Connection;
use x11rb::protocol::randr::ConnectionExt as _;
use x11rb::protocol::xproto::*;
use x11rb::wrapper::ConnectionExt as _;

type Res<T> = Result<T, Box<dyn std::error::Error>>;

pub fn pixel(color: &str) -> u32 {
    u32::from_str_radix(color.trim_start_matches('#'), 16).unwrap_or(0)
}

/// On the root window while our picture is on it.
const MARK: &[u8] = b"_PAPERSHELL_SPLASH";

/// Cover the screen at once; GTK takes a moment. (Unless it's painted already.)
pub fn background(color: &str) -> Res<()> {
    let (conn, n) = x11rb::connect(None)?;
    let root = conn.setup().roots[n].root;
    let mark = conn.intern_atom(false, MARK)?.reply()?.atom;
    if conn.get_property(false, root, mark, AtomEnum::CARDINAL, 0, 1)?.reply()?.value_len > 0 {
        return Ok(());
    }
    conn.change_window_attributes(root, &ChangeWindowAttributesAux::new().background_pixel(pixel(color)))?;
    conn.clear_area(false, root, 0, 0, 0, 0)?;
    conn.sync()?;
    Ok(())
}

/// The background, and a picture in the middle of every screen.
pub fn paint(color: &str, picture: Option<(i32, i32, &[u8])>, corner: fn(i32, i32) -> (i32, i32)) -> Res<()> {
    let (conn, n) = x11rb::connect(None)?;
    let setup = conn.setup();
    let s = &setup.roots[n];
    let (root, depth) = (s.root, s.root_depth);
    let Some((w, h, bytes)) = picture else { return background(color) };
    if setup.image_byte_order != ImageOrder::LSB_FIRST || !matches!(depth, 24 | 32) {
        return background(color);
    }
    let pix = conn.generate_id()?;
    conn.create_pixmap(depth, pix, root, s.width_in_pixels, s.height_in_pixels)?;
    let gc = conn.generate_id()?;
    conn.create_gc(gc, pix, &CreateGCAux::new().foreground(pixel(color)))?;
    let all = Rectangle { x: 0, y: 0, width: s.width_in_pixels, height: s.height_in_pixels };
    conn.poly_fill_rectangle(pix, gc, &[all])?;
    let screens = conn.randr_get_monitors(root, true)?.reply()?.monitors;
    for m in screens {
        let (x, y) = corner(m.width as i32, m.height as i32);
        put(&conn, pix, gc, depth, (m.x as i32 + x, m.y as i32 + y, w, h), bytes)?;
    }
    show(&conn, root, pix)?;
    let mark = conn.intern_atom(false, MARK)?.reply()?.atom;
    conn.change_property32(PropMode::REPLACE, root, mark, AtomEnum::CARDINAL, &[1])?;
    conn.sync()?;
    Ok(())
}

fn put(conn: &impl Connection, pix: Pixmap, gc: Gcontext, depth: u8, (x, y, w, h): (i32, i32, i32, i32), bgrx: &[u8]) -> Res<()> {
    let stride = w as usize * 4;
    let rows = (conn.maximum_request_bytes().saturating_sub(64) / stride).max(1);
    for (i, part) in bgrx[..stride * h as usize].chunks(rows * stride).enumerate() {
        let top = y + (i * rows) as i32;
        conn.put_image(ImageFormat::Z_PIXMAP, pix, gc, w as u16, (part.len() / stride) as u16, x as i16, top as i16, 0, depth, part)?;
    }
    Ok(())
}

/// Make it the root window's background. It outlives this program, and is where the
/// shell (and others) look for the wallpaper, to free it later.
fn show(conn: &impl Connection, root: Window, pix: Pixmap) -> Res<()> {
    conn.set_close_down_mode(CloseDown::RETAIN_PERMANENT)?;
    let mut old = Vec::new();
    for name in ["_XROOTPMAP_ID", "ESETROOT_PMAP_ID"] {
        let atom = conn.intern_atom(false, name.as_bytes())?.reply()?.atom;
        let before = conn.get_property(false, root, atom, AtomEnum::PIXMAP, 0, 1)?.reply()?;
        old.extend(before.value32().and_then(|mut v| v.next()));
        conn.change_property32(PropMode::REPLACE, root, atom, AtomEnum::PIXMAP, &[pix])?;
    }
    conn.change_window_attributes(root, &ChangeWindowAttributesAux::new().background_pixmap(pix))?;
    conn.clear_area(false, root, 0, 0, 0, 0)?;
    // Ours from before, set the same way.
    if let [a, b] = old[..] {
        if a == b && a != pix {
            let _ = conn.kill_client(a)?.check();
        }
    }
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
    put(&conn, pix, gc, depth, (0, 0, w as i32, h as i32), bgrx)?;
    show(&conn, root, pix)?;
    conn.sync()?;
    Ok(())
}

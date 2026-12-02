//! The bits GTK4 no longer exposes on X11: turning a window into a dock
//! with struts, and placing it at exact coordinates.
//!
//! Kept in one small module so a future Wayland port only swaps this file
//! (for gtk4-layer-shell).

use std::error::Error;

use gtk::prelude::*;
use x11rb::connection::{Connection, RequestConnection};
use x11rb::protocol::xproto::{
    AtomEnum, ChangeWindowAttributesAux, CloseDown, ConfigureWindowAux, ConnectionExt, CreateGCAux, ImageFormat,
    ImageOrder, InputFocus, PropMode, Rectangle, StackMode,
};
use x11rb::wrapper::ConnectionExt as _;

type Res<T> = Result<T, Box<dyn Error>>;

/// Rectangle in root-window coordinates.
#[derive(Clone, Copy, Debug)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
}

/// The X11 window id of a realized GTK window.
pub fn xid(win: &impl IsA<gtk::Native>) -> Option<u32> {
    let surface = win.as_ref().surface()?;
    let x11 = surface.downcast_ref::<gdk4_x11::X11Surface>()?;
    Some(x11.xid() as u32)
}

/// Mark `win` as a top dock occupying `r`, reserve that space via struts,
/// and move it into place. Call after realize, before (or right after) map.
pub fn make_top_dock(win: u32, r: Rect) -> Res<()> {
    let (conn, _) = x11rb::connect(None)?;
    let atom = |name: &str| -> Res<u32> { Ok(conn.intern_atom(false, name.as_bytes())?.reply()?.atom) };

    let wm_type = atom("_NET_WM_WINDOW_TYPE")?;
    let dock = atom("_NET_WM_WINDOW_TYPE_DOCK")?;
    let wm_state = atom("_NET_WM_STATE")?;
    let sticky = atom("_NET_WM_STATE_STICKY")?;
    let strut = atom("_NET_WM_STRUT")?;
    let strut_partial = atom("_NET_WM_STRUT_PARTIAL")?;
    let desktop = atom("_NET_WM_DESKTOP")?;

    let top = (r.y + r.h as i32) as u32;
    let x0 = r.x as u32;
    let x1 = (r.x + r.w as i32 - 1) as u32;

    conn.change_property32(PropMode::REPLACE, win, wm_type, AtomEnum::ATOM, &[dock])?;
    conn.change_property32(PropMode::REPLACE, win, wm_state, AtomEnum::ATOM, &[sticky])?;
    conn.change_property32(PropMode::REPLACE, win, desktop, AtomEnum::CARDINAL, &[0xFFFF_FFFF])?;
    conn.change_property32(PropMode::REPLACE, win, strut, AtomEnum::CARDINAL, &[0, 0, top, 0])?;
    conn.change_property32(
        PropMode::REPLACE,
        win,
        strut_partial,
        AtomEnum::CARDINAL,
        &[0, 0, top, 0, 0, 0, 0, 0, x0, x1, 0, 0],
    )?;
    place(&conn, win, r)?;
    // Round-trip so the server has processed everything before GTK maps the window.
    conn.get_input_focus()?.reply()?;
    Ok(())
}

/// Move/resize a window to `r`.
pub fn move_to(win: u32, r: Rect) -> Res<()> {
    let (conn, _) = x11rb::connect(None)?;
    place(&conn, win, r)?;
    conn.get_input_focus()?.reply()?;
    Ok(())
}

/// Make `win` override-redirect (the window manager ignores it) and move it to (x, y).
/// Call after realize, before map.
pub fn make_popup(win: u32, x: i32, y: i32) -> Res<()> {
    let (conn, _) = x11rb::connect(None)?;
    conn.change_window_attributes(win, &ChangeWindowAttributesAux::new().override_redirect(1))?;
    conn.configure_window(win, &ConfigureWindowAux::new().x(x).y(y))?;
    conn.get_input_focus()?.reply()?;
    Ok(())
}

/// Put `win` directly above bspwm's root window for `monitor`, i.e. below every
/// client. Tiled windows still leave the strut free, but fullscreen windows
/// now cover the bar (same trick as polybar's `wm-restack = bspwm`).
pub fn stack_below_clients(win: u32, monitor: &str) -> Res<()> {
    let (conn, screen) = x11rb::connect(None)?;
    let root = conn.setup().roots[screen].root;
    let tree = conn.query_tree(root)?.reply()?;
    let sibling = tree.children.iter().copied().find(|&w| {
        let prop = |p: AtomEnum| {
            conn.get_property(false, w, p, AtomEnum::STRING, 0, 64)
                .ok()
                .and_then(|c| c.reply().ok())
                .map(|r| r.value)
                .unwrap_or_default()
        };
        // WM_CLASS is "root\0Bspwm\0", WM_NAME the monitor name.
        prop(AtomEnum::WM_CLASS).starts_with(b"root\0Bspwm") && prop(AtomEnum::WM_NAME) == monitor.as_bytes()
    });
    let Some(sibling) = sibling else { return Err(format!("no bspwm root window for {monitor}").into()) };
    conn.configure_window(win, &ConfigureWindowAux::new().sibling(sibling).stack_mode(StackMode::ABOVE))?;
    conn.get_input_focus()?.reply()?;
    Ok(())
}

/// Move a window without resizing it.
pub fn move_xy(win: u32, x: i32, y: i32) -> Res<()> {
    let (conn, _) = x11rb::connect(None)?;
    conn.configure_window(win, &ConfigureWindowAux::new().x(x).y(y).stack_mode(StackMode::ABOVE))?;
    conn.get_input_focus()?.reply()?;
    Ok(())
}

/// Window titles (_NET_WM_NAME, falling back to WM_NAME) for `wins`, in order.
pub fn titles(wins: &[u32]) -> Vec<String> {
    let Ok((conn, _)) = x11rb::connect(None) else { return vec![String::new(); wins.len()] };
    let atom = |n: &str| conn.intern_atom(false, n.as_bytes()).ok().and_then(|c| c.reply().ok()).map(|r| r.atom);
    let (net, utf8) = (atom("_NET_WM_NAME"), atom("UTF8_STRING"));
    wins.iter()
        .map(|&w| {
            let get = |prop: u32, ty: u32| {
                conn.get_property(false, w, prop, ty, 0, 1024)
                    .ok()
                    .and_then(|c| c.reply().ok())
                    .filter(|r| !r.value.is_empty())
                    .map(|r| String::from_utf8_lossy(&r.value).into_owned())
            };
            net.zip(utf8)
                .and_then(|(n, u)| get(n, u))
                .or_else(|| get(AtomEnum::WM_NAME.into(), AtomEnum::STRING.into()))
                .unwrap_or_default()
        })
        .collect()
}

// Keyboard grabs must go through GTK's own X connection (a grab made on a
// separate connection delivers the keys to that connection), and through
// XInput2: GTK 4 reads input only via XI2 and drops core key events, which is
// all a core XGrabKeyboard would deliver.
use std::ffi::{c_char, c_int, c_uchar, c_ulong, c_void};

#[repr(C)]
struct XIEventMask {
    deviceid: c_int,
    mask_len: c_int,
    mask: *mut c_uchar,
}

#[repr(C)]
struct XIDeviceInfo {
    deviceid: c_int,
    name: *mut c_char,
    use_: c_int,
    attachment: c_int,
    enabled: c_int,
    num_classes: c_int,
    classes: *mut *mut c_void,
}

#[link(name = "X11")]
unsafe extern "C" {
    fn XFlush(dpy: *mut c_void) -> c_int;
}
#[link(name = "Xi")]
unsafe extern "C" {
    fn XIGetClientPointer(dpy: *mut c_void, win: c_ulong, deviceid: *mut c_int) -> c_int;
    fn XIQueryDevice(dpy: *mut c_void, deviceid: c_int, n: *mut c_int) -> *mut XIDeviceInfo;
    fn XIFreeDeviceInfo(info: *mut XIDeviceInfo);
    #[allow(clippy::too_many_arguments)]
    fn XIGrabDevice(
        dpy: *mut c_void,
        deviceid: c_int,
        grab_window: c_ulong,
        time: c_ulong,
        cursor: c_ulong,
        grab_mode: c_int,
        paired_device_mode: c_int,
        owner_events: c_int,
        mask: *mut XIEventMask,
    ) -> c_int;
    fn XIUngrabDevice(dpy: *mut c_void, deviceid: c_int, time: c_ulong) -> c_int;
}
unsafe extern "C" {
    fn gdk_x11_display_get_xdisplay(display: *mut c_void) -> *mut c_void;
}

fn gtk_xdisplay(w: &impl IsA<gtk::Widget>) -> Option<*mut c_void> {
    let d = w.as_ref().display();
    d.downcast_ref::<gdk4_x11::X11Display>()?;
    let dpy = unsafe { gdk_x11_display_get_xdisplay(d.as_ptr() as *mut c_void) };
    (!dpy.is_null()).then_some(dpy)
}

/// The master keyboard paired with our client pointer.
fn master_keyboard(dpy: *mut c_void) -> Option<c_int> {
    unsafe {
        let mut ptr = 0;
        if XIGetClientPointer(dpy, 0, &mut ptr) == 0 {
            return None;
        }
        let mut n = 0;
        let info = XIQueryDevice(dpy, ptr, &mut n);
        if info.is_null() || n < 1 {
            return None;
        }
        let kbd = (*info).attachment;
        XIFreeDeviceInfo(info);
        Some(kbd)
    }
}

/// Send every key press to `win` until [`ungrab_keyboard`] (or exit), whatever
/// has focus. For password prompts. Returns false if someone else holds a grab.
pub fn grab_keyboard(win: &impl IsA<gtk::Native>) -> bool {
    let (Some(dpy), Some(id)) = (gtk_xdisplay(win.as_ref()), xid(win)) else { return false };
    let Some(kbd) = master_keyboard(dpy) else { return false };
    // XI_KeyPress 2, XI_KeyRelease 3, XI_FocusIn 9, XI_FocusOut 10
    let mut bits = [0u8; 4];
    for ev in [2, 3, 9, 10] {
        bits[ev / 8] |= 1 << (ev % 8);
    }
    let mut mask = XIEventMask { deviceid: kbd, mask_len: bits.len() as c_int, mask: bits.as_mut_ptr() };
    // GrabModeAsync = 1 for both devices, owner_events = False.
    let r = unsafe { XIGrabDevice(dpy, kbd, id as c_ulong, 0, 0, 1, 1, 0, &mut mask) };
    unsafe { XFlush(dpy) };
    r == 0 // GrabSuccess
}

pub fn ungrab_keyboard(win: &impl IsA<gtk::Widget>) {
    if let Some(dpy) = gtk_xdisplay(win) {
        if let Some(kbd) = master_keyboard(dpy) {
            unsafe {
                XIUngrabDevice(dpy, kbd, 0);
                XFlush(dpy);
            }
        }
    }
}

/// Keep keyboard focus on a popup (an override-redirect window the window
/// manager won't focus for us) while it's open: take it back when another
/// client grabs it (fullscreen games do), and take it on click.
pub fn hold_focus(win: &gtk::Window) {
    win.connect_is_active_notify(|w| {
        if w.is_active() || !w.is_visible() {
            return;
        }
        // Give a real focus change (the shell closes popups on those) time to arrive.
        let weak = w.downgrade();
        gtk::glib::timeout_add_local_once(std::time::Duration::from_millis(80), move || {
            let Some(w) = weak.upgrade() else { return };
            if w.is_visible() && !w.is_active() {
                if let Some(id) = xid(&w) {
                    let _ = focus(id);
                }
            }
        });
    });
    return_focus_after(win);
    let click = gtk::GestureClick::new();
    click.set_propagation_phase(gtk::PropagationPhase::Capture);
    let weak = win.downgrade();
    click.connect_pressed(move |_, _, _, _| {
        if let Some(id) = weak.upgrade().as_ref().and_then(xid) {
            let _ = focus(id);
        }
    });
    win.add_controller(click);
}

/// X gives the focus to the root window when a popup goes away, so keys would
/// go wherever the pointer is. Hand it back to the window that had it.
pub fn return_focus_after(win: &gtk::Window) {
    win.connect_visible_notify(|w| {
        if !w.is_visible() {
            gtk::glib::timeout_add_local_once(std::time::Duration::from_millis(60), || {
                if let Err(e) = return_focus() {
                    eprintln!("papershell: returning focus: {e}");
                }
            });
        }
    });
}

/// If nothing has the keyboard focus, give it to bspwm's focused window.
fn return_focus() -> Res<()> {
    let (conn, screen) = x11rb::connect(None)?;
    let root = conn.setup().roots[screen].root;
    let now = conn.get_input_focus()?.reply()?.focus;
    // 0: none, 1: pointer root. Anything else is a window that wants it.
    if now != root && now > 1 {
        return Ok(());
    }
    let out = std::process::Command::new("bspc").args(["query", "-N", "-n", "focused.window"]).output()?;
    let id = String::from_utf8_lossy(&out.stdout);
    if let Some(id) = id.trim().strip_prefix("0x").and_then(|s| u32::from_str_radix(s, 16).ok()) {
        conn.set_input_focus(InputFocus::PARENT, id, x11rb::CURRENT_TIME)?.check()?;
    }
    Ok(())
}

/// Give keyboard focus to `win` (an override-redirect window the WM won't focus for us).
pub fn focus(win: u32) -> Res<()> {
    let (conn, _) = x11rb::connect(None)?;
    conn.set_input_focus(InputFocus::PARENT, win, x11rb::CURRENT_TIME)?.check()?;
    Ok(())
}

/// Paint BGRX `regions` onto a new root background pixmap, keeping whatever the
/// rest of the screen showed before. Follows the _XROOTPMAP_ID / ESETROOT_PMAP_ID
/// convention, so compositors (picom) pick it up and the old pixmap is freed.
pub fn set_root_regions(regions: &[(Rect, Vec<u8>)]) -> Res<()> {
    let (conn, screen_num) = x11rb::connect(None)?;
    // Our pixmap must outlive this connection.
    conn.set_close_down_mode(CloseDown::RETAIN_PERMANENT)?;
    let setup = conn.setup();
    let screen = &setup.roots[screen_num];
    let (root, w, h, depth) = (screen.root, screen.width_in_pixels, screen.height_in_pixels, screen.root_depth);
    let lsb = setup.image_byte_order == ImageOrder::LSB_FIRST;

    let atom = |name: &str| -> Res<u32> { Ok(conn.intern_atom(false, name.as_bytes())?.reply()?.atom) };
    let xroot = atom("_XROOTPMAP_ID")?;
    let eset = atom("ESETROOT_PMAP_ID")?;
    let get = |a: u32| -> Option<u32> {
        conn.get_property(false, root, a, AtomEnum::PIXMAP, 0, 1).ok()?.reply().ok()?.value32()?.next()
    };
    let (old_x, old_e) = (get(xroot), get(eset));

    let pix = conn.generate_id()?;
    conn.create_pixmap(depth, pix, root, w, h)?;
    let gc = conn.generate_id()?;
    conn.create_gc(gc, pix, &CreateGCAux::new().graphics_exposures(0).foreground(0))?;

    // Start from the current background so monitors we don't touch keep theirs.
    let copied = match old_x {
        Some(old) => conn.copy_area(old, pix, gc, 0, 0, 0, 0, w, h)?.check().is_ok(),
        None => false,
    };
    if !copied {
        conn.poly_fill_rectangle(pix, gc, &[Rectangle { x: 0, y: 0, width: w, height: h }])?;
    }

    let max = conn.maximum_request_bytes().saturating_sub(64);
    for (r, data) in regions {
        let stride = r.w as usize * 4;
        let rows_per = (max / stride).max(1);
        let mut row = 0usize;
        while row < r.h as usize {
            let n = rows_per.min(r.h as usize - row);
            let chunk = &data[row * stride..(row + n) * stride];
            let swapped;
            let bytes: &[u8] = if lsb {
                chunk
            } else {
                // MSB servers want XRGB.
                swapped = chunk.chunks_exact(4).flat_map(|p| [p[3], p[2], p[1], p[0]]).collect::<Vec<u8>>();
                &swapped
            };
            conn.put_image(
                ImageFormat::Z_PIXMAP,
                pix,
                gc,
                r.w as u16,
                n as u16,
                r.x as i16,
                (r.y as usize + row) as i16,
                0,
                depth,
                bytes,
            )?;
            row += n;
        }
    }
    conn.free_gc(gc)?;

    conn.change_property32(PropMode::REPLACE, root, xroot, AtomEnum::PIXMAP, &[pix])?;
    conn.change_property32(PropMode::REPLACE, root, eset, AtomEnum::PIXMAP, &[pix])?;
    conn.change_window_attributes(root, &ChangeWindowAttributesAux::new().background_pixmap(pix))?;
    conn.clear_area(false, root, 0, 0, 0, 0)?;

    // Free the previous wallpaper if it was set the same (Esetroot) way.
    if let (Some(a), Some(b)) = (old_x, old_e) {
        if a == b && a != pix {
            let _ = conn.kill_client(a)?.check();
        }
    }
    conn.get_input_focus()?.reply()?;
    Ok(())
}

fn place(conn: &impl Connection, win: u32, r: Rect) -> Res<()> {
    conn.configure_window(
        win,
        &ConfigureWindowAux::new().x(r.x).y(r.y).width(r.w).height(r.h),
    )?;
    conn.flush()?;
    Ok(())
}

//! Reading the connected screens from the X server. Changes nothing.

use x11rb::connection::Connection;
use x11rb::protocol::randr::{self, ConnectionExt as _, ModeFlag};
use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _};

use super::{Active, Mode, Monitor, Rotation, Screen, Setup, edid};

type Res<T> = Result<T, Box<dyn std::error::Error>>;

fn mode(m: &randr::ModeInfo) -> Mode {
    let mut lines = m.vtotal as f64;
    if m.mode_flags.contains(ModeFlag::DOUBLE_SCAN) {
        lines *= 2.0;
    }
    if m.mode_flags.contains(ModeFlag::INTERLACE) {
        lines /= 2.0;
    }
    let total = m.htotal as f64 * lines;
    let hz = if total > 0.0 { m.dot_clock as f64 / total } else { 0.0 };
    Mode::new(m.width.into(), m.height.into(), hz)
}

fn rotation(r: randr::Rotation) -> Rotation {
    if r.contains(randr::Rotation::ROTATE90) {
        Rotation::Left
    } else if r.contains(randr::Rotation::ROTATE180) {
        Rotation::Inverted
    } else if r.contains(randr::Rotation::ROTATE270) {
        Rotation::Right
    } else {
        Rotation::Normal
    }
}

/// Make this output the main one. Only a label; no mode changes.
pub fn set_primary(connector: &str) -> Res<()> {
    let (conn, n) = x11rb::connect(None)?;
    let root = conn.setup().roots[n].root;
    let res = conn.randr_get_screen_resources_current(root)?.reply()?;
    for &out in &res.outputs {
        let info = conn.randr_get_output_info(out, res.config_timestamp)?.reply()?;
        if info.name == connector.as_bytes() {
            conn.randr_set_output_primary(root, out)?.check()?;
            return Ok(());
        }
    }
    Err(format!("no output called {connector}").into())
}

/// What's connected right now. Uses the server's current knowledge instead of
/// probing the cables again, so it's instant and nothing flickers.
pub fn read() -> Res<Setup> {
    let (conn, n) = x11rb::connect(None)?;
    let root = conn.setup().roots[n].root;
    conn.randr_query_version(1, 5)?.reply()?;
    let res = conn.randr_get_screen_resources_current(root)?.reply()?;
    let primary = conn.randr_get_output_primary(root)?.reply()?.output;
    let range = conn.randr_get_screen_size_range(root)?.reply()?;
    let atom = |s: &str| -> Res<u32> { Ok(conn.intern_atom(false, s.as_bytes())?.reply()?.atom) };
    let (a_edid, a_type, a_number) = (atom("EDID")?, atom("ConnectorType")?, atom("ConnectorNumber")?);
    let prop = |out, a| -> Vec<u8> {
        conn.randr_get_output_property(out, a, AtomEnum::ANY, 0, 1024, false, false)
            .ok()
            .and_then(|c| c.reply().ok())
            .map(|r| r.data)
            .unwrap_or_default()
    };
    let number = |d: &[u8]| d.first_chunk::<4>().map(|b| u32::from_ne_bytes(*b));

    let (mut screens, mut stale, mut sockets) = (Vec::new(), Vec::new(), Vec::new());
    for &out in &res.outputs {
        let info = conn.randr_get_output_info(out, res.config_timestamp)?.reply()?;
        let connector = String::from_utf8_lossy(&info.name).into_owned();
        // NVIDIA calls one socket DP-0 or DP-1 depending on the signal; type and
        // number stay the same. Drivers without them: the name has to do.
        let kind = number(&prop(out, a_type))
            .and_then(|a| conn.get_atom_name(a).ok()?.reply().ok())
            .map(|r| String::from_utf8_lossy(&r.name).to_lowercase());
        let socket = match (kind, number(&prop(out, a_number))) {
            (Some(k), Some(n)) => format!("{k}-{n}"),
            _ => connector.clone(),
        };
        sockets.push((connector.clone(), socket.clone()));
        if info.connection != randr::Connection::CONNECTED {
            if info.crtc != 0 {
                stale.push(connector);
            }
            continue;
        }
        let find = |id: u32| res.modes.iter().find(|m| m.id == id);
        let all: Vec<_> = info.modes.iter().filter_map(|&id| find(id)).collect();
        let native = all.first().filter(|_| info.num_preferred > 0).map(|m| (m.width.into(), m.height.into()));
        let mut modes: Vec<Mode> = Vec::new();
        for m in &all {
            // Interlaced and double-scanned modes are never what anyone wants.
            let odd = m.mode_flags.contains(ModeFlag::INTERLACE) || m.mode_flags.contains(ModeFlag::DOUBLE_SCAN);
            let m = mode(m);
            if !odd && !modes.contains(&m) {
                modes.push(m);
            }
        }
        let active = match info.crtc {
            0 => None,
            c => {
                let crtc = conn.randr_get_crtc_info(c, res.config_timestamp)?.reply()?;
                find(crtc.mode).map(|m| {
                    let (m, rotation) = (mode(m), rotation(crtc.rotation));
                    let (w, h) = if rotation.sideways() { (m.height, m.width) } else { (m.width, m.height) };
                    Active {
                        mode: m,
                        x: crtc.x.into(),
                        y: crtc.y.into(),
                        rotation,
                        scaled: (w, h) != (crtc.width.into(), crtc.height.into()),
                    }
                })
            }
        };
        let monitor = edid::parse(&prop(out, a_edid)).unwrap_or_else(Monitor::default);
        screens.push(Screen { connector, socket, monitor, modes, native, primary: out == primary, active });
    }
    Ok(Setup {
        screens,
        stale,
        sockets,
        max_active: res.crtcs.len(),
        max_size: (range.max_width.into(), range.max_height.into()),
    })
}

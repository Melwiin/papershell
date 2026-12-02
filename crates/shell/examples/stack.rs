//! Dev check: print the root window's children bottom→top with WM_CLASS/WM_NAME.
use x11rb::connection::Connection;
use x11rb::protocol::xproto::*;
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let (conn, n) = x11rb::connect(None)?;
    let root = conn.setup().roots[n].root;
    for w in conn.query_tree(root)?.reply()?.children {
        let attrs = conn.get_window_attributes(w)?.reply()?;
        if attrs.map_state != MapState::VIEWABLE && attrs.class != WindowClass::INPUT_ONLY {
            continue;
        }
        let get = |p: AtomEnum| conn.get_property(false, w, p, AtomEnum::STRING, 0, 64).ok().and_then(|c| c.reply().ok()).map(|r| String::from_utf8_lossy(&r.value).replace('\0', " ").trim().to_owned()).unwrap_or_default();
        let class = get(AtomEnum::WM_CLASS);
        if class.is_empty() { continue; }
        println!("{w:#x}  {class:<32} {}", get(AtomEnum::WM_NAME));
    }
    Ok(())
}

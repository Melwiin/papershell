//! Dev check: is the pointer grabbed by someone else right now?
use x11rb::connection::Connection;
use x11rb::protocol::xproto::*;
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let (conn, n) = x11rb::connect(None)?;
    let root = conn.setup().roots[n].root;
    let r = conn.grab_pointer(false, root, EventMask::NO_EVENT, GrabMode::ASYNC, GrabMode::ASYNC, x11rb::NONE, x11rb::NONE, x11rb::CURRENT_TIME)?.reply()?;
    if r.status == GrabStatus::SUCCESS {
        conn.ungrab_pointer(x11rb::CURRENT_TIME)?;
        conn.flush()?;
        println!("pointer: free");
    } else {
        println!("pointer: grabbed by another client ({:?})", r.status);
    }
    Ok(())
}

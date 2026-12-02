//! Dev check: is the keyboard grabbed by someone else right now?
use x11rb::connection::Connection;
use x11rb::protocol::xproto::*;
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let (conn, n) = x11rb::connect(None)?;
    let root = conn.setup().roots[n].root;
    let r = conn.grab_keyboard(false, root, x11rb::CURRENT_TIME, GrabMode::ASYNC, GrabMode::ASYNC)?.reply()?;
    if r.status == GrabStatus::SUCCESS {
        conn.ungrab_keyboard(x11rb::CURRENT_TIME)?;
        conn.flush()?;
        println!("keyboard: free");
    } else {
        println!("keyboard: grabbed by another client ({:?})", r.status);
    }
    Ok(())
}

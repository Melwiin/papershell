//! Painting wallpapers on the root window (scanning lives in papershell-core).
//!
//! Heavy work (decoding, scaling, uploading to X) runs on GIO's thread pool so
//! the UI never stutters.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use gtk::gdk_pixbuf::Pixbuf;
use gtk::{gio, glib};

pub use papershell_core::wallpaper::*;

use crate::x11::{self, Rect};

/// What a monitor should show.
#[derive(Clone, Debug, PartialEq)]
pub enum Fill {
    Image(PathBuf),
    /// "#rrggbb"
    Color(String),
}

/// Scale `path` to cover `w`×`h` (cropping the overflow) as BGRX bytes.
fn render_cover(path: &Path, w: i32, h: i32) -> Result<Vec<u8>, String> {
    let (_, pw, ph) = Pixbuf::file_info(path).ok_or("unsupported image")?;
    let scale = (w as f64 / pw as f64).max(h as f64 / ph as f64);
    let (sw, sh) = ((pw as f64 * scale).ceil() as i32, (ph as f64 * scale).ceil() as i32);
    let pb = Pixbuf::from_file_at_scale(path, sw.max(w), sh.max(h), false).map_err(|e| e.to_string())?;
    let (ox, oy) = (((pb.width() - w) / 2).max(0) as usize, ((pb.height() - h) / 2).max(0) as usize);
    let bytes = pb.read_pixel_bytes();
    let (n, stride) = (pb.n_channels() as usize, pb.rowstride() as usize);
    let mut out = vec![0u8; (w * h * 4) as usize];
    for y in 0..h as usize {
        let src = &bytes[(y + oy) * stride..];
        let dst = &mut out[y * w as usize * 4..(y + 1) * w as usize * 4];
        for x in 0..w as usize {
            let p = &src[(x + ox) * n..(x + ox) * n + 3];
            dst[x * 4..x * 4 + 4].copy_from_slice(&[p[2], p[1], p[0], 0xff]);
        }
    }
    Ok(out)
}

fn render_color(hex: &str, w: i32, h: i32) -> Vec<u8> {
    let v = u32::from_str_radix(hex.trim_start_matches('#'), 16).unwrap_or(0);
    let px = [(v & 0xff) as u8, (v >> 8 & 0xff) as u8, (v >> 16 & 0xff) as u8, 0xff];
    px.iter().copied().cycle().take((w * h * 4) as usize).collect()
}

static GENERATION: AtomicU64 = AtomicU64::new(0);
static X_UPLOAD: Mutex<()> = Mutex::new(());

/// Show `jobs` on the root window. Rapid calls (live preview) coalesce:
/// only the newest request is uploaded.
pub fn apply(jobs: Vec<(Rect, Fill)>) {
    let my_gen = GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
    glib::spawn_future_local(async move {
        let res = gio::spawn_blocking(move || -> Result<(), String> {
            let mut regions = Vec::with_capacity(jobs.len());
            for (r, fill) in &jobs {
                if GENERATION.load(Ordering::SeqCst) != my_gen {
                    return Ok(()); // superseded
                }
                let data = match fill {
                    Fill::Image(p) => render_cover(p, r.w as i32, r.h as i32)
                        .map_err(|e| format!("{}: {e}", p.display()))?,
                    Fill::Color(c) => render_color(c, r.w as i32, r.h as i32),
                };
                regions.push((*r, data));
            }
            let _lock = X_UPLOAD.lock().unwrap_or_else(|e| e.into_inner());
            if GENERATION.load(Ordering::SeqCst) != my_gen {
                return Ok(());
            }
            x11::set_root_regions(&regions).map_err(|e| e.to_string())
        })
        .await;
        match res {
            Ok(Ok(())) => {}
            Ok(Err(e)) => eprintln!("papershell: wallpaper: {e}"),
            Err(_) => eprintln!("papershell: wallpaper worker panicked"),
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn color_fill_is_bgrx() {
        assert_eq!(render_color("#112233", 1, 1), vec![0x33, 0x22, 0x11, 0xff]);
    }
}

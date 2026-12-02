//! Wallpapers: folder scan, cached thumbnails, brightness tags, and rendering.
//!
//! Heavy work (decoding 4K JPEGs, scaling, uploading to X) runs on GIO's
//! thread pool so the UI never stutters.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use gtk::gdk_pixbuf::Pixbuf;
use gtk::{gio, glib};
use serde::{Deserialize, Serialize};

use crate::util::home;
use crate::x11::{self, Rect};

const THUMB_WIDTH: i32 = 480;
const EXTENSIONS: [&str; 5] = ["jpg", "jpeg", "png", "webp", "avif"];
/// Below this average lightness (0–100) an image counts as dark.
pub const DARK_BELOW: u8 = 50;

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub path: PathBuf,
    pub name: String,
    pub thumb: PathBuf,
    /// Average perceived lightness, 0 (black) – 100 (white).
    pub lightness: u8,
    pub width: i32,
    pub height: i32,
}

impl Entry {
    pub fn is_dark(&self) -> bool {
        self.lightness < DARK_BELOW
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Cached {
    mtime: u64,
    size: u64,
    lightness: u8,
    width: i32,
    height: i32,
}

fn cache_dir() -> PathBuf {
    std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".cache"))
        .join("papershell/wallpapers")
}

fn thumb_path(path: &Path) -> PathBuf {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    path.hash(&mut h);
    cache_dir().join(format!("{:016x}.jpg", h.finish()))
}

/// Expand a leading `~/`.
pub fn expand(dir: &str) -> PathBuf {
    match dir.strip_prefix("~/") {
        Some(rest) => home().join(rest),
        None => PathBuf::from(dir),
    }
}

/// Average perceived lightness (Rec. 709 luma on sRGB values), 0–100.
pub fn lightness(pb: &Pixbuf) -> u8 {
    let bytes = pb.read_pixel_bytes();
    let (w, h) = (pb.width() as usize, pb.height() as usize);
    let (n, stride) = (pb.n_channels() as usize, pb.rowstride() as usize);
    let (mut sum, mut count) = (0f64, 0u64);
    for y in (0..h).step_by(2) {
        let row = &bytes[y * stride..];
        for x in (0..w).step_by(2) {
            let p = &row[x * n..x * n + 3];
            sum += 0.2126 * p[0] as f64 + 0.7152 * p[1] as f64 + 0.0722 * p[2] as f64;
            count += 1;
        }
    }
    if count == 0 {
        return 0;
    }
    (sum / count as f64 / 255.0 * 100.0).round() as u8
}

fn make_thumb(path: &Path, thumb: &Path) -> Result<Cached, String> {
    let (_, width, height) = Pixbuf::file_info(path).ok_or("unsupported image")?;
    let pb = Pixbuf::from_file_at_scale(path, THUMB_WIDTH, -1, true).map_err(|e| e.to_string())?;
    pb.savev(thumb, "jpeg", &[("quality", "85")]).map_err(|e| e.to_string())?;
    Ok(Cached { mtime: 0, size: 0, lightness: lightness(&pb), width, height })
}

/// Scan `dir`, (re)building thumbnails where needed. Blocking — run off the main thread.
pub fn scan_blocking(dir: &Path) -> Vec<Entry> {
    let cache = cache_dir();
    let _ = std::fs::create_dir_all(&cache);
    let index_path = cache.join("index.json");
    let mut index: HashMap<String, Cached> = std::fs::read_to_string(&index_path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();

    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| {
                    p.extension()
                        .and_then(|e| e.to_str())
                        .is_some_and(|e| EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
                })
                .collect()
        })
        .unwrap_or_default();
    files.sort();

    let mut out = Vec::new();
    let mut changed = false;
    for path in files {
        let key = path.to_string_lossy().into_owned();
        let meta = std::fs::metadata(&path).ok();
        let mtime = meta
            .as_ref()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let size = meta.map(|m| m.len()).unwrap_or(0);
        let thumb = thumb_path(&path);

        let fresh = index
            .get(&key)
            .filter(|c| c.mtime == mtime && c.size == size && thumb.exists())
            .cloned();
        let cached = match fresh {
            Some(c) => c,
            None => match make_thumb(&path, &thumb) {
                Ok(mut c) => {
                    c.mtime = mtime;
                    c.size = size;
                    index.insert(key.clone(), c.clone());
                    changed = true;
                    c
                }
                Err(e) => {
                    eprintln!("papershell: skipping {}: {e}", path.display());
                    continue;
                }
            },
        };
        let name = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        out.push(Entry {
            path,
            name,
            thumb,
            lightness: cached.lightness,
            width: cached.width,
            height: cached.height,
        });
    }
    if changed {
        if let Ok(s) = serde_json::to_string(&index) {
            let _ = std::fs::write(&index_path, s);
        }
    }
    out
}

// ───────────────────────────── Rendering ─────────────────────────────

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

    #[test]
    fn lightness_of_solid_images() {
        let white = Pixbuf::new(gtk::gdk_pixbuf::Colorspace::Rgb, false, 8, 4, 4).unwrap();
        white.fill(0xffffffff);
        assert_eq!(lightness(&white), 100);
        white.fill(0x000000ff);
        assert_eq!(lightness(&white), 0);
    }

    #[test]
    fn tilde_expands() {
        assert!(expand("~/x").ends_with("x"));
        assert!(!expand("~/x").starts_with("~"));
    }
}

//! Wallpapers: folder scan, cached thumbnails and brightness tags.
//!
//! Scanning decodes 4K JPEGs — run it on GIO's thread pool.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

use gtk::gdk_pixbuf::Pixbuf;
use serde::{Deserialize, Serialize};

use crate::util::home;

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

#[cfg(test)]
mod tests {
    use super::*;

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

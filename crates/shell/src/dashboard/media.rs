//! Now playing: MPRIS players on the session bus (Spotify, browsers, mpv, …).

use std::hash::{Hash, Hasher};
use std::path::PathBuf;

use gtk::{gio, glib, prelude::*};

use crate::util::home;

const MPRIS: &str = "org.mpris.MediaPlayer2.";
const PATH: &str = "/org/mpris/MediaPlayer2";
const PLAYER: &str = "org.mpris.MediaPlayer2.Player";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Track {
    pub bus: String,
    pub identity: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub art_url: String,
    pub length_us: i64,
    pub position_us: i64,
    pub playing: bool,
}

fn int(v: &glib::Variant) -> Option<i64> {
    v.get::<i64>().or_else(|| v.get::<u64>().map(|x| x as i64)).or_else(|| v.get::<i32>().map(i64::from))
}

/// Value for `key` in an a{sv} dictionary.
fn lookup(dict: &glib::Variant, key: &str) -> Option<glib::Variant> {
    glib::VariantDict::new(Some(dict)).lookup_value(key, None)
}

fn string(v: Option<glib::Variant>) -> String {
    v.and_then(|v| v.str().map(str::to_owned)).unwrap_or_default()
}

async fn call(conn: &gio::DBusConnection, bus: &str, iface: &str, method: &str, args: Option<glib::Variant>) -> Option<glib::Variant> {
    conn.call_future(Some(bus), PATH, iface, method, args.as_ref(), None, gio::DBusCallFlags::NONE, 800)
        .await
        .ok()
}

async fn read_player(conn: &gio::DBusConnection, bus: &str) -> Option<Track> {
    let props = call(conn, bus, "org.freedesktop.DBus.Properties", "GetAll", Some((PLAYER,).to_variant())).await?;
    let props = props.child_value(0);
    let meta = lookup(&props, "Metadata")?;
    let title = string(lookup(&meta, "xesam:title"));
    if title.is_empty() {
        return None;
    }
    let artist = lookup(&meta, "xesam:artist")
        .and_then(|v| v.get::<Vec<String>>())
        .map(|a| a.join(", "))
        .unwrap_or_default();
    let identity = call(
        conn,
        bus,
        "org.freedesktop.DBus.Properties",
        "Get",
        Some(("org.mpris.MediaPlayer2", "Identity").to_variant()),
    )
    .await
    .and_then(|v| v.child_value(0).as_variant())
    .and_then(|v| v.str().map(str::to_owned))
    .unwrap_or_else(|| bus.trim_start_matches(MPRIS).split('.').next().unwrap_or("").to_owned());
    Some(Track {
        bus: bus.to_owned(),
        identity,
        title,
        artist,
        album: string(lookup(&meta, "xesam:album")),
        art_url: string(lookup(&meta, "mpris:artUrl")),
        length_us: lookup(&meta, "mpris:length").as_ref().and_then(int).unwrap_or(0),
        position_us: lookup(&props, "Position").as_ref().and_then(int).unwrap_or(0),
        playing: string(lookup(&props, "PlaybackStatus")) == "Playing",
    })
}

/// The most relevant player: one that's playing, otherwise the first with a track.
pub async fn current() -> Option<Track> {
    let conn = gio::bus_get_future(gio::BusType::Session).await.ok()?;
    let names = conn
        .call_future(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "ListNames",
            None,
            None,
            gio::DBusCallFlags::NONE,
            800,
        )
        .await
        .ok()?;
    let names: Vec<String> = names.child_value(0).get()?;
    let mut best: Option<Track> = None;
    for name in names.iter().filter(|n| n.starts_with(MPRIS)) {
        if let Some(t) = read_player(&conn, name).await {
            if t.playing {
                return Some(t);
            }
            best.get_or_insert(t);
        }
    }
    best
}

/// PlayPause / Next / Previous on a player.
pub fn control(bus: &str, method: &str) {
    let (bus, method) = (bus.to_owned(), method.to_owned());
    glib::spawn_future_local(async move {
        if let Ok(conn) = gio::bus_get_future(gio::BusType::Session).await {
            let _ = conn
                .call_future(Some(&bus), PATH, PLAYER, &method, None, None, gio::DBusCallFlags::NONE, 800)
                .await;
        }
    });
}

/// Local file for an art URL: file:// as-is, http(s) cached under ~/.cache.
pub fn art_path(url: &str) -> Option<PathBuf> {
    if let Some(p) = url.strip_prefix("file://") {
        return Some(PathBuf::from(p));
    }
    if !url.starts_with("http") {
        return None;
    }
    let mut h = std::collections::hash_map::DefaultHasher::new();
    url.hash(&mut h);
    Some(home().join(format!(".cache/papershell/art/{:016x}", h.finish())))
}

/// Make sure the art is on disk, then call `done` with its path.
pub fn fetch_art(url: &str, done: impl FnOnce(PathBuf) + 'static) {
    let Some(path) = art_path(url) else { return };
    if path.exists() {
        done(path);
        return;
    }
    if let Some(d) = path.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let tmp = path.with_extension("part");
    let argv: Vec<std::ffi::OsString> = vec![
        "curl".into(),
        "-sfL".into(),
        "--max-time".into(),
        "10".into(),
        "-o".into(),
        tmp.clone().into(),
        url.into(),
    ];
    glib::spawn_future_local(async move {
        let args: Vec<&std::ffi::OsStr> = argv.iter().map(|a| a.as_os_str()).collect();
        let Ok(p) = gio::Subprocess::newv(&args, gio::SubprocessFlags::NONE) else { return };
        if p.wait_check_future().await.is_ok() && std::fs::rename(&tmp, &path).is_ok() {
            done(path);
        } else {
            let _ = std::fs::remove_file(&tmp);
        }
    });
}

pub fn clock(us: i64) -> String {
    let s = (us / 1_000_000).max(0);
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_time() {
        assert_eq!(clock(137_104_000), "2:17");
        assert_eq!(clock(3_725_000_000), "1:02:05");
    }

    #[test]
    fn art_paths() {
        assert_eq!(art_path("file:///tmp/a.png"), Some(PathBuf::from("/tmp/a.png")));
        assert!(art_path("https://i.scdn.co/image/x").unwrap().starts_with(home().join(".cache/papershell/art")));
        assert_eq!(art_path("data:abc"), None);
    }
}

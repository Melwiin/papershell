//! What Bluetooth headphones are used for: good sound, or their microphone too.

use std::ffi::OsStr;

use gtk::{gio, glib};
use papershell_core::util::run;
use serde_json::Value;

#[derive(Clone, Debug, PartialEq)]
pub struct Sound {
    card: String,
    /// Profiles for music and for calls.
    music: String,
    call: String,
    pub call_on: bool,
}

impl Sound {
    pub fn choose(&self, call: bool) {
        run(&["pactl", "set-card-profile", &self.card, if call { &self.call } else { &self.music }]);
    }
}

/// From `pactl -f json list cards`. Only if there's a choice.
fn parse(json: &str, address: &str) -> Option<Sound> {
    let cards: Vec<Value> = serde_json::from_str(json).ok()?;
    let card = format!("bluez_card.{}", address.replace(':', "_"));
    let c = cards.iter().find(|c| c["name"].as_str() == Some(&card))?;
    let best = |prefix: &str| {
        c["profiles"]
            .as_object()?
            .iter()
            .filter(|(k, p)| k.starts_with(prefix) && p["available"].as_bool() != Some(false))
            .max_by_key(|(_, p)| p["priority"].as_i64().unwrap_or(0))
            .map(|(k, _)| k.clone())
    };
    let now = c["active_profile"].as_str().unwrap_or_default();
    Some(Sound { music: best("a2dp-sink")?, call: best("headset-head-unit")?, call_on: now.starts_with("headset"), card })
}

pub fn find(address: &str, done: impl FnOnce(Option<Sound>) + 'static) {
    let address = address.to_owned();
    glib::spawn_future_local(async move {
        let argv = ["pactl", "-f", "json", "list", "cards"].map(OsStr::new);
        let flags = gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_SILENCE;
        let out = match gio::Subprocess::newv(&argv, flags) {
            Ok(p) => p.communicate_utf8_future(None).await.ok().and_then(|(o, _)| o),
            Err(_) => None,
        };
        done(out.and_then(|o| parse(&o, &address)));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const CARDS: &str = r#"[{"name":"alsa_card.x","profiles":{},"active_profile":"off"},
        {"name":"bluez_card.00_11_22_33_44_55","active_profile":"headset-head-unit","profiles":{
            "off":{"priority":0,"available":true},
            "a2dp-sink":{"priority":130,"available":true},
            "a2dp-sink-sbc_xq":{"priority":128,"available":true},
            "headset-head-unit-cvsd":{"priority":1,"available":true},
            "headset-head-unit":{"priority":2,"available":true}}}]"#;

    #[test]
    fn headphones() {
        let s = parse(CARDS, "00:11:22:33:44:55").unwrap();
        assert_eq!((s.music.as_str(), s.call.as_str(), s.call_on), ("a2dp-sink", "headset-head-unit", true));
        assert_eq!(parse(CARDS, "00:11:22:33:44:66"), None);
        // No choice: a speaker.
        assert_eq!(parse(&CARDS.replace("headset-head", "x"), "00:11:22:33:44:55"), None);
    }
}

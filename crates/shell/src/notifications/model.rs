//! A notification, and the decisions about it. No GTK widgets here.

use gtk::pango;
use serde::{Deserialize, Serialize};

use papershell_core::config::{NotificationRule, Notifications as Config, RuleAction};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Urgency {
    Low,
    #[default]
    Normal,
    Critical,
}

impl Urgency {
    pub fn from_byte(b: u8) -> Self {
        match b {
            0 => Urgency::Low,
            2 => Urgency::Critical,
            _ => Urgency::Normal,
        }
    }
    pub fn byte(self) -> u8 {
        self as u8
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Action {
    pub id: String,
    pub label: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Notification {
    pub id: u32,
    pub app: String,
    /// Icon name or file, as sent.
    pub icon: String,
    pub desktop_entry: String,
    /// A picture on disk (picture data sent along isn't kept here).
    pub image: String,
    pub title: String,
    /// Pango markup, safe to show.
    pub body: String,
    pub actions: Vec<Action>,
    pub urgency: Urgency,
    /// 0–100.
    pub progress: Option<u32>,
    /// As asked for: -1 decide for me, 0 stay, else milliseconds.
    pub timeout: i32,
    /// Not kept in the hub.
    pub transient: bool,
    /// Stays after an action.
    pub resident: bool,
    /// Same app and tag: replaces the earlier one.
    pub tag: String,
    /// Seconds since 1970.
    pub time: u64,
    pub read: bool,
}

impl Notification {
    pub fn default_action(&self) -> Option<&Action> {
        self.actions.iter().find(|a| a.id == "default")
    }

    /// Actions that get a button.
    pub fn buttons(&self) -> impl Iterator<Item = &Action> {
        self.actions.iter().filter(|a| a.id != "default" && !a.label.trim().is_empty())
    }

    /// How long the popup stays, in milliseconds. `None`: until it's dismissed.
    pub fn duration(&self, cfg: &Config) -> Option<u32> {
        match (self.timeout, self.urgency) {
            (_, Urgency::Critical) if self.timeout <= 0 => None,
            (0, _) => None,
            (ms, _) if ms > 0 => Some((ms as u32).clamp(1000, 120_000)),
            (_, Urgency::Low) => Some(cfg.seconds_low.max(1) * 1000),
            _ => Some(cfg.seconds.max(1) * 1000),
        }
    }
}

/// The spec's action list is flat: id, label, id, label, …
pub fn actions(flat: &[String]) -> Vec<Action> {
    flat.chunks_exact(2).map(|p| Action { id: p[0].clone(), label: p[1].clone() }).collect()
}

/// What happens to a notification that just arrived.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fate {
    /// Not shown, not kept.
    Drop,
    /// Only in the hub.
    Keep,
    /// A popup (and in the hub, unless it's transient).
    Show,
}

/// What's going on when it arrives.
#[derive(Clone, Copy, Debug, Default)]
pub struct Situation {
    pub do_not_disturb: bool,
    /// A fullscreen window is where the popup would go.
    pub fullscreen: bool,
    pub hub_open: bool,
}

pub fn rule_for<'a>(n: &Notification, cfg: &'a Config) -> Option<&'a NotificationRule> {
    let has = |s: &str| !s.is_empty() && (n.app.eq_ignore_ascii_case(s) || n.desktop_entry.eq_ignore_ascii_case(s));
    cfg.rules.iter().find(|r| has(&r.app))
}

pub fn fate(n: &Notification, cfg: &Config, now: Situation) -> Fate {
    match rule_for(n, cfg).map(|r| r.action) {
        Some(RuleAction::Mute) => return Fate::Drop,
        Some(RuleAction::Hub) => return Fate::Keep,
        _ => {}
    }
    if n.urgency == Urgency::Critical {
        return Fate::Show;
    }
    let quiet = now.do_not_disturb || now.hub_open || (now.fullscreen && !cfg.over_fullscreen);
    if quiet { Fate::Keep } else { Fate::Show }
}

/// "now", "5m", "3h", "2d"
pub fn ago(time: u64, now: u64) -> String {
    let s = now.saturating_sub(time);
    match s {
        0..60 => "NOW".into(),
        60..3600 => format!("{}M", s / 60),
        3600..86_400 => format!("{}H", s / 3600),
        _ => format!("{}D", s / 86_400),
    }
}

/// The notifications of one app, newest first.
pub struct Group<'a> {
    pub app: &'a str,
    pub items: Vec<&'a Notification>,
}

/// Grouped by app; groups and their items newest first (as `all` is).
pub fn groups(all: &[Notification]) -> Vec<Group<'_>> {
    let mut out: Vec<Group> = Vec::new();
    for n in all {
        match out.iter_mut().find(|g| g.app == n.app) {
            Some(g) => g.items.push(n),
            None => out.push(Group { app: &n.app, items: vec![n] }),
        }
    }
    out
}

pub fn escape(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o += "&amp;",
            '<' => o += "&lt;",
            '>' => o += "&gt;",
            '"' => o += "&quot;",
            // Not allowed in markup at all.
            c if c.is_control() && c != '\n' && c != '\t' => {}
            c => o.push(c),
        }
    }
    o
}

/// Links that may be opened from a notification.
pub fn safe_link(url: &str) -> bool {
    let u = url.trim().to_ascii_lowercase();
    ["https://", "http://", "mailto:"].iter().any(|p| u.starts_with(p))
}

/// Body text as it arrives → markup that's safe to show. The spec allows b, i, u
/// and a; everything else becomes plain text. Apps send anything, including
/// plain text with stray < and &.
pub fn clean(body: &str) -> String {
    let body: String = body.chars().take(4000).collect();
    let body = body.replace("<br>", "\n").replace("<br/>", "\n").replace("<br />", "\n");
    let mut out = String::new();
    let mut open: Vec<&'static str> = Vec::new();
    let mut rest = body.as_str();
    while let Some(i) = rest.find(['<', '&']) {
        out += &escape(&rest[..i]);
        rest = &rest[i..];
        if rest.starts_with('&') {
            // Keep entities, escape a lone &.
            let end = rest[1..].find(|c: char| !(c.is_ascii_alphanumeric() || c == '#')).map(|e| e + 1);
            match end.filter(|&e| rest[e..].starts_with(';') && e > 1 && known_entity(&rest[1..e])) {
                Some(e) => {
                    out += &rest[..=e];
                    rest = &rest[e + 1..];
                }
                None => {
                    out += "&amp;";
                    rest = &rest[1..];
                }
            }
            continue;
        }
        let Some(end) = rest.find('>') else { break };
        let tag = &rest[1..end];
        match parse_tag(tag) {
            Tag::Open(name, attr) => {
                out += &match attr {
                    Some(url) => format!("<a href=\"{}\">", escape(&url)),
                    None => format!("<{name}>"),
                };
                open.push(name);
                rest = &rest[end + 1..];
            }
            Tag::Close(name) if open.contains(&name) => {
                // Close whatever was left open inside it.
                while let Some(t) = open.pop() {
                    out += &format!("</{t}>");
                    if t == name {
                        break;
                    }
                }
                rest = &rest[end + 1..];
            }
            Tag::Close(_) | Tag::Skip => rest = &rest[end + 1..],
            Tag::Text => {
                out += "&lt;";
                rest = &rest[1..];
            }
        }
    }
    out += &escape(rest);
    while let Some(t) = open.pop() {
        out += &format!("</{t}>");
    }
    let out = out.trim().to_owned();
    // Whatever slipped through: show it as plain text rather than nothing.
    if pango::parse_markup(&out.replace("<a href", "<span font_desc").replace("</a>", "</span>"), '\0').is_ok() {
        out
    } else {
        escape(body.trim())
    }
}

fn known_entity(e: &str) -> bool {
    match e.strip_prefix('#') {
        Some(n) => {
            let v = match n.strip_prefix(['x', 'X']) {
                Some(h) => u32::from_str_radix(h, 16).ok(),
                None => n.parse().ok(),
            };
            v.and_then(char::from_u32).is_some_and(|c| !c.is_control() || c == '\n')
        }
        None => ["amp", "lt", "gt", "quot", "apos"].contains(&e),
    }
}

enum Tag {
    Open(&'static str, Option<String>),
    Close(&'static str),
    /// Known, but not shown (images, spans).
    Skip,
    /// Not a tag: "1 < 2".
    Text,
}

fn parse_tag(t: &str) -> Tag {
    let simple = |n: &str| ["b", "i", "u"].into_iter().find(|s| s.eq_ignore_ascii_case(n));
    if let Some(n) = t.strip_prefix('/') {
        let n = n.trim();
        return match simple(n) {
            Some(s) => Tag::Close(s),
            None if n.eq_ignore_ascii_case("a") => Tag::Close("a"),
            None if n.chars().all(|c| c.is_ascii_alphanumeric()) && !n.is_empty() => Tag::Skip,
            None => Tag::Text,
        };
    }
    let name = t.split([' ', '/', '\n', '\t']).next().unwrap_or_default();
    if let Some(s) = simple(t.trim_end_matches('/').trim()) {
        return Tag::Open(s, None);
    }
    if name.eq_ignore_ascii_case("a") {
        let href = t.find("href").and_then(|i| {
            let v = t[i + 4..].trim_start().strip_prefix('=')?.trim_start();
            let q = v.chars().next().filter(|c| *c == '"' || *c == '\'')?;
            v[1..].split(q).next().map(str::to_owned)
        });
        return match href.filter(|u| safe_link(u)) {
            Some(u) => Tag::Open("a", Some(u.replace("&amp;", "&"))),
            None => Tag::Skip,
        };
    }
    let known = ["img", "span", "p", "div", "small", "big", "tt", "font", "s", "sub", "sup", "strong", "em"];
    if known.iter().any(|k| k.eq_ignore_ascii_case(name)) { Tag::Skip } else { Tag::Text }
}

/// Is raw picture data (the image-data hint) consistent? Nothing is read
/// before this says yes.
pub fn picture_ok(w: i32, h: i32, stride: i32, alpha: bool, bits: i32, channels: i32, len: usize) -> bool {
    let want = if alpha { 4 } else { 3 };
    if !(1..=4096).contains(&w) || !(1..=4096).contains(&h) || bits != 8 || channels != want || stride < w * want {
        return false;
    }
    // The last row needs no padding.
    (h as usize - 1) * stride as usize + (w * want) as usize <= len
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(app: &str, urgency: Urgency) -> Notification {
        Notification { app: app.into(), urgency, timeout: -1, ..Default::default() }
    }

    #[test]
    fn plain_text_is_escaped() {
        assert_eq!(clean("a < b & c > d"), "a &lt; b &amp; c &gt; d");
        assert_eq!(clean("Tom &amp; Jerry &copy; 1&2;"), "Tom &amp; Jerry &amp;copy; 1&amp;2;");
        assert_eq!(clean("if x<y then"), "if x&lt;y then");
        assert_eq!(clean("bell\u{7}"), "bell");
    }

    #[test]
    fn allowed_markup_stays() {
        assert_eq!(clean("<b>bold</b> <I>it</I>"), "<b>bold</b> <i>it</i>");
        assert_eq!(clean("a<br>b"), "a\nb");
        assert_eq!(clean(r#"<a href="https://x.y/?a=1&amp;b=2">x</a>"#), r#"<a href="https://x.y/?a=1&amp;b=2">x</a>"#);
    }

    #[test]
    fn broken_or_dangerous_markup_is_defused() {
        assert_eq!(clean("<b>open"), "<b>open</b>");
        assert_eq!(clean("<b><i>x</b>y"), "<b><i>x</i></b>y");
        assert_eq!(clean("x</b>"), "x");
        assert_eq!(clean(r#"<img src="/etc/passwd"/>hi<script>"#), "hi&lt;script&gt;");
        assert_eq!(clean(r#"<a href="file:///etc/passwd">x</a>"#), "x");
        assert_eq!(clean(r#"<a href="javascript:x">x</a>"#), "x");
        assert_eq!(clean("<span size='900000'>x</span>"), "x");
        assert_eq!(clean("<"), "&lt;");
        assert!(clean(&"<b>".repeat(5000)).len() < 20_000);
    }

    /// Whatever an app sends, the result is valid markup.
    #[test]
    fn anything_becomes_valid_markup() {
        let bits = ["<b>", "</b>", "<i>", "</i>", "<u", "&", "&amp;", "&#0;", "&#x1F408;", "<a href='https://a'>", "</a>", "x", "<", ">", "\"", "\n", "</p>", "猫"];
        let mut seed = 7u64;
        for _ in 0..4000 {
            let mut s = String::new();
            for _ in 0..9 {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                s += bits[(seed >> 33) as usize % bits.len()];
            }
            let c = clean(&s).replace("<a href", "<span font_desc").replace("</a>", "</span>");
            assert!(pango::parse_markup(&c, '\0').is_ok(), "{s:?} → {c:?}");
        }
    }

    #[test]
    fn durations() {
        let c = Config::default();
        assert_eq!(n("a", Urgency::Normal).duration(&c), Some(c.seconds * 1000));
        assert_eq!(n("a", Urgency::Low).duration(&c), Some(c.seconds_low * 1000));
        assert_eq!(n("a", Urgency::Critical).duration(&c), None);
        let t = |ms| Notification { timeout: ms, ..n("a", Urgency::Normal) };
        assert_eq!(t(0).duration(&c), None);
        assert_eq!(t(50).duration(&c), Some(1000));
        assert_eq!(t(9_999_999).duration(&c), Some(120_000));
        assert_eq!(Notification { timeout: 3000, ..n("a", Urgency::Critical) }.duration(&c), Some(3000));
    }

    #[test]
    fn fates() {
        let rule = |app: &str, action| NotificationRule { app: app.into(), action };
        let c = Config { rules: vec![rule("Spotify", RuleAction::Hub), rule("noisy", RuleAction::Mute)], ..Config::default() };
        let calm = Situation::default();
        assert_eq!(fate(&n("x", Urgency::Normal), &c, calm), Fate::Show);
        assert_eq!(fate(&n("spotify", Urgency::Critical), &c, calm), Fate::Keep);
        assert_eq!(fate(&n("Noisy", Urgency::Critical), &c, calm), Fate::Drop);
        for s in [
            Situation { do_not_disturb: true, ..calm },
            Situation { fullscreen: true, ..calm },
            Situation { hub_open: true, ..calm },
        ] {
            assert_eq!(fate(&n("x", Urgency::Normal), &c, s), Fate::Keep);
            assert_eq!(fate(&n("x", Urgency::Critical), &c, s), Fate::Show);
        }
        let over = Config { over_fullscreen: true, ..Config::default() };
        assert_eq!(fate(&n("x", Urgency::Low), &over, Situation { fullscreen: true, ..calm }), Fate::Show);
    }

    #[test]
    fn grouping_keeps_the_newest_first() {
        let all: Vec<_> = ["a", "b", "a", "c", "b"]
            .iter()
            .enumerate()
            .map(|(i, a)| Notification { id: i as u32, ..n(a, Urgency::Normal) })
            .collect();
        let g = groups(&all);
        let ids: Vec<(&str, Vec<u32>)> = g.iter().map(|g| (g.app, g.items.iter().map(|n| n.id).collect())).collect();
        assert_eq!(ids, [("a", vec![0, 2]), ("b", vec![1, 4]), ("c", vec![3])]);
    }

    #[test]
    fn times_and_actions() {
        assert_eq!((ago(100, 130), ago(0, 300), ago(0, 7200), ago(0, 200_000), ago(9, 5)), ("NOW".into(), "5M".into(), "2H".into(), "2D".into(), "NOW".into()));
        let a = actions(&["default".into(), "Open".into(), "x".into(), "Reply".into(), "odd".into()]);
        let m = Notification { actions: a, ..Default::default() };
        assert_eq!(m.default_action().unwrap().label, "Open");
        assert_eq!(m.buttons().map(|b| b.id.as_str()).collect::<Vec<_>>(), ["x"]);
    }

    #[test]
    fn picture_data_is_checked() {
        assert!(picture_ok(2, 2, 8, true, 8, 4, 16));
        assert!(picture_ok(3, 2, 12, false, 8, 3, 21)); // last row unpadded
        assert!(!picture_ok(3, 2, 12, false, 8, 3, 20));
        assert!(!picture_ok(2, 2, 7, true, 8, 4, 16));
        assert!(!picture_ok(2, 2, 8, true, 16, 4, 64));
        assert!(!picture_ok(2, 2, 8, false, 8, 4, 16));
        assert!(!picture_ok(0, 2, 8, true, 8, 4, 16));
        assert!(!picture_ok(100_000, 100_000, 400_000, true, 8, 4, usize::MAX));
    }
}

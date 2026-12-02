//! `papershell notify`: make and test notifications.
//!
//! A plain D-Bus client of whatever notification service is running, so it
//! tests the same road every app takes. See docs/notifications.md.

use std::collections::HashMap;
use std::io::{BufRead, IsTerminal};
use std::time::Duration;

use gtk::glib::variant::ToVariant;
use gtk::{gio, glib};
use serde::Deserialize;

use super::card::expand;
use super::server::{NAME, PATH};

/// What `papershell notify test` sends as its app name.
pub const TEST_APP: &str = "papershell test";

const USAGE: &str = "\
usage: papershell notify TITLE [BODY] [options]
       papershell notify --json            one JSON object per line on stdin
       papershell notify test [NAME|all|clear]   ready-made examples

  -a, --app NAME          who it's from (papershell)
  -i, --icon NAME|FILE    icon from the theme, or a file
      --image FILE        a picture; wide ones are shown large
  -u, --urgency LEVEL     low, normal or critical
  -p, --progress N        0-100, shown as a meter
  -A, --action ID=LABEL   a button (repeat for more); \"default\" is a click
  -t, --seconds N         how long it stays, 0: until dismissed
      --tag TAG           replaces the earlier one with the same app and tag
      --replace ID        replaces the one with this id
      --transient         a popup only, not kept in the hub
      --resident          stays after an action
  -w, --wait              wait until it's gone, print the chosen action

Prints the notification's id. The body may use <b>, <i>, <u> and <a href>.
";

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Request {
    title: String,
    body: String,
    app: String,
    icon: String,
    image: String,
    urgency: super::model::Urgency,
    progress: Option<u32>,
    /// "id=Label"
    actions: Vec<String>,
    seconds: Option<f64>,
    tag: String,
    replace: u32,
    transient: bool,
    resident: bool,
}

/// Raw pixels, for the test that sends a picture along.
struct Pixels {
    w: i32,
    h: i32,
    rgb: Vec<u8>,
}

#[derive(Debug, PartialEq)]
enum Job {
    Send(Request, bool),
    Json(bool),
    Test(String),
    Help,
}

fn parse(args: &[String]) -> Result<Job, String> {
    let mut r = Request::default();
    let (mut wait, mut json) = (false, false);
    let mut words: Vec<&str> = Vec::new();
    let mut it = args.iter().map(String::as_str);
    let mut plain = false;
    while let Some(a) = it.next() {
        if plain || !a.starts_with('-') || a == "-" {
            words.push(a);
            continue;
        }
        // "--app=x" as well as "--app x".
        let (name, inline) = match a.split_once('=').filter(|(n, _)| n.starts_with("--")) {
            Some((n, v)) => (n, Some(v)),
            None => (a, None),
        };
        let mut value = || inline.or_else(|| it.next()).map(str::to_owned).ok_or(format!("{name} needs a value"));
        match name {
            "--" => plain = true,
            "-h" | "--help" => return Ok(Job::Help),
            "-a" | "--app" => r.app = value()?,
            "-i" | "--icon" => r.icon = value()?,
            "--image" => r.image = value()?,
            "-u" | "--urgency" => {
                let v = value()?;
                r.urgency = serde_json::from_value(v.as_str().into())
                    .map_err(|_| format!("--urgency: low, normal or critical, not \"{v}\""))?;
            }
            "-p" | "--progress" => r.progress = Some(number(name, &value()?)?),
            "-A" | "--action" => r.actions.push(value()?),
            "-t" | "--seconds" => r.seconds = Some(number(name, &value()?)?),
            "--tag" => r.tag = value()?,
            "--replace" => r.replace = number(name, &value()?)?,
            "--transient" => r.transient = true,
            "--resident" => r.resident = true,
            "-w" | "--wait" => wait = true,
            "--json" => json = true,
            _ => return Err(format!("unknown option {name}")),
        }
    }
    if json {
        return if words.is_empty() { Ok(Job::Json(wait)) } else { Err("--json reads from stdin".into()) };
    }
    if words.first() == Some(&"test") && !plain && words.len() <= 2 && r == Request::default() {
        return Ok(Job::Test(words.get(1).unwrap_or(&"list").to_string()));
    }
    match words.as_slice() {
        [] => return Err("what should it say?".into()),
        [t] => r.title = t.to_string(),
        [t, b] => (r.title, r.body) = (t.to_string(), b.to_string()),
        _ => return Err("only a title and a body (put quotes around them)".into()),
    }
    check(&r)?;
    Ok(Job::Send(r, wait))
}

fn number<T: std::str::FromStr>(name: &str, v: &str) -> Result<T, String> {
    v.parse().map_err(|_| format!("{name}: \"{v}\" isn't a number"))
}

fn check(r: &Request) -> Result<(), String> {
    if r.title.trim().is_empty() {
        return Err("a title is needed".into());
    }
    if let Some(a) = r.actions.iter().find(|a| a.split_once('=').is_none_or(|(id, _)| id.is_empty())) {
        return Err(format!("action \"{a}\": write it as ID=LABEL"));
    }
    if r.progress.is_some_and(|p| p > 100) {
        return Err("progress goes from 0 to 100".into());
    }
    if r.seconds.is_some_and(|s| !(0.0..=86_400.0).contains(&s)) {
        return Err("seconds go from 0 to 86400".into());
    }
    Ok(())
}

/// Relative files are the caller's.
fn file(s: &str) -> String {
    let s = expand(s);
    if s.is_empty() || s.starts_with('/') || s.contains("://") {
        return s;
    }
    std::path::absolute(&s).map(|p| p.display().to_string()).unwrap_or(s)
}

/// The arguments of `Notify`.
fn message(r: &Request, pixels: Option<&Pixels>) -> glib::Variant {
    let mut hints: HashMap<&str, glib::Variant> = HashMap::new();
    hints.insert("urgency", r.urgency.byte().to_variant());
    if let Some(p) = r.progress {
        hints.insert("value", (p as i32).to_variant());
    }
    if !r.image.is_empty() {
        hints.insert("image-path", file(&r.image).to_variant());
    }
    if !r.tag.is_empty() {
        hints.insert("x-papershell-tag", r.tag.to_variant());
    }
    for (k, v) in [("transient", r.transient), ("resident", r.resident)] {
        if v {
            hints.insert(k, true.to_variant());
        }
    }
    if let Some(p) = pixels {
        let data = (p.w, p.h, p.w * 3, false, 8i32, 3i32, p.rgb.clone());
        hints.insert("image-data", data.to_variant());
    }
    let actions: Vec<String> =
        r.actions.iter().filter_map(|a| a.split_once('=')).flat_map(|(id, l)| [id.to_owned(), l.to_owned()]).collect();
    // A name stays a name: only something with a slash (or that exists) is a file.
    let icon = if r.icon.contains('/') || std::path::Path::new(&r.icon).is_file() { file(&r.icon) } else { r.icon.clone() };
    let app = if r.app.is_empty() { "papershell" } else { &r.app };
    let ms = r.seconds.map_or(-1, |s| (s * 1000.0) as i32);
    (app, r.replace, icon, r.title.as_str(), r.body.as_str(), actions, hints, ms).to_variant()
}

struct Client(gio::DBusConnection);

impl Client {
    fn new() -> Result<Self, String> {
        gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).map(Client).map_err(|e| e.to_string())
    }

    fn send(&self, r: &Request, pixels: Option<&Pixels>) -> Result<u32, String> {
        let reply = self
            .0
            .call_sync(
                Some(NAME),
                PATH,
                NAME,
                "Notify",
                Some(&message(r, pixels)),
                None,
                gio::DBusCallFlags::NONE,
                5000,
                gio::Cancellable::NONE,
            )
            .map_err(|e| format!("no notification service answered: {e}"))?;
        reply.child_value(0).get().ok_or("unexpected answer".into())
    }

    /// Calls `on(id, Some(action) | None: gone)` until it says stop.
    fn events(&self, on: impl Fn(u32, Option<&str>) -> bool + 'static) {
        let main = glib::MainLoop::new(None, false);
        let m = main.clone();
        #[allow(deprecated)]
        let sub = self.0.signal_subscribe(
            Some(NAME),
            Some(NAME),
            None,
            Some(PATH),
            None,
            gio::DBusSignalFlags::NONE,
            move |_, _, _, _, signal, args| {
                let id = args.child_value(0).get::<u32>().unwrap_or(0);
                let stop = match signal {
                    "ActionInvoked" => on(id, args.child_value(1).str()),
                    "NotificationClosed" => on(id, None),
                    _ => false,
                };
                if stop {
                    m.quit();
                }
            },
        );
        main.run();
        #[allow(deprecated)]
        self.0.signal_unsubscribe(sub);
    }
}

pub fn run(args: &[String]) -> u8 {
    let result = parse(args).and_then(|job| match job {
        Job::Help => {
            print!("{USAGE}");
            Ok(())
        }
        Job::Send(r, wait) => {
            let c = Client::new()?;
            let id = c.send(&r, None)?;
            println!("{id}");
            if wait {
                c.events(move |i, action| {
                    if let (true, Some(a)) = (i == id, action) {
                        println!("{a}");
                    }
                    i == id && action.is_none()
                });
            }
            Ok(())
        }
        Job::Json(wait) => json(wait),
        Job::Test(name) => test(&name),
    });
    match result {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("papershell notify: {e}");
            1
        }
    }
}

/// A line of JSON is a notification; the answer is a line of JSON, too.
fn json(wait: bool) -> Result<(), String> {
    let c = Client::new()?;
    let mut open: Vec<u32> = Vec::new();
    let mut failed = false;
    if std::io::stdin().is_terminal() {
        eprintln!("One JSON object per line, e.g. {{\"title\": \"Hello\"}}. Ctrl+D ends.");
    }
    for line in std::io::stdin().lock().lines() {
        let line = line.map_err(|e| e.to_string())?;
        if line.trim().is_empty() {
            continue;
        }
        let sent = serde_json::from_str::<Request>(&line)
            .map_err(|e| e.to_string())
            .and_then(|r| check(&r).and_then(|_| c.send(&r, None)));
        match sent {
            Ok(id) => {
                println!("{}", serde_json::json!({ "id": id }));
                open.push(id);
            }
            Err(e) => {
                failed = true;
                println!("{}", serde_json::json!({ "error": e }));
            }
        }
    }
    if wait && !open.is_empty() {
        let open = std::cell::RefCell::new(open);
        c.events(move |id, action| {
            let mut open = open.borrow_mut();
            if !open.contains(&id) {
                return false;
            }
            match action {
                Some(a) => println!("{}", serde_json::json!({ "id": id, "action": a })),
                None => {
                    println!("{}", serde_json::json!({ "id": id, "closed": true }));
                    open.retain(|i| *i != id);
                }
            }
            open.is_empty()
        });
    }
    if failed { Err("some lines weren't notifications".into()) } else { Ok(()) }
}

// ───────────── Examples ─────────────

const TESTS: [(&str, &str); 11] = [
    ("simple", "title and text"),
    ("long", "a long title and a long text"),
    ("low", "low urgency"),
    ("critical", "critical: red, and stays"),
    ("progress", "a meter that fills up, in place"),
    ("actions", "buttons and a click; answers with what you chose"),
    ("image", "a wide picture, sent as raw pixels"),
    ("avatar", "a small square picture"),
    ("markup", "bold, italic, a link, and broken markup"),
    ("replace", "one that changes in place"),
    ("burst", "eight at once, from two apps"),
];

fn example(title: &str, body: &str) -> Request {
    Request { title: title.into(), body: body.into(), app: TEST_APP.into(), ..Default::default() }
}

fn gradient(w: i32, h: i32) -> Pixels {
    let mut rgb = Vec::with_capacity((w * h * 3) as usize);
    let (cx, cy, r) = (w as f64 * 0.68, h as f64 * 0.42, h as f64 * 0.22);
    for y in 0..h {
        for x in 0..w {
            let ridge = |base: f64, amp: f64, f: f64| {
                h as f64 * base + (x as f64 * f / w as f64).sin() * h as f64 * amp
            };
            let sun = ((x as f64 - cx).powi(2) + (y as f64 - cy).powi(2)).sqrt() < r;
            let c: [u8; 3] = if (y as f64) > ridge(0.78, 0.07, 9.0) {
                [0x12, 0x12, 0x12]
            } else if (y as f64) > ridge(0.62, 0.09, 6.0) {
                [0x6e, 0x6c, 0x67]
            } else if sun {
                [0xb4, 0x23, 0x3c]
            } else {
                [0xe8, 0xe6, 0xe1]
            };
            rgb.extend(c);
        }
    }
    Pixels { w, h, rgb }
}

fn test(name: &str) -> Result<(), String> {
    let pause = |ms| std::thread::sleep(Duration::from_millis(ms));
    match name {
        "list" => {
            println!("papershell notify test NAME\n");
            for (n, what) in TESTS {
                println!("  {n:<10} {what}");
            }
            println!("  {:<10} all of them, one after another", "all");
            println!("  {:<10} remove everything the tests sent", "clear");
            return Ok(());
        }
        "clear" => {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let ok = std::process::Command::new(exe)
                .args(["notifications", "clear", "--app", TEST_APP])
                .status()
                .is_ok_and(|s| s.success());
            return if ok { Ok(()) } else { Err("couldn't clear them".into()) };
        }
        "all" => {
            for (n, _) in TESTS.iter().filter(|(n, _)| *n != "actions") {
                println!("{n}");
                test(n)?;
                pause(1500);
            }
            println!("actions (choose one; Ctrl+C to skip)");
            return test("actions");
        }
        _ => {}
    }
    let c = Client::new()?;
    match name {
        "simple" => {
            c.send(&example("Coffee is ready", "The pot in the kitchen is full."), None)?;
        }
        "long" => {
            let body = "A paragraph that goes on for a while, so it has to wrap over several lines and is cut off in the popup. \
                        The hub shows more of it. Averylongwordwithoutanyplacetobreakitshouldnotpushthecardaround, and neither should https://example.com/a/rather/long/address/that/keeps/going.";
            c.send(&example("A title that is much longer than one line has room for, and then some more", body), None)?;
        }
        "low" => {
            c.send(&Request { urgency: super::model::Urgency::Low, ..example("Indexing finished", "Nothing to do.") }, None)?;
        }
        "critical" => {
            let r = example("Battery is almost empty", "Plug it in, or it turns off in two minutes.");
            c.send(&Request { urgency: super::model::Urgency::Critical, ..r }, None)?;
        }
        "progress" => {
            for p in (0..=100).step_by(5) {
                let done = p == 100;
                let r = example(if done { "Download finished" } else { "Downloading" }, "linux-7.3.tar.xz");
                c.send(&Request { progress: Some(p), tag: "test-progress".into(), ..r }, None)?;
                pause(120);
            }
        }
        "actions" => {
            let r = example("Mia wants to share a file", "holiday.zip, 14 MB. Click the card or choose.");
            let actions = ["default=Open", "accept=Accept", "decline=Decline"].map(String::from).to_vec();
            let id = c.send(&Request { actions, seconds: Some(30.0), ..r }, None)?;
            let chosen = std::rc::Rc::new(std::cell::RefCell::new(None));
            let keep = chosen.clone();
            c.events(move |i, a| {
                if let (true, Some(a)) = (i == id, a) {
                    *keep.borrow_mut() = Some(a.to_owned());
                }
                i == id
            });
            let what = chosen.borrow().clone();
            println!("{}", what.as_deref().unwrap_or("dismissed"));
            if let Some(a) = what {
                c.send(&example("It worked", &format!("You chose \"{a}\".")), None)?;
            }
        }
        "image" => {
            c.send(&example("New wallpaper", "Sent as raw pixels, without a file."), Some(&gradient(640, 260)))?;
        }
        "avatar" => {
            c.send(&example("Mia", "Are you coming tonight?"), Some(&gradient(96, 96)))?;
        }
        "markup" => {
            let body = "<b>Bold</b>, <i>italic</i>, <u>underlined</u> and <a href=\"https://example.com\">a link</a>.\n1 < 2 & <blink>unknown tags</blink> are <b>harmless";
            c.send(&example("Markup", body), None)?;
        }
        "replace" => {
            let id = c.send(&example("Before", "This changes in a moment …"), None)?;
            pause(1500);
            let r = example("After", "… and it's still the same notification, with more text than before, so the card grows.");
            c.send(&Request { replace: id, ..r }, None)?;
        }
        "burst" => {
            for i in 1..=8 {
                let mut r = example(&format!("Message {i} of 8"), "They queue up instead of filling the screen.");
                if i % 2 == 0 {
                    r.app = format!("{TEST_APP} 2");
                }
                c.send(&r, None)?;
                pause(60);
            }
        }
        _ => return Err(format!("there is no test \"{name}\" (papershell notify test lists them)")),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notifications::model::Urgency;

    fn p(a: &[&str]) -> Result<Job, String> {
        parse(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn options() {
        let Ok(Job::Send(r, true)) = p(&[
            "Hi", "--app=Mail", "-u", "critical", "there", "-p", "40", "-A", "open=Open it", "-t", "2.5", "--wait",
        ]) else {
            panic!()
        };
        assert_eq!((r.title.as_str(), r.body.as_str(), r.app.as_str()), ("Hi", "there", "Mail"));
        assert_eq!((r.urgency, r.progress, r.seconds), (Urgency::Critical, Some(40), Some(2.5)));
        assert_eq!(r.actions, ["open=Open it"]);
        assert!(p(&[]).is_err());
        assert!(p(&["a", "b", "c"]).is_err());
        assert!(p(&["a", "-u", "loud"]).is_err());
        assert!(p(&["a", "-p", "101"]).is_err());
        assert!(p(&["a", "-A", "nolabel"]).is_err());
        assert!(p(&["a", "--nope"]).is_err());
        assert!(p(&["a", "--app"]).is_err());
        // After "--" everything is text.
        assert!(matches!(p(&["--", "-5 degrees"]), Ok(Job::Send(r, false)) if r.title == "-5 degrees"));
        assert_eq!(p(&["test"]), Ok(Job::Test("list".into())));
        assert_eq!(p(&["test", "burst"]), Ok(Job::Test("burst".into())));
        assert!(matches!(p(&["--", "test"]), Ok(Job::Send(..))));
        assert_eq!(p(&["--json", "-w"]), Ok(Job::Json(true)));
    }

    #[test]
    fn json_lines() {
        let r: Request =
            serde_json::from_str(r#"{"title":"T","urgency":"low","actions":["a=A"],"progress":3}"#).unwrap();
        assert_eq!((r.urgency, r.progress), (Urgency::Low, Some(3)));
        assert!(serde_json::from_str::<Request>(r#"{"titel":"T"}"#).is_err());
    }

    #[test]
    fn the_message_has_the_right_shape() {
        let Ok(Job::Send(r, _)) = p(&["T", "B", "--transient", "-A", "x=Y=Z"]) else { panic!() };
        let m = message(&r, Some(&gradient(8, 4)));
        assert_eq!(m.type_().as_str(), "(susssasa{sv}i)");
        let acts: Vec<String> = m.child_value(5).get().unwrap();
        assert_eq!(acts, ["x", "Y=Z"]);
        let dict = glib::VariantDict::new(Some(&m.child_value(6)));
        assert_eq!(dict.lookup_value("image-data", None).unwrap().type_().as_str(), "(iiibiiay)");
        assert_eq!(dict.lookup_value("transient", None).unwrap().get::<bool>(), Some(true));
    }

    #[test]
    fn every_example_is_known() {
        let mut names: Vec<_> = TESTS.iter().map(|t| t.0).collect();
        names.dedup();
        assert_eq!(names.len(), TESTS.len());
    }
}

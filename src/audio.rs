//! Audio: PipeWire (via pactl) backend, bar cell and panel.
//!
//! Bar cell:  VOL ▮▮▮▮▯▯▯▯▯▯ 40   — scroll = volume, right-click = mute, click = panel.
//! Panel:     OUTPUT (slider, mute, device picker) · INPUT (same) · APPS (per-app volume).

use std::cell::{Cell, RefCell};
use std::ffi::OsStr;
use std::rc::Rc;
use std::time::Duration;

use gtk::{gio, glib, pango, prelude::*};
use serde_json::Value;

use crate::util::run;

// ───────────────────────────── Backend ─────────────────────────────

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Device {
    pub name: String,
    pub description: String,
    pub volume: u32,
    pub mute: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stream {
    pub index: u32,
    pub app: String,
    pub title: String,
    pub volume: u32,
    pub mute: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AudioState {
    pub sinks: Vec<Device>,
    pub sources: Vec<Device>,
    pub streams: Vec<Stream>,
    pub default_sink: String,
    pub default_source: String,
}

impl AudioState {
    pub fn sink(&self) -> Option<&Device> {
        self.sinks.iter().find(|d| d.name == self.default_sink).or(self.sinks.first())
    }
    pub fn source(&self) -> Option<&Device> {
        self.sources.iter().find(|d| d.name == self.default_source).or(self.sources.first())
    }
    /// Changes when rows must be rebuilt (not just values updated).
    fn structure_key(&self) -> String {
        let names = |v: &[Device]| v.iter().map(|d| d.name.as_str()).collect::<Vec<_>>().join(",");
        let streams = self.streams.iter().map(|s| s.index.to_string()).collect::<Vec<_>>().join(",");
        format!(
            "{}|{}|{}|{}|{}",
            names(&self.sinks),
            self.default_sink,
            names(&self.sources),
            self.default_source,
            streams
        )
    }
}

/// Average channel volume in percent.
fn volume_percent(obj: &Value) -> u32 {
    let Some(map) = obj.get("volume").and_then(Value::as_object) else { return 0 };
    let vals: Vec<f64> = map
        .values()
        .filter_map(|ch| ch.get("value").and_then(Value::as_f64))
        .collect();
    if vals.is_empty() {
        return 0;
    }
    let avg = vals.iter().sum::<f64>() / vals.len() as f64;
    (avg / 65536.0 * 100.0).round() as u32
}

fn device(obj: &Value) -> Device {
    let s = |k: &str| obj.get(k).and_then(Value::as_str).unwrap_or_default().to_owned();
    Device {
        name: s("name"),
        description: s("description"),
        volume: volume_percent(obj),
        mute: obj.get("mute").and_then(Value::as_bool).unwrap_or(false),
    }
}

fn stream(obj: &Value) -> Stream {
    let prop = |k: &str| {
        obj.get("properties")
            .and_then(|p| p.get(k))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    let app = {
        let a = prop("application.name");
        if a.is_empty() { prop("application.process.binary") } else { a }
    };
    Stream {
        index: obj.get("index").and_then(Value::as_u64).unwrap_or(0) as u32,
        app,
        title: prop("media.name"),
        volume: volume_percent(obj),
        mute: obj.get("mute").and_then(Value::as_bool).unwrap_or(false),
    }
}

pub fn parse(sinks: &str, sources: &str, streams: &str, default_sink: &str, default_source: &str) -> AudioState {
    let arr = |s: &str| serde_json::from_str::<Vec<Value>>(s).unwrap_or_default();
    AudioState {
        sinks: arr(sinks).iter().map(device).collect(),
        sources: arr(sources)
            .iter()
            .map(device)
            .filter(|d| !d.name.ends_with(".monitor"))
            .collect(),
        streams: arr(streams).iter().map(stream).collect(),
        default_sink: default_sink.trim().to_owned(),
        default_source: default_source.trim().to_owned(),
    }
}

async fn output(argv: &[&str]) -> String {
    let args: Vec<&OsStr> = argv.iter().map(OsStr::new).collect();
    let Ok(p) = gio::Subprocess::newv(&args, gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_SILENCE)
    else {
        return String::new();
    };
    match p.communicate_utf8_future(None).await {
        Ok((out, _)) => out.map(|s| s.to_string()).unwrap_or_default(),
        Err(_) => String::new(),
    }
}

async fn query() -> AudioState {
    let sinks = output(&["pactl", "-f", "json", "list", "sinks"]).await;
    let sources = output(&["pactl", "-f", "json", "list", "sources"]).await;
    let streams = output(&["pactl", "-f", "json", "list", "sink-inputs"]).await;
    let ds = output(&["pactl", "get-default-sink"]).await;
    let dsrc = output(&["pactl", "get-default-source"]).await;
    parse(&sinks, &sources, &streams, &ds, &dsrc)
}

/// Shared audio controller: holds the latest state and notifies listeners.
pub struct AudioCtl {
    state: RefCell<AudioState>,
    listeners: RefCell<Vec<Box<dyn Fn(&AudioState)>>>,
    refresh_pending: Cell<bool>,
    pub step: Cell<u32>,
    pub max: Cell<u32>,
}

impl AudioCtl {
    pub fn start(step: u32, max: u32) -> Rc<Self> {
        let ctl = Rc::new(AudioCtl {
            state: RefCell::default(),
            listeners: RefCell::default(),
            refresh_pending: Cell::new(false),
            step: Cell::new(step),
            max: Cell::new(max),
        });
        ctl.refresh();
        let weak = Rc::downgrade(&ctl);
        glib::spawn_future_local(async move {
            loop {
                let argv = [OsStr::new("pactl"), OsStr::new("subscribe")];
                if let Ok(p) = gio::Subprocess::newv(&argv, gio::SubprocessFlags::STDOUT_PIPE) {
                    crate::util::track(&p);
                    let reader = gio::DataInputStream::new(&p.stdout_pipe().expect("piped"));
                    while let Ok(Some(_line)) = reader.read_line_utf8_future(glib::Priority::DEFAULT).await {
                        match weak.upgrade() {
                            Some(c) => c.refresh(),
                            None => {
                                p.force_exit();
                                return;
                            }
                        }
                    }
                    crate::util::untrack(&p);
                }
                glib::timeout_future_seconds(2).await;
                match weak.upgrade() {
                    Some(c) => c.refresh(),
                    None => return,
                }
            }
        });
        ctl
    }

    pub fn state(&self) -> AudioState {
        self.state.borrow().clone()
    }

    pub fn connect(&self, f: impl Fn(&AudioState) + 'static) {
        f(&self.state.borrow());
        self.listeners.borrow_mut().push(Box::new(f));
    }

    /// Re-query (coalesces bursts of events into one query).
    pub fn refresh(self: &Rc<Self>) {
        if self.refresh_pending.replace(true) {
            return;
        }
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            glib::timeout_future(Duration::from_millis(30)).await;
            let Some(c) = weak.upgrade() else { return };
            c.refresh_pending.set(false);
            let st = query().await;
            if *c.state.borrow() != st {
                *c.state.borrow_mut() = st;
                let st = c.state.borrow();
                for f in c.listeners.borrow().iter() {
                    f(&st);
                }
            }
        });
    }

    pub fn set_sink_volume(&self, name: &str, pct: u32) {
        run(&["pactl", "set-sink-volume", name, &format!("{}%", pct.min(self.max.get()))]);
    }
    pub fn set_source_volume(&self, name: &str, pct: u32) {
        run(&["pactl", "set-source-volume", name, &format!("{}%", pct.min(self.max.get()))]);
    }
    pub fn set_stream_volume(&self, index: u32, pct: u32) {
        run(&["pactl", "set-sink-input-volume", &index.to_string(), &format!("{}%", pct.min(self.max.get()))]);
    }
    pub fn toggle_sink_mute(&self, name: &str) {
        run(&["pactl", "set-sink-mute", name, "toggle"]);
    }
    pub fn toggle_source_mute(&self, name: &str) {
        run(&["pactl", "set-source-mute", name, "toggle"]);
    }
    pub fn toggle_stream_mute(&self, index: u32) {
        run(&["pactl", "set-sink-input-mute", &index.to_string(), "toggle"]);
    }
    pub fn set_default_sink(&self, name: &str) {
        run(&["pactl", "set-default-sink", name]);
    }
    pub fn set_default_source(&self, name: &str) {
        run(&["pactl", "set-default-source", name]);
    }

    /// Scroll on the bar: nudge the default output.
    pub fn nudge(&self, up: bool) {
        let st = self.state.borrow();
        let Some(sink) = st.sink() else { return };
        let step = self.step.get() as i64;
        let v = (sink.volume as i64 + if up { step } else { -step }).clamp(0, self.max.get() as i64);
        self.set_sink_volume(&sink.name.clone(), v as u32);
    }
}

// ───────────────────────────── Shared widgets ─────────────────────────────

fn mono(text: &str) -> gtk::Label {
    let l = gtk::Label::new(Some(text));
    l.add_css_class("label-mono");
    l
}

fn set_class(w: &impl IsA<gtk::Widget>, class: &str, on: bool) {
    if on { w.add_css_class(class) } else { w.remove_css_class(class) }
}

/// Ten little hairline boxes, filled up to `pct` — Skyward's progress segments.
pub struct Meter {
    pub widget: gtk::Box,
    cells: Vec<gtk::Box>,
}

impl Meter {
    pub fn new(n: usize) -> Self {
        let widget = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        widget.add_css_class("meter");
        widget.set_valign(gtk::Align::Center);
        let cells = (0..n)
            .map(|_| {
                let c = gtk::Box::new(gtk::Orientation::Horizontal, 0);
                c.add_css_class("meter-cell");
                widget.append(&c);
                c
            })
            .collect();
        Meter { widget, cells }
    }
    pub fn set(&self, pct: u32) {
        let n = self.cells.len() as u32;
        let filled = ((pct.min(100) * n) as f64 / 100.0).round() as u32;
        for (i, c) in self.cells.iter().enumerate() {
            set_class(c, "on", (i as u32) < filled);
        }
    }
}

/// Sends at most one value per 40 ms while a slider is dragged.
struct Throttle {
    pending: Cell<Option<u32>>,
    scheduled: Cell<bool>,
}

impl Throttle {
    fn new() -> Rc<Self> {
        Rc::new(Throttle { pending: Cell::new(None), scheduled: Cell::new(false) })
    }
    fn push(self: &Rc<Self>, v: u32, send: impl Fn(u32) + 'static) {
        self.pending.set(Some(v));
        if self.scheduled.replace(true) {
            return;
        }
        let me = self.clone();
        glib::timeout_add_local_once(Duration::from_millis(40), move || {
            me.scheduled.set(false);
            if let Some(v) = me.pending.take() {
                send(v);
            }
        });
    }
}

/// Slider + value + mute button, kept in sync with backend state.
struct SliderRow {
    widget: gtk::Box,
    scale: gtk::Scale,
    value: gtk::Label,
    mute: gtk::Button,
    updating: Rc<Cell<bool>>,
}

impl SliderRow {
    fn new(max: u32, on_change: impl Fn(u32) + 'static, on_mute: impl Fn() + 'static) -> Self {
        let widget = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        widget.add_css_class("slider-row");
        let scale = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, max as f64, 1.0);
        scale.set_hexpand(true);
        scale.set_draw_value(false);
        scale.set_cursor_from_name(Some("pointer"));
        let value = mono("0");
        value.add_css_class("value");
        value.set_width_chars(3);
        value.set_xalign(1.0);
        let mute = gtk::Button::new();
        mute.set_child(Some(&mono("MUTE")));
        mute.add_css_class("btn-outline");
        mute.set_cursor_from_name(Some("pointer"));
        mute.connect_clicked(move |_| on_mute());

        let updating = Rc::new(Cell::new(false));
        let throttle = Throttle::new();
        let on_change = Rc::new(on_change);
        let u = updating.clone();
        let value_label = value.clone();
        scale.connect_value_changed(move |s| {
            let v = s.value().round() as u32;
            value_label.set_text(&v.to_string());
            if u.get() {
                return;
            }
            let f = on_change.clone();
            throttle.push(v, move |v| f(v));
        });

        widget.append(&scale);
        widget.append(&value);
        widget.append(&mute);
        SliderRow { widget, scale, value, mute, updating }
    }

    fn set(&self, volume: u32, muted: bool) {
        // Don't fight the user mid-drag.
        if !self.scale.state_flags().contains(gtk::StateFlags::ACTIVE) {
            self.updating.set(true);
            self.scale.set_value(volume as f64);
            self.updating.set(false);
        }
        self.value.set_text(&volume.to_string());
        if let Some(l) = self.mute.child().and_downcast::<gtk::Label>() {
            l.set_text(if muted { "UNMUTE" } else { "MUTE" });
        }
        set_class(&self.mute, "active", muted);
        set_class(&self.widget, "muted", muted);
    }
}

// ───────────────────────────── Bar cell ─────────────────────────────

pub struct AudioCell {
    pub widget: gtk::Box,
    meter: Meter,
    value: gtk::Label,
    title: gtk::Label,
    mic_off: gtk::Label,
}

impl AudioCell {
    pub fn new(ctl: &Rc<AudioCtl>, on_click: impl Fn(&gtk::Box) + 'static) -> Rc<Self> {
        let widget = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        widget.add_css_class("cell");
        widget.add_css_class("audio");
        widget.set_cursor_from_name(Some("pointer"));
        let title = mono("VOL");
        title.add_css_class("muted-label");
        let meter = Meter::new(10);
        let value = mono("");
        value.add_css_class("value");
        value.set_width_chars(3);
        value.set_xalign(1.0);
        let mic_off = mono("MIC OFF");
        mic_off.add_css_class("warn");
        mic_off.set_visible(false);
        widget.append(&title);
        widget.append(&meter.widget);
        widget.append(&value);
        widget.append(&mic_off);

        // Scroll = volume
        let scroll = gtk::EventControllerScroll::new(
            gtk::EventControllerScrollFlags::VERTICAL | gtk::EventControllerScrollFlags::DISCRETE,
        );
        let c = ctl.clone();
        scroll.connect_scroll(move |_, _, dy| {
            c.nudge(dy < 0.0);
            glib::Propagation::Stop
        });
        widget.add_controller(scroll);

        // Left = panel, right = mute
        let click = gtk::GestureClick::new();
        click.set_button(0);
        let c = ctl.clone();
        let w = widget.clone();
        click.connect_released(move |g, _, _, _| match g.current_button() {
            3 => {
                if let Some(s) = c.state().sink() {
                    c.toggle_sink_mute(&s.name);
                }
            }
            1 => on_click(&w),
            _ => {}
        });
        widget.add_controller(click);

        let cell = Rc::new(AudioCell { widget, meter, value, title, mic_off });
        let weak = Rc::downgrade(&cell);
        ctl.connect(move |st| {
            if let Some(c) = weak.upgrade() {
                c.update(st);
            }
        });
        cell
    }

    fn update(&self, st: &AudioState) {
        match st.sink() {
            Some(s) => {
                self.meter.set(s.volume);
                self.value.set_text(&s.volume.to_string());
                self.title.set_text(if s.mute { "MUTED" } else { "VOL" });
                set_class(&self.widget, "is-muted", s.mute);
            }
            None => {
                self.meter.set(0);
                self.value.set_text("—");
                self.title.set_text("NO OUTPUT");
            }
        }
        self.mic_off.set_visible(st.source().is_some_and(|s| s.mute));
    }
}

// ───────────────────────────── Panel ─────────────────────────────

pub struct AudioPanel {
    pub widget: gtk::Box,
    ctl: Rc<AudioCtl>,
    key: RefCell<String>,
    out_row: RefCell<Option<SliderRow>>,
    in_row: RefCell<Option<SliderRow>>,
    app_rows: RefCell<Vec<(u32, SliderRow)>>,
}

impl AudioPanel {
    pub fn new(ctl: &Rc<AudioCtl>) -> Rc<Self> {
        let widget = gtk::Box::new(gtk::Orientation::Vertical, 0);
        widget.add_css_class("audio-panel");
        let panel = Rc::new(AudioPanel {
            widget,
            ctl: ctl.clone(),
            key: RefCell::default(),
            out_row: RefCell::default(),
            in_row: RefCell::default(),
            app_rows: RefCell::default(),
        });
        let weak = Rc::downgrade(&panel);
        ctl.connect(move |st| {
            if let Some(p) = weak.upgrade() {
                p.update(st);
            }
        });
        panel
    }

    /// Force a rebuild (e.g. after max volume changed in the config).
    pub fn invalidate(&self) {
        self.key.borrow_mut().clear();
        self.update(&self.ctl.state());
    }

    fn section(title: &str, aside: Option<&str>) -> (gtk::Box, gtk::Box) {
        let sec = gtk::Box::new(gtk::Orientation::Vertical, 10);
        sec.add_css_class("section");
        let head = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        let t = mono(title);
        t.add_css_class("section-title");
        t.set_hexpand(true);
        t.set_xalign(0.0);
        head.append(&t);
        if let Some(a) = aside {
            let a = mono(a);
            a.add_css_class("section-title");
            head.append(&a);
        }
        sec.append(&head);
        (sec, head)
    }

    fn device_name(text: &str) -> gtk::Label {
        let l = gtk::Label::new(Some(text));
        l.add_css_class("device-name");
        l.set_xalign(0.0);
        l.set_ellipsize(pango::EllipsizeMode::End);
        l
    }

    fn picker(&self, devices: &[Device], default: &str, choose: impl Fn(&str) + Clone + 'static) -> gtk::Box {
        let list = gtk::Box::new(gtk::Orientation::Vertical, 0);
        list.add_css_class("device-list");
        for d in devices {
            let b = gtk::Button::new();
            b.add_css_class("device-row");
            b.set_cursor_from_name(Some("pointer"));
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
            let mark = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            mark.add_css_class("mark");
            mark.set_valign(gtk::Align::Center);
            let selected = d.name == default;
            set_class(&b, "selected", selected);
            let l = gtk::Label::new(Some(&d.description));
            l.set_xalign(0.0);
            l.set_hexpand(true);
            l.set_ellipsize(pango::EllipsizeMode::End);
            row.append(&mark);
            row.append(&l);
            b.set_child(Some(&row));
            let name = d.name.clone();
            let f = choose.clone();
            b.connect_clicked(move |_| f(&name));
            list.append(&b);
        }
        list
    }

    fn rebuild(&self, st: &AudioState) {
        while let Some(c) = self.widget.first_child() {
            self.widget.remove(&c);
        }
        let max = self.ctl.max.get();

        // OUTPUT
        let (sec, _) = Self::section("OUTPUT", None);
        if let Some(sink) = st.sink() {
            sec.append(&Self::device_name(&sink.description));
            let (c1, c2, name1, name2) = (self.ctl.clone(), self.ctl.clone(), sink.name.clone(), sink.name.clone());
            let row = SliderRow::new(max, move |v| c1.set_sink_volume(&name1, v), move || c2.toggle_sink_mute(&name2));
            sec.append(&row.widget);
            *self.out_row.borrow_mut() = Some(row);
            if st.sinks.len() > 1 {
                let c = self.ctl.clone();
                sec.append(&self.picker(&st.sinks, &st.default_sink, move |n| c.set_default_sink(n)));
            }
        } else {
            sec.append(&Self::device_name("No output device"));
            *self.out_row.borrow_mut() = None;
        }
        self.widget.append(&sec);

        // INPUT
        let (sec, _) = Self::section("INPUT", None);
        if let Some(src) = st.source() {
            sec.append(&Self::device_name(&src.description));
            let (c1, c2, name1, name2) = (self.ctl.clone(), self.ctl.clone(), src.name.clone(), src.name.clone());
            let row =
                SliderRow::new(max, move |v| c1.set_source_volume(&name1, v), move || c2.toggle_source_mute(&name2));
            sec.append(&row.widget);
            *self.in_row.borrow_mut() = Some(row);
            if st.sources.len() > 1 {
                let c = self.ctl.clone();
                sec.append(&self.picker(&st.sources, &st.default_source, move |n| c.set_default_source(n)));
            }
        } else {
            sec.append(&Self::device_name("No input device"));
            *self.in_row.borrow_mut() = None;
        }
        self.widget.append(&sec);

        // APPS
        let mut apps = Vec::new();
        let count = st.streams.len().to_string();
        let (sec, _) = Self::section("APPS", Some(&count));
        if st.streams.is_empty() {
            let l = gtk::Label::new(Some("Nothing is playing"));
            l.add_css_class("hint");
            l.set_xalign(0.0);
            sec.append(&l);
        }
        for s in &st.streams {
            let name = if s.title.is_empty() || s.title == s.app {
                s.app.clone()
            } else {
                format!("{} — {}", s.app, s.title)
            };
            sec.append(&Self::device_name(&name));
            let (c1, c2, idx) = (self.ctl.clone(), self.ctl.clone(), s.index);
            let row = SliderRow::new(max, move |v| c1.set_stream_volume(idx, v), move || c2.toggle_stream_mute(idx));
            sec.append(&row.widget);
            apps.push((s.index, row));
        }
        self.widget.append(&sec);
        *self.app_rows.borrow_mut() = apps;
    }

    fn update(&self, st: &AudioState) {
        let key = st.structure_key();
        if *self.key.borrow() != key {
            self.rebuild(st);
            *self.key.borrow_mut() = key;
        }
        if let (Some(row), Some(s)) = (self.out_row.borrow().as_ref(), st.sink()) {
            row.set(s.volume, s.mute);
        }
        if let (Some(row), Some(s)) = (self.in_row.borrow().as_ref(), st.source()) {
            row.set(s.volume, s.mute);
        }
        for (idx, row) in self.app_rows.borrow().iter() {
            if let Some(s) = st.streams.iter().find(|s| s.index == *idx) {
                row.set(s.volume, s.mute);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_pactl_json() {
        let sinks = r#"[{"name":"out.a","description":"Speakers","mute":false,
            "volume":{"front-left":{"value":26214},"front-right":{"value":26214}}}]"#;
        let sources = r#"[{"name":"out.a.monitor","description":"Monitor","mute":false,"volume":{}},
            {"name":"mic","description":"Mic","mute":true,"volume":{"mono":{"value":65536}}}]"#;
        let streams = r#"[{"index":7,"mute":false,"volume":{"front-left":{"value":65536}},
            "properties":{"application.name":"Firefox","media.name":"Video"}}]"#;
        let st = parse(sinks, sources, streams, "out.a\n", "mic\n");
        assert_eq!(st.sink().unwrap().volume, 40);
        assert_eq!(st.sources.len(), 1, "monitor sources are hidden");
        assert!(st.source().unwrap().mute);
        assert_eq!(st.streams[0].app, "Firefox");
        assert_eq!(st.streams[0].volume, 100);
    }
}

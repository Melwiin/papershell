//! Dashboard (Super+D): greeting, now playing, and live system numbers.
//!
//!   DIENSTAG 1 DEZEMBER                                             20:14
//!   Good evening, you                                          UP 2H 14M
//!   ┌─ NOW PLAYING ─────────────┬─ CPU ──────────┬─ GPU ──────────┐
//!   │ [art]  Title              │ ▢ 23 %         │ ▢ 41 %         │
//!   │        Artist · Album     │ ╱╲╱‾╲__ spark  │ ╱╲__╱‾ spark   │
//!   │ ━━━━━━━━━━━━──── 2:17     ├─ MEMORY ───────┼─ NETWORK ──────┤
//!   │ ⏮  ⏯  ⏭                   │ ▢ 9.8 / 32 GB  │ ▢ ↓ 2.4 MB/s   │
//!   └───────────────────────────┴────────────────┴────────────────┘
//!
//! Each card has its own calm accent (CPU blue, GPU green, memory purple,
//! network ochre); now playing takes a softened color from the album art.
//! Keys: Space play/pause · ←/→ previous/next · Esc close.

pub mod media;
pub mod stats;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use gtk::gdk_pixbuf::Pixbuf;
use gtk::{gdk, gio, glib, pango, prelude::*};

use crate::audio::Meter;
use crate::theme::{Palette, Theme};
use crate::util::{track, untrack};
use crate::x11::{self, Rect};
use media::Track;
use stats::{Gpu, Sampler, Series};

const WIDTH: i32 = 1280;
const NP_WIDTH: i32 = 520;
const ART: i32 = 280;

// Nerd Font glyphs
const G_CPU: &str = "\u{f2db}";
const G_GPU: &str = "\u{f26c}";
const G_MEM: &str = "\u{f1c0}";
const G_NET: &str = "\u{f0e8}";
const G_MUSIC: &str = "\u{f001}";
const G_PREV: &str = "\u{f048}";
const G_NEXT: &str = "\u{f051}";
const G_PLAY: &str = "\u{f04b}";
const G_PAUSE: &str = "\u{f04c}";

fn rgb(hex: &str) -> (f64, f64, f64) {
    let v = u32::from_str_radix(hex.trim_start_matches('#'), 16).unwrap_or(0);
    ((v >> 16 & 0xff) as f64 / 255.0, (v >> 8 & 0xff) as f64 / 255.0, (v & 0xff) as f64 / 255.0)
}

fn hex((r, g, b): (f64, f64, f64)) -> String {
    let c = |x: f64| (x.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{:02x}{:02x}{:02x}", c(r), c(g), c(b))
}

fn mix(a: (f64, f64, f64), b: (f64, f64, f64), t: f64) -> (f64, f64, f64) {
    (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t, a.2 + (b.2 - a.2) * t)
}

/// Turn any color into a calm accent: limited saturation, readable lightness.
fn soften((r, g, b): (f64, f64, f64), dark: bool) -> (f64, f64, f64) {
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let l = (max + min) / 2.0;
    let d = max - min;
    let (mut h, s) = if d == 0.0 {
        (0.0, 0.0)
    } else {
        let s = d / (1.0 - (2.0 * l - 1.0).abs());
        let h = if max == r {
            ((g - b) / d).rem_euclid(6.0)
        } else if max == g {
            (b - r) / d + 2.0
        } else {
            (r - g) / d + 4.0
        };
        (h * 60.0, s)
    };
    h = h.rem_euclid(360.0);
    let s = s.clamp(0.18, 0.42);
    let l = if dark { 0.72 } else { 0.40 };
    let c = (1.0 - (2.0 * l - 1.0f64).abs()) * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = l - c / 2.0;
    let (r1, g1, b1) = match h as u32 {
        0..60 => (c, x, 0.0),
        60..120 => (x, c, 0.0),
        120..180 => (0.0, c, x),
        180..240 => (0.0, x, c),
        240..300 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    (r1 + m, g1 + m, b1 + m)
}

/// The art as an exact `size`×`size` square (center-cropped), so GTK never
/// sizes the card by the image's own (often 640 px) resolution.
fn art_texture(path: &std::path::Path, size: i32) -> Option<gdk::Texture> {
    let pb = Pixbuf::from_file(path).ok()?;
    let side = pb.width().min(pb.height());
    let sq = pb.new_subpixbuf((pb.width() - side) / 2, (pb.height() - side) / 2, side, side);
    let pb = sq.scale_simple(size, size, gtk::gdk_pixbuf::InterpType::Bilinear)?;
    let format = if pb.has_alpha() { gdk::MemoryFormat::R8g8b8a8 } else { gdk::MemoryFormat::R8g8b8 };
    let tex = gdk::MemoryTexture::new(size, size, format, &pb.read_pixel_bytes(), pb.rowstride() as usize);
    Some(tex.upcast())
}

/// Average color of an image (sampled small).
fn average_color(path: &std::path::Path) -> Option<(f64, f64, f64)> {
    let pb = Pixbuf::from_file_at_scale(path, 24, 24, false).ok()?;
    let bytes = pb.read_pixel_bytes();
    let (n, stride) = (pb.n_channels() as usize, pb.rowstride() as usize);
    let (mut acc, mut count) = ((0.0, 0.0, 0.0), 0.0);
    for y in 0..pb.height() as usize {
        for x in 0..pb.width() as usize {
            let p = &bytes[y * stride + x * n..y * stride + x * n + 3];
            acc.0 += p[0] as f64;
            acc.1 += p[1] as f64;
            acc.2 += p[2] as f64;
            count += 1.0;
        }
    }
    (count > 0.0).then(|| (acc.0 / count / 255.0, acc.1 / count / 255.0, acc.2 / count / 255.0))
}

fn mono(text: &str) -> gtk::Label {
    let l = gtk::Label::new(Some(text));
    l.add_css_class("label-mono");
    l
}

fn label(text: &str, class: &str) -> gtk::Label {
    let l = gtk::Label::new(Some(text));
    l.add_css_class(class);
    l.set_xalign(0.0);
    l
}

fn tinted_tile(glyph: &str) -> gtk::Box {
    let tile = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    tile.add_css_class("icon-tile");
    tile.add_css_class("tinted");
    tile.add_css_class("big");
    tile.set_valign(gtk::Align::Center);
    tile.set_halign(gtk::Align::Start);
    tile.set_homogeneous(true);
    let g = gtk::Label::new(Some(glyph));
    g.add_css_class("icon");
    tile.append(&g);
    tile
}

/// A sparkline: one or more series, newest at the right.
#[derive(Clone, Copy)]
enum Scale {
    Percent,
    /// Auto-scale, but never below this value (so idle noise stays flat).
    AtLeast(f64),
}

struct Line {
    series: Rc<RefCell<Series>>,
    color: fn(&Palette) -> &'static str,
    fill: bool,
}

fn sparkline(theme: Rc<Cell<Theme>>, scale: Scale, lines: Vec<Line>) -> gtk::DrawingArea {
    let da = gtk::DrawingArea::new();
    da.set_content_height(64);
    da.set_hexpand(true);
    da.add_css_class("spark");
    da.set_draw_func(move |_, cr, w, h| {
        let p = theme.get().palette();
        let (w, h) = (w as f64, h as f64);
        let (lr, lg, lb) = rgb(p.line);
        cr.set_source_rgb(lr, lg, lb);
        cr.rectangle(0.0, h - 1.0, w, 1.0);
        let _ = cr.fill();
        let max = match scale {
            Scale::Percent => 100.0,
            Scale::AtLeast(min) => lines.iter().map(|l| l.series.borrow().max()).fold(min, f64::max) * 1.15,
        };
        for line in &lines {
            let s = line.series.borrow();
            if s.0.len() < 2 {
                continue;
            }
            let step = w / (stats::HISTORY - 1) as f64;
            let x0 = w - (s.0.len() - 1) as f64 * step;
            let y = |v: f64| h - 2.0 - (v / max).clamp(0.0, 1.0) * (h - 6.0);
            let (r, g, b) = rgb((line.color)(p));
            cr.move_to(x0, y(s.0[0]));
            for (i, v) in s.0.iter().enumerate().skip(1) {
                cr.line_to(x0 + i as f64 * step, y(*v));
            }
            if line.fill {
                let path = cr.copy_path();
                cr.line_to(w, h - 1.0);
                cr.line_to(x0, h - 1.0);
                cr.close_path();
                cr.set_source_rgba(r, g, b, 0.14);
                let _ = cr.fill();
                if let Ok(path) = path {
                    cr.append_path(&path);
                }
            }
            cr.set_source_rgb(r, g, b);
            cr.set_line_width(1.5);
            cr.set_line_join(gtk::cairo::LineJoin::Round);
            let _ = cr.stroke();
        }
    });
    da
}

/// Card scaffold: header (title in the accent color + side info) and a body.
fn card(title: &str, accent: &str) -> (gtk::Box, gtk::Label, gtk::Box) {
    let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
    root.add_css_class("dash-card");
    root.add_css_class(&format!("accent-{accent}"));
    let head = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    head.add_css_class("card-head");
    let t = mono(title);
    t.add_css_class("card-title");
    t.set_hexpand(true);
    t.set_xalign(0.0);
    let side = mono("");
    side.add_css_class("section-title");
    head.append(&t);
    head.append(&side);
    let body = gtk::Box::new(gtk::Orientation::Vertical, 12);
    body.add_css_class("card-body");
    body.set_vexpand(true);
    root.append(&head);
    root.append(&body);
    (root, side, body)
}

struct Perf {
    side: gtk::Label,
    value: gtk::Label,
    unit: gtk::Label,
    second: gtk::Label,
    foot: gtk::Label,
    spark: Option<gtk::DrawingArea>,
}

fn perf_card(title: &str, accent: &str, glyph: &str) -> (gtk::Box, Perf, gtk::Box) {
    let (root, side, body) = card(title, accent);
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 14);
    row.append(&tinted_tile(glyph));
    let nums = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let main = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let value = label("—", "dash-value");
    let unit = label("", "dash-unit");
    unit.set_valign(gtk::Align::Baseline);
    value.set_valign(gtk::Align::Baseline);
    main.append(&value);
    main.append(&unit);
    let second = label("", "dash-second");
    second.set_visible(false);
    nums.append(&main);
    nums.append(&second);
    nums.set_valign(gtk::Align::Center);
    row.append(&nums);
    body.append(&row);
    let foot = mono("");
    foot.add_css_class("section-title");
    foot.add_css_class("dash-foot");
    foot.set_xalign(0.0);
    foot.set_ellipsize(pango::EllipsizeMode::End);
    (root, Perf { side, value, unit, second, foot, spark: None }, body)
}

pub struct Dashboard {
    window: gtk::Window,
    date: gtk::Label,
    greeting: gtk::Label,
    clock: gtk::Label,
    uptime: gtk::Label,

    np_stack: gtk::Stack,
    np_side: gtk::Label,
    art: gtk::Picture,
    np_title: gtk::Label,
    np_artist: gtk::Label,
    np_album: gtk::Label,
    np_progress: gtk::DrawingArea,
    np_pos: gtk::Label,
    np_len: gtk::Label,
    np_play: gtk::Label,
    np_provider: gtk::CssProvider,
    np_fraction: Rc<Cell<f64>>,
    np_accent: Rc<Cell<(f64, f64, f64)>>,
    np_art_url: RefCell<String>,
    np_art_color: Cell<Option<(f64, f64, f64)>>,
    track: RefCell<Option<Track>>,

    cpu: Perf,
    gpu: Perf,
    mem: Perf,
    mem_meter: Meter,
    net: Perf,

    sampler: RefCell<Sampler>,
    cpu_hist: Rc<RefCell<Series>>,
    gpu_hist: Rc<RefCell<Series>>,
    rx_hist: Rc<RefCell<Series>>,
    tx_hist: Rc<RefCell<Series>>,
    gpu_last: RefCell<Option<Gpu>>,
    gpu_proc: RefCell<Option<gio::Subprocess>>,

    theme: Rc<Cell<Theme>>,
    pos: Cell<(i32, i32)>,
}

impl Dashboard {
    pub fn new(app: &gtk::Application, theme: Theme) -> Rc<Self> {
        let window = gtk::Window::builder()
            .application(app)
            .title("papershell dashboard")
            .decorated(false)
            .resizable(false)
            .build();
        window.add_css_class("papershell");
        window.add_css_class("dashboard");
        let theme = Rc::new(Cell::new(theme));

        let frame = gtk::Box::new(gtk::Orientation::Vertical, 22);
        frame.add_css_class("dash-frame");
        frame.set_size_request(WIDTH, -1);

        // ── Header ──
        let head = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        let left = gtk::Box::new(gtk::Orientation::Vertical, 6);
        left.set_hexpand(true);
        let date = mono("");
        date.add_css_class("section-title");
        date.set_xalign(0.0);
        let greeting = label("", "dash-greeting");
        left.append(&date);
        left.append(&greeting);
        let right = gtk::Box::new(gtk::Orientation::Vertical, 6);
        right.set_valign(gtk::Align::End);
        let clock = mono("");
        clock.add_css_class("dash-clock");
        clock.set_xalign(1.0);
        let uptime = mono("");
        uptime.add_css_class("section-title");
        uptime.set_xalign(1.0);
        right.append(&clock);
        right.append(&uptime);
        head.append(&left);
        head.append(&right);
        frame.append(&head);

        // ── Now playing ──
        let (np_root, np_side, np_body) = card("NOW PLAYING", "np");
        np_root.add_css_class("np-card");
        np_root.set_size_request(NP_WIDTH, -1);
        let np_stack = gtk::Stack::new();
        np_stack.set_transition_type(gtk::StackTransitionType::Crossfade);
        np_stack.set_transition_duration(160);
        np_stack.set_vexpand(true);

        let playing = gtk::Box::new(gtk::Orientation::Horizontal, 20);
        let art = gtk::Picture::new();
        art.set_content_fit(gtk::ContentFit::Cover);
        art.set_size_request(ART, ART);
        art.set_can_shrink(true);
        art.set_valign(gtk::Align::Start);
        art.add_css_class("np-art");
        playing.append(&art);
        let info = gtk::Box::new(gtk::Orientation::Vertical, 4);
        info.set_hexpand(true);
        let np_title = label("", "np-title");
        np_title.set_wrap(true);
        np_title.set_lines(2);
        np_title.set_ellipsize(pango::EllipsizeMode::End);
        np_title.set_max_width_chars(18);
        let np_artist = label("", "np-artist");
        np_artist.set_ellipsize(pango::EllipsizeMode::End);
        let np_album = label("", "np-album");
        np_album.set_ellipsize(pango::EllipsizeMode::End);
        let spacer = gtk::Box::new(gtk::Orientation::Vertical, 0);
        spacer.set_vexpand(true);
        let np_fraction = Rc::new(Cell::new(0.0f64));
        let np_accent = Rc::new(Cell::new(rgb(theme.get().palette().pink)));
        let np_progress = gtk::DrawingArea::new();
        np_progress.set_content_height(8);
        np_progress.set_hexpand(true);
        {
            let (f, acc, th) = (np_fraction.clone(), np_accent.clone(), theme.clone());
            np_progress.set_draw_func(move |_, cr, w, h| {
                let p = th.get().palette();
                let (w, h) = (w as f64, h as f64);
                let y = (h - 2.0) / 2.0;
                let (lr, lg, lb) = rgb(p.line);
                cr.set_source_rgb(lr, lg, lb);
                cr.rectangle(0.0, y, w, 2.0);
                let _ = cr.fill();
                let (r, g, b) = acc.get();
                cr.set_source_rgb(r, g, b);
                cr.rectangle(0.0, y - 1.0, w * f.get().clamp(0.0, 1.0), 4.0);
                let _ = cr.fill();
            });
        }
        let times = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        let np_pos = mono("0:00");
        np_pos.add_css_class("section-title");
        np_pos.set_hexpand(true);
        np_pos.set_xalign(0.0);
        let np_len = mono("0:00");
        np_len.add_css_class("section-title");
        times.append(&np_pos);
        times.append(&np_len);
        let controls = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        controls.set_margin_top(8);
        let mk = |glyph: &str, class: &str| {
            let b = gtk::Button::new();
            let l = gtk::Label::new(Some(glyph));
            l.add_css_class("icon");
            b.set_child(Some(&l));
            b.add_css_class(class);
            b.set_cursor_from_name(Some("pointer"));
            (b, l)
        };
        let (prev, _) = mk(G_PREV, "np-btn");
        let (play, np_play) = mk(G_PLAY, "np-play");
        let (next, _) = mk(G_NEXT, "np-btn");
        controls.append(&prev);
        controls.append(&play);
        controls.append(&next);
        info.append(&np_title);
        info.append(&np_artist);
        info.append(&np_album);
        info.append(&spacer);
        info.append(&np_progress);
        info.append(&times);
        info.append(&controls);
        playing.append(&info);

        let empty = gtk::Box::new(gtk::Orientation::Vertical, 10);
        empty.set_valign(gtk::Align::Center);
        empty.set_halign(gtk::Align::Center);
        let et = tinted_tile(G_MUSIC);
        et.set_halign(gtk::Align::Center);
        let e1 = label("Nothing playing", "np-title");
        e1.set_xalign(0.5);
        let e2 = label("Start something in Spotify or your browser.", "np-album");
        e2.set_xalign(0.5);
        empty.append(&et);
        empty.append(&e1);
        empty.append(&e2);

        np_stack.add_named(&playing, Some("playing"));
        np_stack.add_named(&empty, Some("empty"));
        np_stack.set_visible_child_name("empty");
        np_body.append(&np_stack);

        // ── Performance cards ──
        let (cpu_root, mut cpu, cpu_body) = perf_card("CPU", "blue", G_CPU);
        let (gpu_root, mut gpu, gpu_body) = perf_card("GPU", "green", G_GPU);
        let (mem_root, mem, mem_body) = perf_card("MEMORY", "purple", G_MEM);
        let (net_root, mut net, net_body) = perf_card("NETWORK", "ochre", G_NET);

        let cpu_hist = Rc::new(RefCell::new(Series::default()));
        let gpu_hist = Rc::new(RefCell::new(Series::default()));
        let rx_hist = Rc::new(RefCell::new(Series::default()));
        let tx_hist = Rc::new(RefCell::new(Series::default()));

        let s = sparkline(theme.clone(), Scale::Percent, vec![Line { series: cpu_hist.clone(), color: |p| p.blue, fill: true }]);
        cpu_body.append(&s);
        cpu_body.append(&cpu.foot);
        cpu.spark = Some(s);
        let s = sparkline(theme.clone(), Scale::Percent, vec![Line { series: gpu_hist.clone(), color: |p| p.green, fill: true }]);
        gpu_body.append(&s);
        gpu_body.append(&gpu.foot);
        gpu.spark = Some(s);
        let s = sparkline(
            theme.clone(),
            Scale::AtLeast(256.0 * 1024.0),
            vec![
                Line { series: rx_hist.clone(), color: |p| p.ochre, fill: true },
                Line { series: tx_hist.clone(), color: |p| p.rust, fill: false },
            ],
        );
        net_body.append(&s);
        net_body.append(&net.foot);
        net.spark = Some(s);
        net.second.set_visible(true);

        let mem_meter = Meter::new(24);
        mem_meter.widget.add_css_class("dash-meter");
        mem_meter.widget.set_halign(gtk::Align::Fill);
        let mem_space = gtk::Box::new(gtk::Orientation::Vertical, 0);
        mem_space.set_vexpand(true);
        mem_body.append(&mem_space);
        mem_body.append(&mem_meter.widget);
        mem_body.append(&mem.foot);

        let grid = gtk::Grid::new();
        grid.add_css_class("dash-grid");
        grid.set_column_homogeneous(false);
        grid.attach(&np_root, 0, 0, 1, 2);
        grid.attach(&cpu_root, 1, 0, 1, 1);
        grid.attach(&gpu_root, 2, 0, 1, 1);
        grid.attach(&mem_root, 1, 1, 1, 1);
        grid.attach(&net_root, 2, 1, 1, 1);
        for c in [&cpu_root, &gpu_root, &mem_root, &net_root] {
            c.set_hexpand(true);
        }
        frame.append(&grid);
        window.set_child(Some(&frame));

        let np_provider = gtk::CssProvider::new();
        if let Some(d) = gdk::Display::default() {
            gtk::style_context_add_provider_for_display(&d, &np_provider, gtk::STYLE_PROVIDER_PRIORITY_USER + 1);
        }

        let d = Rc::new(Dashboard {
            window,
            date,
            greeting,
            clock,
            uptime,
            np_stack,
            np_side,
            art,
            np_title,
            np_artist,
            np_album,
            np_progress,
            np_pos,
            np_len,
            np_play,
            np_provider,
            np_fraction,
            np_accent,
            np_art_url: RefCell::default(),
            np_art_color: Cell::new(None),
            track: RefCell::new(None),
            cpu,
            gpu,
            mem,
            mem_meter,
            net,
            sampler: RefCell::new(Sampler::new()),
            cpu_hist,
            gpu_hist,
            rx_hist,
            tx_hist,
            gpu_last: RefCell::new(None),
            gpu_proc: RefCell::new(None),
            theme,
            pos: Cell::new((0, 0)),
        });

        // Media buttons
        for (btn, method) in [(prev, "Previous"), (play, "PlayPause"), (next, "Next")] {
            let weak = Rc::downgrade(&d);
            btn.connect_clicked(move |_| {
                if let Some(d) = weak.upgrade() {
                    d.media(method);
                }
            });
        }

        // Override-redirect + placement before first map.
        let weak = Rc::downgrade(&d);
        d.window.connect_realize(move |w| {
            let (Some(d), Some(id)) = (weak.upgrade(), x11::xid(w)) else { return };
            let (x, y) = d.pos.get();
            if let Err(e) = x11::make_popup(id, x, y) {
                eprintln!("papershell: dashboard setup failed: {e}");
            }
        });

        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(&d);
        keys.connect_key_pressed(move |_, key, _, _| {
            let Some(d) = weak.upgrade() else { return glib::Propagation::Proceed };
            match key {
                gdk::Key::Escape => d.hide(),
                gdk::Key::space => d.media("PlayPause"),
                gdk::Key::Left => d.media("Previous"),
                gdk::Key::Right => d.media("Next"),
                _ => return glib::Propagation::Proceed,
            }
            glib::Propagation::Stop
        });
        d.window.add_controller(keys);
        x11::hold_focus(&d.window);

        // Sample every second, always — so the graphs are full when you open it.
        d.sample();
        let weak = Rc::downgrade(&d);
        glib::timeout_add_seconds_local(1, move || {
            let Some(d) = weak.upgrade() else { return glib::ControlFlow::Break };
            d.sample();
            if d.is_open() {
                d.refresh_media();
            }
            glib::ControlFlow::Continue
        });
        d.update_np_style();
        d
    }

    pub fn is_open(&self) -> bool {
        self.window.is_visible()
    }

    pub fn set_theme(&self, t: Theme) {
        self.theme.set(t);
        self.update_np_style();
        for p in [&self.cpu, &self.gpu, &self.net] {
            if let Some(s) = &p.spark {
                s.queue_draw();
            }
        }
        self.np_progress.queue_draw();
    }

    // ───────────── Open / close ─────────────

    pub fn toggle(self: &Rc<Self>, mon: Rect) {
        if self.is_open() {
            self.hide();
        } else {
            self.show(mon);
        }
    }

    pub fn show(self: &Rc<Self>, mon: Rect) {
        self.update_labels();
        self.refresh_media();
        self.start_gpu();
        let frame = self.window.child().expect("frame");
        let (_, h, _, _) = frame.measure(gtk::Orientation::Vertical, WIDTH);
        let x = mon.x + (mon.w as i32 - WIDTH) / 2;
        let y = mon.y + ((mon.h as i32 - h) / 2).max(crate::bar::BAR_HEIGHT + 12);
        self.pos.set((x, y));
        if let Some(id) = x11::xid(&self.window) {
            let _ = x11::move_xy(id, x, y);
        }
        self.window.present();
        let weak = Rc::downgrade(self);
        for delay in [30u64, 150] {
            let weak = weak.clone();
            glib::timeout_add_local_once(Duration::from_millis(delay), move || {
                let Some(d) = weak.upgrade() else { return };
                if !d.is_open() {
                    return;
                }
                if let Some(id) = x11::xid(&d.window) {
                    let (x, y) = d.pos.get();
                    let _ = x11::move_xy(id, x, y);
                    let _ = x11::focus(id);
                }
            });
        }
    }

    pub fn hide(&self) {
        if !self.is_open() {
            return;
        }
        self.window.set_visible(false);
        self.stop_gpu();
    }

    // ───────────── Data ─────────────

    fn sample(&self) {
        let (cpu, mem, net) = {
            let mut s = self.sampler.borrow_mut();
            (s.cpu(), s.memory(), s.network())
        };
        self.cpu_hist.borrow_mut().push(cpu.usage);
        self.rx_hist.borrow_mut().push(net.rx_rate);
        self.tx_hist.borrow_mut().push(net.tx_rate);
        if !self.is_open() {
            return;
        }
        self.update_labels();

        // CPU
        self.cpu.value.set_text(&format!("{:.0}", cpu.usage));
        self.cpu.unit.set_text("%");
        self.cpu.side.set_text(&format!("{} · {} THREADS", cpu.model.to_uppercase().replace(" 8-CORE", ""), cpu.threads));
        let mut f = Vec::new();
        if let Some(t) = cpu.temp {
            f.push(format!("{t:.0}°C"));
        }
        if let Some(mhz) = cpu.mhz {
            f.push(format!("{:.1} GHZ", mhz / 1000.0));
        }
        f.push(format!("LOAD {:.2}", cpu.load1));
        self.cpu.foot.set_text(&f.join(" · "));

        // Memory
        self.mem.value.set_text(&stats::gib(mem.used));
        self.mem.unit.set_text(&format!("/ {} GB", stats::gib(mem.total)));
        let pct = if mem.total > 0 { mem.used as f64 * 100.0 / mem.total as f64 } else { 0.0 };
        self.mem.side.set_text(&format!("{pct:.0}% USED"));
        self.mem_meter.set(pct.round() as u32);
        self.mem.foot.set_text(&format!(
            "CACHE {} GB · SWAP {} / {} GB",
            stats::gib(mem.cached),
            stats::gib(mem.swap_used),
            stats::gib(mem.swap_total)
        ));

        // Network
        self.net.value.set_text(&format!("↓ {}", stats::bytes(net.rx_rate)));
        self.net.unit.set_text("/s");
        self.net.second.set_text(&format!("↑ {}/s", stats::bytes(net.tx_rate)));
        self.net.side.set_text(&net.iface.to_uppercase());
        self.net.foot.set_text(&format!(
            "SINCE BOOT ↓ {} · ↑ {}",
            stats::bytes(net.rx_total as f64),
            stats::bytes(net.tx_total as f64)
        ));

        for p in [&self.cpu, &self.net] {
            if let Some(s) = &p.spark {
                s.queue_draw();
            }
        }
    }

    fn update_labels(&self) {
        let Ok(now) = glib::DateTime::now_local() else { return };
        self.date.set_text(&now.format("%A %-d %B").map(|s| s.to_uppercase()).unwrap_or_default());
        self.clock.set_text(&now.format("%H:%M").map(|s| s.to_string()).unwrap_or_default());
        let part = match now.hour() {
            5..12 => "Good morning",
            12..18 => "Good afternoon",
            18..23 => "Good evening",
            _ => "Good night",
        };
        let user = std::env::var("USER").unwrap_or_default();
        let mut name = user.chars();
        let name = name.next().map(|c| c.to_uppercase().chain(name).collect::<String>()).unwrap_or_default();
        self.greeting.set_text(&format!("{part}, {name}"));
        let secs = std::fs::read_to_string("/proc/uptime")
            .ok()
            .and_then(|s| s.split_whitespace().next()?.parse::<f64>().ok())
            .unwrap_or(0.0) as u64;
        let up = if secs >= 86400 {
            format!("{}D {}H", secs / 86400, secs / 3600 % 24)
        } else {
            format!("{}H {}M", secs / 3600, secs / 60 % 60)
        };
        self.uptime.set_text(&format!("UP {up}"));
    }

    fn start_gpu(self: &Rc<Self>) {
        if self.gpu_proc.borrow().is_some() {
            return;
        }
        let q = format!("--query-gpu={}", stats::NVIDIA_QUERY);
        let argv = ["nvidia-smi", q.as_str(), "--format=csv,noheader,nounits", "-lms", "1000"];
        let args: Vec<&std::ffi::OsStr> = argv.iter().map(std::ffi::OsStr::new).collect();
        let Ok(p) = gio::Subprocess::newv(&args, gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_SILENCE)
        else {
            self.gpu.foot.set_text("NVIDIA-SMI NOT AVAILABLE");
            return;
        };
        track(&p);
        *self.gpu_proc.borrow_mut() = Some(p.clone());
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let reader = gio::DataInputStream::new(&p.stdout_pipe().expect("piped"));
            while let Ok(Some(line)) = reader.read_line_utf8_future(glib::Priority::DEFAULT).await {
                let Some(d) = weak.upgrade() else { break };
                if let Some(g) = stats::parse_nvidia(&line) {
                    d.show_gpu(&g);
                }
            }
            untrack(&p);
        });
    }

    fn stop_gpu(&self) {
        if let Some(p) = self.gpu_proc.borrow_mut().take() {
            p.force_exit();
            untrack(&p);
        }
    }

    fn show_gpu(&self, g: &Gpu) {
        self.gpu_hist.borrow_mut().push(g.usage);
        self.gpu.value.set_text(&format!("{:.0}", g.usage));
        self.gpu.unit.set_text("%");
        self.gpu.side.set_text(&g.name.to_uppercase());
        self.gpu.foot.set_text(&format!(
            "{:.0}°C · VRAM {:.1} / {:.0} GB · {:.0} W",
            g.temp,
            g.mem_used / 1024.0,
            g.mem_total / 1024.0,
            g.power
        ));
        if let Some(s) = &self.gpu.spark {
            s.queue_draw();
        }
        *self.gpu_last.borrow_mut() = Some(g.clone());
    }

    // ───────────── Now playing ─────────────

    fn media(self: &Rc<Self>, method: &str) {
        if let Some(t) = self.track.borrow().as_ref() {
            media::control(&t.bus, method);
        }
        // Reflect the change quickly instead of waiting for the next tick.
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(Duration::from_millis(250), move || {
            if let Some(d) = weak.upgrade() {
                d.refresh_media();
            }
        });
    }

    fn refresh_media(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let t = media::current().await;
            if let Some(d) = weak.upgrade() {
                d.show_track(t);
            }
        });
    }

    fn show_track(self: &Rc<Self>, t: Option<Track>) {
        let Some(t) = t else {
            self.np_stack.set_visible_child_name("empty");
            self.np_side.set_text("");
            *self.track.borrow_mut() = None;
            return;
        };
        self.np_stack.set_visible_child_name("playing");
        self.np_side.set_text(&format!(
            "{} · {}",
            t.identity.to_uppercase(),
            if t.playing { "PLAYING" } else { "PAUSED" }
        ));
        self.np_title.set_text(&t.title);
        self.np_artist.set_text(&t.artist);
        self.np_album.set_text(&t.album);
        self.np_album.set_visible(!t.album.is_empty() && t.album != t.title);
        self.np_play.set_text(if t.playing { G_PAUSE } else { G_PLAY });
        self.np_pos.set_text(&media::clock(t.position_us));
        self.np_len.set_text(&media::clock(t.length_us));
        self.np_fraction.set(if t.length_us > 0 { t.position_us as f64 / t.length_us as f64 } else { 0.0 });
        self.np_progress.queue_draw();

        if *self.np_art_url.borrow() != t.art_url {
            *self.np_art_url.borrow_mut() = t.art_url.clone();
            self.art.set_paintable(None::<&gdk::Paintable>);
            self.np_art_color.set(None);
            self.update_np_style();
            let weak = Rc::downgrade(self);
            let url = t.art_url.clone();
            media::fetch_art(&t.art_url, move |path| {
                let Some(d) = weak.upgrade() else { return };
                if *d.np_art_url.borrow() != url {
                    return;
                }
                d.art.set_paintable(art_texture(&path, ART).as_ref());
                d.np_art_color.set(average_color(&path));
                d.update_np_style();
            });
        }
        *self.track.borrow_mut() = Some(t);
    }

    /// Now-playing accent: softened album-art color, or the theme's pink.
    fn update_np_style(&self) {
        let p = self.theme.get().palette();
        let acc = match self.np_art_color.get() {
            Some(c) => soften(c, p.dark),
            None => rgb(p.pink),
        };
        let tint = mix(acc, rgb(p.bg), if p.dark { 0.82 } else { 0.86 });
        self.np_accent.set(acc);
        let (a, t, bg) = (hex(acc), hex(tint), p.bg);
        self.np_provider.load_from_string(&format!(
            ".np-card .card-title {{ color: {a}; }}\n\
             .np-card .tinted {{ background-color: {t}; }}\n\
             .np-card .tinted .icon {{ color: {a}; }}\n\
             .np-card .np-play {{ background-color: {a}; color: {bg}; border-color: {a}; }}\n\
             .np-card .card-head {{ background-color: {t}; }}\n"
        ));
        self.np_progress.queue_draw();
    }
}

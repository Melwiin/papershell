//! Input → Controller: what a PlayStation 5 controller can be told, next to a
//! drawing of it that shows its light and everything that's pressed.

mod art;
mod live;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use gtk::{gdk, gio, glib, prelude::*};
use papershell_core::config::{Change, Controller as Settings, Trigger};
use papershell_core::controller::rate::{self, Module};
use papershell_core::controller::rainbow::{self, hue};
use papershell_core::controller::{self, Bus, Found, report};
use papershell_core::state::State;

use crate::app::App;
use crate::widgets::{button, choices, field, mono, row, section, segmented, slider, stepper, text, toggle, wide_row};
use art::{Ink, Look};
use live::Live;

/// How long a controller may be gone (it restarts when its rate changes)
/// before the page goes, too.
const GRACE: u32 = 4;

/// Colours to start from.
const SWATCHES: [&str; 10] = [
    "#ffffff", "#ff0000", "#ff5a00", "#ffc800", "#32ff32", "#00ffb4", "#00b4ff", "#2f6bff", "#8c32ff", "#ff32aa",
];

/// What the app knows about the connected controller.
pub struct Model {
    found: RefCell<Option<Found>>,
    missing: Cell<u32>,
}

impl Model {
    pub fn new() -> Self {
        Model { found: RefCell::new(controller::find().into_iter().next()), missing: Cell::new(0) }
    }
    pub fn found(&self) -> Option<Found> {
        self.found.borrow().clone()
    }
}

/// Look for controllers for as long as the window lives.
pub fn watch(app: &Rc<App>, changed: impl Fn(&Rc<App>) + 'static) {
    changed(app);
    let weak = Rc::downgrade(app);
    glib::timeout_add_local(Duration::from_secs(1), move || {
        let Some(app) = weak.upgrade() else { return glib::ControlFlow::Break };
        let m = &app.controller;
        let now = controller::find().into_iter().next();
        if now.is_none() && m.found.borrow().is_some() {
            m.missing.set(m.missing.get() + 1);
            if m.missing.get() < GRACE {
                return glib::ControlFlow::Continue;
            }
        }
        m.missing.set(0);
        if *m.found.borrow() != now {
            *m.found.borrow_mut() = now;
            changed(&app);
        }
        glib::ControlFlow::Continue
    });
}

/// The drawing, and what's being shown on it.
struct Preview {
    area: gtk::DrawingArea,
    look: Rc<Cell<Look>>,
    /// Speed and brightness, while the light is going round.
    rainbow: Rc<Cell<Option<(u32, u32)>>>,
}

impl Preview {
    fn show(&self, s: &Settings, battery: Option<u32>) {
        self.rainbow.set((s.light == "rainbow").then_some((s.rainbow_speed, s.brightness)));
        let mut l = self.look.get();
        l.light = report::light(s, battery);
        l.leds = report::leds(&s.player).unwrap_or(0);
        self.look.set(l);
        self.area.queue_draw();
    }
}

/// Everything the controls need.
struct Ctx {
    app: std::rc::Weak<App>,
    found: Found,
    preview: Preview,
    /// What the controller was last told.
    told: RefCell<Settings>,
}

impl Ctx {
    /// Show it and tell the controller, without saving (while dragging).
    fn try_out(&self, new: &Settings) {
        self.preview.show(new, self.found.battery().map(|b| b.0));
        let old = self.told.replace(new.clone());
        if let (Err(e), Some(a)) = (self.found.apply(new, Some(&old)), self.app.upgrade()) {
            a.complain(&format!("The controller can't be reached: {e}"));
        }
    }

    fn save(&self, changes: &[Change]) {
        let Some(a) = self.app.upgrade() else { return };
        if a.save(changes) {
            self.try_out(&a.store.get().controller);
        }
    }

    fn settings(&self) -> Settings {
        self.app.upgrade().map(|a| a.store.get().controller).unwrap_or_default()
    }
}

pub fn build(app: &Rc<App>) -> Vec<gtk::Box> {
    let Some(found) = app.controller.found() else {
        return vec![section(
            "CONTROLLER",
            &[row("No controller connected", "Plug in a PlayStation 5 controller, or connect it over Bluetooth.", &text("", "set-desc"))],
        )];
    };
    let s = app.store.get().controller;
    let (card, preview) = picture(&found);
    let ctx = Rc::new(Ctx { app: Rc::downgrade(app), found, preview, told: RefCell::new(s.clone()) });
    ctx.preview.show(&s, ctx.found.battery().map(|b| b.0));
    vec![card, polling(app, &ctx), light(&ctx, &s), players(&ctx, &s), feel(&ctx, &s), triggers(&ctx, &s), keep(&ctx, &s)]
}

// ───────────── The drawing ─────────────

fn ink() -> Ink {
    let p = State::load().theme.palette();
    let k = |s: &str| gdk::RGBA::parse(s).unwrap_or(gdk::RGBA::BLACK);
    Ink { text: k(p.text), muted: k(p.muted), bg: k(p.bg) }
}

fn picture(found: &Found) -> (gtk::Box, Preview) {
    let outer = gtk::Box::new(gtk::Orientation::Vertical, 0);
    outer.add_css_class("set-card");
    let look = Rc::new(Cell::new(Look::default()));
    let area = gtk::DrawingArea::new();
    area.add_css_class("pad-art");
    area.set_content_height(430);
    area.set_hexpand(true);
    let l = look.clone();
    area.set_draw_func(move |_, c, w, h| art::draw(c, w as f64, h as f64, &ink(), &l.get()));

    let facts = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    facts.add_css_class("pad-facts");
    facts.set_homogeneous(true);
    let fact = |title: &str, value: &str| {
        let b = gtk::Box::new(gtk::Orientation::Vertical, 5);
        b.add_css_class("pad-fact");
        let t = mono(title);
        t.add_css_class("section-title");
        t.set_xalign(0.0);
        b.append(&t);
        let v = text(value, "set-title");
        b.append(&v);
        facts.append(&b);
        v
    };
    fact("MODEL", found.model.name());
    fact("CONNECTION", if found.bus == Bus::Usb { "USB" } else { "Bluetooth" });
    let battery = fact("BATTERY", "–");
    let measured = fact("MEASURED", "–");
    outer.append(&area);
    outer.append(&facts);

    let show_battery = {
        let found = found.clone();
        move || {
            battery.set_text(&match found.battery() {
                Some((p, true)) if p >= 100 => "Full".into(),
                Some((p, true)) => format!("{p} %, charging"),
                Some((p, false)) => format!("{p} %"),
                None => "–".into(),
            });
        }
    };
    show_battery();

    // Live while it's on screen.
    let live: Rc<RefCell<Option<Live>>> = Rc::default();
    let (f, li) = (found.clone(), live.clone());
    area.connect_map(move |_| *li.borrow_mut() = Some(Live::start(&f)));
    let li = live.clone();
    area.connect_unmap(move |_| *li.borrow_mut() = None);
    let round: Rc<Cell<Option<(u32, u32)>>> = Rc::default();
    let (l, frames, r) = (look.clone(), Cell::new(0u32), round.clone());
    let (phase, last) = (RefCell::new(None::<rainbow::Phase>), Cell::new(0i64));
    area.add_tick_callback(move |a, clock| {
        // About 70 a second are enough.
        let at = clock.frame_time();
        match r.get() {
            Some((speed, brightness)) if at - last.get() >= 14_000 => {
                let period = rainbow::period(speed);
                let by = Duration::from_micros((at - last.replace(at)).max(0) as u64);
                let h = phase.borrow_mut().get_or_insert_with(|| rainbow::Phase::new(period)).advance(by, period);
                let mut look = l.get();
                look.light = Some(report::dimmed(hue(h), brightness));
                l.set(look);
                a.queue_draw();
            }
            Some(_) => {}
            None => *phase.borrow_mut() = None,
        }
        let Some(now) = live.borrow().as_ref().map(Live::now) else { return glib::ControlFlow::Continue };
        let mut look = l.get();
        // The last digit of an idle stick flickers; that's no reason to draw.
        if moved(&look.input, &now.input) {
            look.input = now.input;
            l.set(look);
            a.queue_draw();
        }
        frames.set(frames.get().wrapping_add(1));
        if frames.get() % 60 == 0 {
            measured.set_text(&match now.rate {
                Some((hz, gap)) => format!("{hz:.0} Hz, gap {gap:.1} ms"),
                None => "–".into(),
            });
        }
        if frames.get() % 600 == 0 {
            show_battery();
        }
        glib::ControlFlow::Continue
    });
    (outer, Preview { area, look, rainbow: round })
}

fn moved(a: &report::Input, b: &report::Input) -> bool {
    let far = |p: (f64, f64), q: (f64, f64)| (p.0 - q.0).abs() > 0.006 || (p.1 - q.1).abs() > 0.006;
    a.buttons != b.buttons || a.touch != b.touch || a.l2 != b.l2 || a.r2 != b.r2 || far(a.left, b.left) || far(a.right, b.right)
}

// ───────────── Polling rate ─────────────

fn polling(app: &Rc<App>, ctx: &Rc<Ctx>) -> gtk::Box {
    if ctx.found.bus == Bus::Bluetooth {
        return section(
            "POLLING RATE",
            &[row("Over Bluetooth", "The controller decides here. Connect it by cable to choose the rate.", &text("", "set-desc"))],
        );
    }
    let now = rate::interval(&ctx.found).unwrap_or(6);
    let module = rate::module();
    let label = |hz: u32| if hz >= 1000 { format!("{} KHZ", hz / 1000) } else { format!("{hz} HZ") };
    let steps: Vec<(String, String)> = rate::STEPS.iter().map(|(hz, i)| (i.to_string(), label(*hz))).collect();

    let wanted = Rc::new(Cell::new(now));
    let apply = button("APPLY", "btn-solid", || {});
    apply.set_sensitive(false);
    let (w, ap) = (wanted.clone(), apply.clone());
    let pick = segmented(&steps, &now.to_string(), move |v| {
        w.set(v.parse().unwrap_or(now));
        ap.set_sensitive(w.get() != now);
    });
    let controls = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    controls.append(&pick);
    controls.append(&apply);

    let c = ctx.clone();
    apply.connect_clicked(move |b| {
        let Some(argv) = rate::command(&c.found, wanted.get()) else { return };
        b.set_sensitive(false);
        let (c, wanted) = (c.clone(), wanted.get());
        glib::spawn_future_local(async move {
            let problem = run(&argv).await.err();
            // It restarts with the new rate.
            glib::timeout_future(Duration::from_millis(2500)).await;
            let Some(a) = c.app.upgrade() else { return };
            match problem {
                Some(e) => a.complain(&e),
                None if a.controller.found().as_ref().and_then(rate::interval) != Some(wanted) => {
                    a.complain("The controller didn't take the new rate. Unplug it and plug it in again.");
                }
                None => {}
            }
            a.rebuild();
        });
    });

    let about = "How often the PC asks the controller. 1 kHz is as fast as sticks and buttons get; more only helps the motion sensors. \
                 The controller restarts for a moment, and the rate stays after a reboot.";
    let mut rows = vec![wide_row("Rate", about, &controls)];
    if module == Module::Missing {
        pick.set_sensitive(false);
        rows.push(setup(app));
    }
    section("POLLING RATE", &rows)
}

/// The module that changes the rate isn't there.
fn setup(app: &Rc<App>) -> gtk::Widget {
    let cmd = format!("yay -S {}", rate::PACKAGE);
    let b = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let code = text(&cmd, "set-code");
    code.set_hexpand(true);
    b.append(&code);
    let a = Rc::downgrade(app);
    let c = cmd.clone();
    b.append(&button("COPY", "btn-outline", move || {
        if let Some(a) = a.upgrade() {
            a.window.clipboard().set_text(&c);
        }
    }));
    let a = Rc::downgrade(app);
    b.append(&button("CHECK AGAIN", "btn-outline", move || {
        if let Some(a) = a.upgrade() {
            a.rebuild();
        }
    }));
    wide_row(
        "Needs a kernel module",
        "Linux can't change the rate by itself. The free module usb_oc (from the AUR, not by papershell) can:",
        &b,
    )
}

async fn run(argv: &[String]) -> Result<(), String> {
    let argv: Vec<&std::ffi::OsStr> = argv.iter().map(|s| s.as_ref()).collect();
    let p = gio::Subprocess::newv(&argv, gio::SubprocessFlags::STDERR_PIPE | gio::SubprocessFlags::STDOUT_SILENCE)
        .map_err(|e| e.to_string())?;
    let (_, err) = p.communicate_utf8_future(None).await.map_err(|e| e.to_string())?;
    match (p.is_successful(), p.has_exited().then(|| p.exit_status())) {
        (true, _) => Ok(()),
        (_, Some(126)) => Err("Nothing was changed.".into()),
        (_, Some(127)) => Err("The password wasn't accepted; nothing was changed.".into()),
        _ => Err(err.map(|e| e.trim().to_owned()).filter(|e| !e.is_empty()).unwrap_or("That didn't work.".into())),
    }
}

// ───────────── Light ─────────────

fn light(ctx: &Rc<Ctx>, s: &Settings) -> gtk::Box {
    let c = ctx.clone();
    let mode = segmented(
        &choices(&[("system", "SYSTEM"), ("color", "COLOR"), ("rainbow", "RAINBOW"), ("battery", "BATTERY"), ("off", "OFF")]),
        &s.light,
        move |v| {
            c.save(&[Change::text("controller", "light", v)]);
            if let Some(a) = c.app.upgrade() {
                a.rebuild();
            }
        },
    );
    let mut rows =
        vec![row("Light bar", "System leaves it to games and Steam; what they chose can't be shown. Battery goes from green over orange to red.", &mode)];
    if s.light == "color" {
        rows.push(wide_row("Color", "", &palette(ctx, s)));
    }
    if s.light == "rainbow" {
        let (c, d) = (ctx.clone(), ctx.clone());
        let speed = slider(
            s.rainbow_speed as i64,
            (1, 100),
            |v| format!("{:.1} S", rainbow::period(v as u32)),
            // The drawing follows at once, the controller when it's saved.
            move |v| c.preview.show(&Settings { rainbow_speed: v as u32, ..c.settings() }, None),
            move |v| d.save(&[Change::int("controller", "rainbow_speed", v)]),
        );
        rows.push(wide_row("Speed", "Time for one round through all colors.", &speed));
    }
    if matches!(s.light.as_str(), "color" | "rainbow" | "battery") {
        let c = ctx.clone();
        let b = stepper(s.brightness as i64, (10, 100, 10), " %", move |v| {
            c.save(&[Change::int("controller", "brightness", v)]);
        });
        rows.push(row("Brightness", "", &b));
    }
    section("LIGHT", &rows)
}

fn hue_of((r, g, b): (u8, u8, u8)) -> Option<f64> {
    let (r, g, b) = (r as f64, g as f64, b as f64);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let d = max - min;
    if d < 1.0 {
        return None;
    }
    let h = if max == r {
        ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    Some(h / 6.0)
}

fn hex((r, g, b): (u8, u8, u8)) -> String {
    format!("#{r:02x}{g:02x}{b:02x}")
}

fn palette(ctx: &Rc<Ctx>, s: &Settings) -> gtk::Box {
    let outer = gtk::Box::new(gtk::Orientation::Vertical, 14);
    let current = Rc::new(Cell::new(report::color(&s.color).unwrap_or((47, 107, 255))));

    let swatches = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let strip = gtk::DrawingArea::new();
    strip.set_content_height(30);
    strip.set_hexpand(true);
    strip.set_cursor_from_name(Some("pointer"));
    let k = current.clone();
    strip.set_draw_func(move |_, c, w, h| {
        let g = gtk::cairo::LinearGradient::new(0.0, 0.0, w as f64, 0.0);
        for i in 0..=12 {
            let (r, gr, b) = hue(i as f64 / 12.0 % 1.0);
            g.add_color_stop_rgb(i as f64 / 12.0, r as f64 / 255.0, gr as f64 / 255.0, b as f64 / 255.0);
        }
        let _ = c.set_source(&g);
        c.rectangle(0.0, 0.0, w as f64, h as f64);
        let _ = c.fill();
        if let Some(x) = hue_of(k.get()) {
            let x = (x * w as f64).clamp(4.0, w as f64 - 4.0).round();
            for (color, width) in [(0.07, 8.0), (0.96, 4.0)] {
                c.set_source_rgb(color, color, color);
                c.rectangle(x - width / 2.0, 0.0, width, h as f64);
                let _ = c.fill();
            }
        }
    });

    // Sets everything that shows the colour.
    let (c, k, st) = (ctx.clone(), current.clone(), strip.clone());
    let show = Rc::new(move |rgb: (u8, u8, u8)| {
        k.set(rgb);
        st.queue_draw();
        c.try_out(&Settings { color: hex(rgb), ..c.settings() });
    });
    let c = ctx.clone();
    let keep = Rc::new(move |rgb: (u8, u8, u8)| c.save(&[Change::text("controller", "color", &hex(rgb))]));

    for h in SWATCHES {
        let b = gtk::Button::new();
        b.add_css_class("swatch");
        b.set_cursor_from_name(Some("pointer"));
        b.set_hexpand(true);
        b.update_property(&[gtk::accessible::Property::Label(h)]);
        let rgb = report::color(h).unwrap_or_default();
        let d = gtk::DrawingArea::new();
        d.set_content_height(26);
        d.set_draw_func(move |_, c, w, h| {
            c.set_source_rgb(rgb.0 as f64 / 255.0, rgb.1 as f64 / 255.0, rgb.2 as f64 / 255.0);
            c.rectangle(0.0, 0.0, w as f64, h as f64);
            let _ = c.fill();
        });
        b.set_child(Some(&d));
        let (show, keep, app) = (show.clone(), keep.clone(), ctx.app.clone());
        b.connect_clicked(move |_| {
            show(rgb);
            keep(rgb);
            if let Some(a) = app.upgrade() {
                a.rebuild();
            }
        });
        swatches.append(&b);
    }

    let drag = gtk::GestureDrag::new();
    let at = move |w: &gtk::Widget, x: f64| hue((x / w.width().max(1) as f64).clamp(0.0, 0.9999));
    let sh = show.clone();
    drag.connect_drag_begin(move |g, x, _| {
        if let Some(w) = g.widget() {
            sh(at(&w, x));
        }
    });
    let sh = show.clone();
    drag.connect_drag_update(move |g, dx, _| {
        if let (Some(w), Some((x, _))) = (g.widget(), g.start_point()) {
            sh(at(&w, x + dx));
        }
    });
    let (k, kp, app) = (current.clone(), keep.clone(), ctx.app.clone());
    drag.connect_drag_end(move |_, _, _| {
        kp(k.get());
        if let Some(a) = app.upgrade() {
            a.rebuild();
        }
    });
    strip.add_controller(drag);

    let (sh, kp) = (show.clone(), keep.clone());
    let code = field(&s.color, "#2f6bff", move |v| {
        let v = v.trim();
        let full = if v.starts_with('#') { v.to_lowercase() } else { format!("#{}", v.to_lowercase()) };
        let rgb = report::color(&full).ok_or("Write it as #rrggbb.")?;
        sh(rgb);
        kp(rgb);
        Ok(())
    });
    code.set_hexpand(false);
    code.set_size_request(130, -1);
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    line.append(&strip);
    line.append(&code);
    outer.append(&swatches);
    outer.append(&line);
    outer
}

// ───────────── Player lights, vibration, triggers ─────────────

fn players(ctx: &Rc<Ctx>, s: &Settings) -> gtk::Box {
    let c = ctx.clone();
    let which = segmented(
        &choices(&[("system", "SYSTEM"), ("off", "OFF"), ("1", "1"), ("2", "2"), ("3", "3"), ("4", "4"), ("5", "5")]),
        &s.player,
        move |v| c.save(&[Change::text("controller", "player", v)]),
    );
    let c = ctx.clone();
    let bright = segmented(
        &choices(&[("low", "LOW"), ("medium", "MEDIUM"), ("high", "HIGH")]),
        &s.player_brightness,
        move |v| c.save(&[Change::text("controller", "player_brightness", v)]),
    );
    section(
        "PLAYER LIGHTS",
        &[
            row("Lights under the touchpad", "", &which),
            row("Their brightness", "Takes effect unless they're left to the system.", &bright),
        ],
    )
}

fn feel(ctx: &Rc<Ctx>, s: &Settings) -> gtk::Box {
    let c = ctx.clone();
    let strength = stepper(s.rumble as i64, (1, 8, 1), " / 8", move |v| {
        c.save(&[Change::int("controller", "rumble", v)]);
    });
    let c = ctx.clone();
    let try_it = button("TRY IT", "btn-outline", move || {
        let c = c.clone();
        glib::spawn_future_local(async move {
            let _ = c.found.rumble(200, 120);
            glib::timeout_future(Duration::from_millis(500)).await;
            let _ = c.found.rumble(0, 0);
        });
    });
    let b = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    b.append(&try_it);
    b.append(&strength);
    section("VIBRATION", &[row("Strength", "Also limits the force of the triggers in games.", &b)])
}

fn triggers(ctx: &Rc<Ctx>, s: &Settings) -> gtk::Box {
    let mut rows = Vec::new();
    for (name, key, t) in
        [("Left trigger", "controller.left_trigger", &s.left_trigger), ("Right trigger", "controller.right_trigger", &s.right_trigger)]
    {
        let c = ctx.clone();
        let effect = segmented(
            &choices(&[("off", "OFF"), ("resistance", "RESISTANCE"), ("click", "CLICK"), ("vibration", "VIBRATION")]),
            &t.effect,
            move |v| {
                c.save(&[Change::text(key, "effect", v)]);
                if let Some(a) = c.app.upgrade() {
                    a.rebuild();
                }
            },
        );
        rows.push(row(name, "", &effect));
        if t.on() {
            rows.push(row("Strength and start", "The start is how far you pull before you feel it.", &fine(ctx, key, t)));
        }
    }
    section("ADAPTIVE TRIGGERS", &rows)
}

fn fine(ctx: &Rc<Ctx>, key: &'static str, t: &Trigger) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    let c = ctx.clone();
    b.append(&stepper(t.strength as i64, (1, 8, 1), " / 8", move |v| c.save(&[Change::int(key, "strength", v)])));
    let c = ctx.clone();
    b.append(&stepper(t.start as i64, (0, 8, 1), "", move |v| c.save(&[Change::int(key, "start", v)])));
    b
}

fn keep(ctx: &Rc<Ctx>, s: &Settings) -> gtk::Box {
    let c = ctx.clone();
    let t = toggle(s.keep, move |v| c.save(&[Change::bool("controller", "keep", v)]));
    section(
        "GAMES",
        &[row("Hold on to these settings", "Sets them again every few seconds when Steam or a game changes them.", &t)],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hues_there_and_back() {
        assert_eq!(hue(0.0), (255, 0, 0));
        assert_eq!(hue(1.0 / 3.0), (0, 255, 0));
        assert_eq!(hue(2.0 / 3.0), (0, 0, 255));
        for i in 0..100 {
            let h = i as f64 / 100.0;
            assert!((hue_of(hue(h)).unwrap() - h).abs() < 0.004, "{h}");
        }
        assert_eq!(hue_of((9, 9, 9)), None);
        for s in SWATCHES {
            assert_eq!(hex(report::color(s).unwrap()), s);
        }
    }
}

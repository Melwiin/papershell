//! papershell-greeter — the login screen, for LightDM.
//!
//! Usage:
//!   papershell-greeter             started by LightDM
//!   papershell-greeter --preview   in a window, to look at it (the password is "paper")
//!   papershell-greeter --paint     the splash's last picture on the bare screen (LightDM, before the greeter)
//!   papershell-greeter --check     does it start at all?
//!
//! It begins with the boot splash's last picture and ends by leaving its own on the
//! screen until the desktop is there. Ink or Paper: as the splash.

mod login;
mod paint;
mod proto;
mod scene;
#[cfg(test)]
mod ui_test;
mod view;
mod x;

use std::cell::{Cell, RefCell};
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::{FromRawFd, RawFd};
use std::rc::Rc;
use std::time::Duration;

use gtk::{gdk, gio, glib, prelude::*};
use papershell_core::theme::Theme;

use login::{Login, Mode};
use proto::FromServer;
use scene::Scene;
use view::{Button, Shared, View};

/// As the splash is set up.
fn theme() -> Theme {
    let conf = std::fs::read_to_string("/etc/plymouth/plymouthd.conf").unwrap_or_default();
    let paper = conf.lines().any(|l| l.trim() == "Theme=papershell-paper");
    if paper { Theme::Paper } else { Theme::Ink }
}

/// The boot splash was just on the screen.
fn after_splash() -> bool {
    let words = std::fs::read_to_string("/proc/cmdline").unwrap_or_default();
    let has = |w: &str| words.split_whitespace().any(|x| x == w);
    let up = std::fs::read_to_string("/proc/uptime").unwrap_or_default();
    let up: f64 = up.split('.').next().and_then(|s| s.parse().ok()).unwrap_or(1e9);
    has("splash") && !has("plymouth.enable=0") && up < 90.0
}

/// The user who logged in last (there may be several).
fn memory() -> std::path::PathBuf {
    glib::user_cache_dir().join("papershell-greeter-user")
}

fn env_fd(name: &str) -> Option<RawFd> {
    std::env::var(name).ok()?.parse().ok()
}

pub struct Greeter {
    pub shared: Rc<Shared>,
    pub view: View,
    ticking: Cell<bool>,
    leaving: Cell<bool>,
    /// The welcome is complete.
    on_welcome: RefCell<Box<dyn Fn()>>,
}

impl Greeter {
    pub fn new(login: Login, splash: bool, theme: Theme) -> Rc<Greeter> {
        let shared = Rc::new(Shared {
            login: RefCell::new(login),
            scene: RefCell::new(Scene::new(splash)),
            theme,
            screens: RefCell::default(),
            hover: Cell::new(None),
            caps_lock: Cell::new(false),
        });
        Rc::new(Greeter {
            view: View::new(shared.clone()),
            shared,
            ticking: Cell::new(false),
            leaving: Cell::new(false),
            on_welcome: RefCell::new(Box::new(|| {})),
        })
    }

    /// Something changed: draw, and go on until nothing moves.
    pub fn wake(self: &Rc<Self>) {
        self.view.queue_draw();
        if self.ticking.replace(true) {
            return;
        }
        let last = Cell::new(None);
        let g = self.clone();
        self.view.add_tick_callback(move |v, clock| {
            let now = clock.frame_time();
            let dt = last.replace(Some(now)).map_or(0.0, |t| (now - t) as f32 / 1e6);
            let welcome = view::step(&g.shared, dt);
            v.queue_draw();
            if welcome && !g.leaving.replace(true) {
                // After this picture has been drawn.
                let g = g.clone();
                glib::timeout_add_local_once(Duration::from_millis(40), move || (g.on_welcome.borrow())());
            }
            if view::still(&g.shared) {
                g.ticking.set(false);
                return glib::ControlFlow::Break;
            }
            glib::ControlFlow::Continue
        });
    }

    pub fn hear(self: &Rc<Self>, m: FromServer) {
        self.shared.login.borrow_mut().hear(m);
        if self.shared.login.borrow().mode != Mode::Welcome {
            self.leaving.set(false);
        }
        self.wake();
    }

    pub fn key(self: &Rc<Self>, key: gdk::Key, ctrl: bool) -> bool {
        let mut l = self.shared.login.borrow_mut();
        match key {
            gdk::Key::Return | gdk::Key::KP_Enter => l.submit(),
            gdk::Key::BackSpace if ctrl => l.clear(),
            gdk::Key::BackSpace => l.back(),
            gdk::Key::Escape => l.clear(),
            gdk::Key::u if ctrl => l.clear(),
            gdk::Key::Up | gdk::Key::Left => l.turn(-1),
            gdk::Key::Down | gdk::Key::Right | gdk::Key::Tab => l.turn(1),
            _ => return false,
        }
        drop(l);
        self.wake();
        true
    }

    pub fn text(self: &Rc<Self>, s: &str) {
        self.shared.login.borrow_mut().push(s);
        self.wake();
    }

    /// Keyboard and mouse.
    fn connect(self: &Rc<Self>, window: &gtk::Window) {
        let keys = gtk::EventControllerKey::new();
        // Dead keys and Compose, nothing that could remember words.
        let im = gtk::IMContextSimple::new();
        let g = self.clone();
        im.connect_commit(move |_, s| g.text(s));
        keys.set_im_context(Some(&im));
        let g = self.clone();
        keys.connect_key_pressed(move |c, key, _, mods| {
            g.notice_caps_lock(c.upcast_ref());
            if g.key(key, mods.contains(gdk::ModifierType::CONTROL_MASK)) {
                glib::Propagation::Stop
            } else {
                glib::Propagation::Proceed
            }
        });
        let g = self.clone();
        keys.connect_key_released(move |c, _, _, _| g.notice_caps_lock(c.upcast_ref()));
        window.add_controller(keys);

        let motion = gtk::EventControllerMotion::new();
        let g = self.clone();
        motion.connect_motion(move |_, x, y| {
            let b = g.view.button_at(x, y);
            if g.shared.hover.replace(b) != b {
                g.view.set_cursor_from_name(Some(if b.is_some() { "pointer" } else { "default" }));
                g.view.queue_draw();
            }
        });
        self.view.add_controller(motion);
        let click = gtk::GestureClick::new();
        let g = self.clone();
        click.connect_released(move |_, _, x, y| {
            if let Some(b) = g.view.button_at(x, y) {
                power(b);
            }
        });
        self.view.add_controller(click);
        self.view.set_cursor_from_name(Some("default"));
    }

    fn notice_caps_lock(self: &Rc<Self>, c: &gtk::EventController) {
        let on = c.current_event_device().is_some_and(|d| d.is_caps_locked());
        if self.shared.caps_lock.replace(on) != on {
            self.view.queue_draw();
        }
    }
}

/// Through logind, which allows it to whoever sits at the computer.
fn power(b: Button) {
    if std::env::args().any(|a| a == "--preview") {
        return println!("{b:?}");
    }
    let method = if b == Button::Restart { "Reboot" } else { "PowerOff" };
    let done = |r: Result<glib::Variant, glib::Error>| {
        if let Err(e) = r {
            eprintln!("papershell-greeter: {e}");
        }
    };
    match gio::bus_get_sync(gio::BusType::System, gio::Cancellable::NONE) {
        Ok(bus) => bus.call(
            Some("org.freedesktop.login1"),
            "/org/freedesktop/login1",
            "org.freedesktop.login1.Manager",
            method,
            Some(&(false,).to_variant()),
            None,
            gio::DBusCallFlags::NONE,
            10_000,
            gio::Cancellable::NONE,
            done,
        ),
        Err(e) => eprintln!("papershell-greeter: {e}"),
    }
}

/// The screens, on one big window.
fn screens() -> Vec<gdk::Rectangle> {
    let Some(d) = gdk::Display::default() else { return Vec::new() };
    let all = d.monitors();
    (0..all.n_items()).filter_map(|i| all.item(i).and_downcast::<gdk::Monitor>()).map(|m| m.geometry()).collect()
}

/// Leave this picture on the screen.
fn leave(g: &Greeter, window: &gtk::Window) {
    let (w, h) = (g.view.width(), g.view.height());
    let snap = gtk::Snapshot::new();
    gtk::WidgetPaintable::new(Some(&g.view)).snapshot(&snap, w as f64, h as f64);
    let (Some(node), Some(r)) = (snap.to_node(), window.renderer()) else { return };
    let t = r.render_texture(&node, Some(&gtk::graphene::Rect::new(0.0, 0.0, w as f32, h as f32)));
    let mut bytes = vec![0u8; w as usize * h as usize * 4];
    t.download(&mut bytes, w as usize * 4);
    if let Err(e) = x::leave(w as u32, h as u32, &bytes) {
        eprintln!("papershell-greeter: {e}");
    }
}

/// One message; `None` when LightDM is gone.
fn receive(f: &mut File) -> Option<FromServer> {
    let mut head = [0u8; 8];
    f.read_exact(&mut head).ok()?;
    let (id, n) = proto::header(&head);
    let mut payload = vec![0u8; (n <= 1 << 16).then_some(n)?];
    f.read_exact(&mut payload).ok()?;
    proto::read(id, &payload)
}

thread_local! {
    static RUNNING: RefCell<Option<(Rc<Greeter>, glib::MainLoop)>> = const { RefCell::new(None) };
}

fn heard(m: Option<FromServer>) {
    let Some((g, main)) = RUNNING.with_borrow(|r| r.clone()) else { return };
    match m {
        // It starts: LightDM takes over from here. (Or LightDM is gone.)
        Some(FromServer::Session { result: 0 }) | None => main.quit(),
        Some(m) => g.hear(m),
    }
}

fn run(to: RawFd, from: RawFd) -> Result<(), String> {
    let theme = theme();
    if let Err(e) = x::background(theme.palette().bg) {
        eprintln!("papershell-greeter: {e}");
    }
    gtk::init().map_err(|e| e.to_string())?;
    let main = glib::MainLoop::new(None, false);

    // SAFETY: LightDM opened them for us, and nobody else uses them.
    let (mut to, mut from) = unsafe { (File::from_raw_fd(to), File::from_raw_fd(from)) };
    let users = login::users(&std::fs::read_to_string("/etc/passwd").unwrap_or_default());
    let last = std::fs::read_to_string(memory()).unwrap_or_default();
    let user = users.iter().position(|u| u == last.trim()).unwrap_or(0);
    let login = Login::new(users, user, move |b| {
        if let Err(e) = to.write_all(&b) {
            eprintln!("papershell-greeter: LightDM: {e}");
        }
    });
    let g = Greeter::new(login, after_splash(), theme);

    let (w, h) = x::size().map_err(|e| e.to_string())?;
    let window = gtk::Window::builder().decorated(false).default_width(w).default_height(h).child(&g.view).build();
    window.connect_realize(|w| {
        if let Err(e) = x::whole_screen(w) {
            eprintln!("papershell-greeter: {e}");
        }
    });
    window.connect_map(|w| {
        // GTK may move it on mapping; and without a window manager nobody gives focus.
        for delay in [0, 60, 300] {
            let w = w.clone();
            glib::timeout_add_local_once(Duration::from_millis(delay), move || {
                if let Err(e) = x::focus(&w) {
                    eprintln!("papershell-greeter: {e}");
                }
            });
        }
    });
    *g.shared.screens.borrow_mut() = screens();
    if let Some(d) = gdk::Display::default() {
        let g = g.clone();
        d.monitors().connect_items_changed(move |_, _, _, _| {
            *g.shared.screens.borrow_mut() = screens();
            g.view.queue_draw();
        });
    }
    g.connect(&window);
    {
        let (g2, win) = (Rc::downgrade(&g), window.downgrade());
        *g.on_welcome.borrow_mut() = Box::new(move || {
            let (Some(g), Some(w)) = (g2.upgrade(), win.upgrade()) else { return };
            leave(&g, &w);
            let name = g.shared.login.borrow().name().to_owned();
            let _ = std::fs::create_dir_all(glib::user_cache_dir());
            let _ = std::fs::write(memory(), name);
            g.shared.login.borrow_mut().start();
        });
    }
    RUNNING.set(Some((g.clone(), main.clone())));
    // Waits for messages; they're handled on the main thread, in order.
    std::thread::spawn(move || {
        loop {
            let m = receive(&mut from);
            let over = m.is_none();
            glib::idle_add_once(move || heard(m));
            if over {
                return;
            }
        }
    });
    window.present();
    g.wake();
    main.run();
    Ok(())
}

/// Plays LightDM.
pub fn pretend(g: &Rc<Greeter>, sent: &[u8]) {
    let n = |i: usize| u32::from_be_bytes([sent[i], sent[i + 1], sent[i + 2], sent[i + 3]]);
    let g2 = g.clone();
    let later = move |ms: u64, m: FromServer| {
        let g = g2.clone();
        glib::timeout_add_local_once(Duration::from_millis(ms), move || g.hear(m));
    };
    match n(0) {
        0 => later(50, FromServer::Connected),
        1 => {
            let messages = vec![(proto::Style::Secret, "Password: ".to_owned())];
            later(50, FromServer::Prompt { seq: n(8), messages });
        }
        3 => {
            let right = sent.ends_with(b"paper");
            let seq = g.shared.login.borrow().seq();
            later(1400, FromServer::End { seq, result: if right { 0 } else { 7 } });
        }
        _ => {}
    }
}

/// The messages go out while the login is borrowed; deliver them afterwards.
pub fn pretended(splash: bool, theme: Theme, users: &[&str]) -> Rc<Greeter> {
    let out: Rc<RefCell<Vec<Vec<u8>>>> = Rc::default();
    let o = out.clone();
    let login = Login::new(users.iter().map(|u| u.to_string()).collect(), 0, move |b| o.borrow_mut().push(b));
    let g = Greeter::new(login, splash, theme);
    let g2 = g.clone();
    glib::timeout_add_local(Duration::from_millis(5), move || {
        let all = out.take();
        for m in all {
            pretend(&g2, &m);
        }
        glib::ControlFlow::Continue
    });
    g
}

fn preview() -> Result<(), String> {
    gtk::init().map_err(|e| e.to_string())?;
    let main = glib::MainLoop::new(None, false);
    let g = pretended(true, theme(), &["you"]);
    let window = gtk::Window::builder().title("papershell greeter").default_width(1280).default_height(720).child(&g.view).build();
    g.connect(&window);
    let m = main.clone();
    window.connect_close_request(move |_| {
        m.quit();
        glib::Propagation::Proceed
    });
    window.present();
    g.wake();
    main.run();
    Ok(())
}

fn main() -> std::process::ExitCode {
    // Plain drawing: starts fastest, and nothing here needs the graphics card.
    // SAFETY: no other threads yet.
    unsafe {
        std::env::set_var("GSK_RENDERER", "cairo");
        std::env::set_var("GDK_BACKEND", "x11");
    }
    let arg = std::env::args().nth(1);
    let r = match (arg.as_deref(), env_fd("LIGHTDM_TO_SERVER_FD"), env_fd("LIGHTDM_FROM_SERVER_FD")) {
        (Some("--check"), ..) => {
            println!("papershell-greeter {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        (Some("--paint"), ..) => {
            paint::run(theme(), after_splash());
            Ok(())
        }
        (Some("--preview"), ..) => preview(),
        (_, Some(to), Some(from)) => run(to, from),
        _ => Err("started by LightDM; to look at it: papershell-greeter --preview".into()),
    };
    match r {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("papershell-greeter: {e}");
            std::process::ExitCode::FAILURE
        }
    }
}

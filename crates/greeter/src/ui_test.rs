//! Logs in, with everything drawn, against a made-up LightDM:
//!
//!   cargo test -p papershell-greeter login_screen -- --ignored
//!
//! Shows it for a few seconds, without taking the keyboard. With
//! PAPERSHELL_SHOTS=DIR it leaves pictures there.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk::{gdk, glib, prelude::*};
use papershell_core::theme::Theme;

use crate::login::Mode;
use crate::{Greeter, pretended, x};

fn settle(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        glib::MainContext::default().iteration(false);
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn until(what: &str, done: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(5);
    while !done() {
        assert!(Instant::now() < end, "waiting for: {what}");
        settle(10);
    }
}

fn shot(g: &Greeter, w: &gtk::Window, name: &str) {
    let Some(dir) = std::env::var_os("PAPERSHELL_SHOTS") else { return };
    let snap = gtk::Snapshot::new();
    gtk::WidgetPaintable::new(Some(&g.view)).snapshot(&snap, g.view.width() as f64, g.view.height() as f64);
    let (Some(node), Some(r)) = (snap.to_node(), w.renderer()) else { return };
    r.render_texture(&node, None).save_to_png(std::path::Path::new(&dir).join(format!("{name}.png"))).expect("png");
}

/// What's painted before the login screen is there looks the same, to the pixel.
fn same_as_painted(g: &Greeter, w: &gtk::Window, theme: Theme) {
    let (vw, vh) = (g.view.width(), g.view.height());
    let snap = gtk::Snapshot::new();
    gtk::WidgetPaintable::new(Some(&g.view)).snapshot(&snap, vw as f64, vh as f64);
    let t = w.renderer().unwrap().render_texture(snap.to_node().unwrap(), None);
    let stride = t.width() as usize * 4;
    let mut drawn = vec![0u8; stride * t.height() as usize];
    t.download(&mut drawn, stride);
    let c = crate::paint::card(theme).unwrap();
    let (left, top) = crate::scene::corner(vw, vh);
    let mut off = 0;
    for y in 0..c.h {
        for x in 0..c.w {
            let a = &drawn[((top + y) as usize * stride + (left + x) as usize * 4)..][..3];
            let b = &c.bytes[((y * c.w + x) * 4) as usize..][..3];
            off = off.max(a.iter().zip(b).map(|(a, b)| a.abs_diff(*b)).max().unwrap());
        }
    }
    assert!(off <= 2, "differs by {off}");
}

#[test]
#[ignore = "opens a window"]
fn login_screen() {
    // SAFETY: before anything else runs.
    unsafe { std::env::set_var("GSK_RENDERER", "cairo") };
    gtk::init().expect("display");
    for (theme, tag) in [(Theme::Ink, "ink"), (Theme::Paper, "paper")] {
        let g = pretended(true, theme, &["you", "guest"]);
        let welcomed = Rc::new(Cell::new(0));
        let n = welcomed.clone();
        *g.on_welcome.borrow_mut() = Box::new(move || n.set(n.get() + 1));
        let w = gtk::Window::builder().decorated(false).default_width(1280).default_height(720).child(&g.view).build();
        w.connect_realize(|w| x::whole_screen(w).unwrap());
        w.present();
        g.wake();
        settle(250);
        shot(&g, &w, &format!("{tag}-1-splash"));
        same_as_painted(&g, &w, theme);
        let mode = || g.shared.login.borrow().mode;
        let message = || g.shared.login.borrow().message.clone();
        until("the login", || crate::view::still(&g.shared));
        shot(&g, &w, &format!("{tag}-2-login"));

        // Letters, not keys: dead keys are done by then.
        for c in ["w", "r", "ö", "n", "g"] {
            g.text(c);
        }
        assert!(g.key(gdk::Key::BackSpace, false) && !g.key(gdk::Key::a, false));
        settle(200);
        shot(&g, &w, &format!("{tag}-3-typed"));
        assert!(g.key(gdk::Key::Return, false));
        assert_eq!(mode(), Mode::Checking);
        settle(700);
        shot(&g, &w, &format!("{tag}-4-checking"));
        until("no", || message().is_some());
        assert_eq!((mode(), g.shared.login.borrow().typed.len()), (Mode::Login, 0));
        settle(700);
        shot(&g, &w, &format!("{tag}-5-wrong"));

        g.key(gdk::Key::Down, false);
        assert_eq!(g.shared.login.borrow().name(), "guest");
        assert_eq!(message(), None);
        g.key(gdk::Key::Up, false);

        // The buttons are where they're drawn.
        let mid = g.view.width() as f64 / 2.0;
        let y = g.view.height() as f64 - 56.0;
        assert_eq!(g.view.button_at(mid - 60.0, y), Some(crate::Button::Restart));
        assert_eq!(g.view.button_at(mid + 60.0, y), Some(crate::Button::PowerOff));
        assert_eq!(g.view.button_at(mid, 100.0), None);

        settle(200);
        g.text("paper");
        g.key(gdk::Key::Return, false);
        until("yes", || mode() == Mode::Welcome);
        until("the welcome", || welcomed.get() == 1);
        shot(&g, &w, &format!("{tag}-6-welcome"));
        settle(300);
        assert_eq!(welcomed.get(), 1, "once");
        w.destroy();
    }
}

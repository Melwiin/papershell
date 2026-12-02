//! For tests that click through real widgets.

use std::time::{Duration, Instant};

use gtk::{gdk, glib, prelude::*};
use papershell_core::theme::{self, Theme};

pub fn find<T: IsA<gtk::Widget>>(root: &impl IsA<gtk::Widget>, want: &dyn Fn(&T) -> bool) -> Vec<T> {
    let mut v = Vec::new();
    let mut c = root.as_ref().first_child();
    while let Some(w) = c {
        if w.is_visible() {
            if let Some(x) = w.downcast_ref::<T>().filter(|x| want(x)) {
                v.push(x.clone());
            }
            v.extend(find(&w, want));
        }
        c = w.next_sibling();
    }
    v
}

pub fn texts(w: &impl IsA<gtk::Widget>) -> String {
    find::<gtk::Label>(w, &|_| true).iter().map(|l| l.text().to_string()).collect::<Vec<_>>().join("|")
}

pub fn settle(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        glib::MainContext::default().iteration(false);
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// The stylesheet, and pictures of what it does.
pub struct Look {
    provider: gtk::CssProvider,
}

impl Look {
    pub fn new() -> Self {
        let provider = gtk::CssProvider::new();
        let display = gdk::Display::default().expect("display");
        gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_USER);
        Look { provider }
    }
    pub fn theme(&self, t: Theme) {
        self.provider.load_from_string(&theme::css(theme::CSS_TEMPLATE, t.palette()));
        settle(350);
    }
    /// With PAPERSHELL_SHOTS=DIR.
    pub fn shot(&self, root: &impl IsA<gtk::Widget>, name: &str) {
        let Some(dir) = std::env::var_os("PAPERSHELL_SHOTS") else { return };
        settle(250);
        let win = root.root().and_downcast::<gtk::Window>().expect("window");
        let child = win.child().expect("child");
        let paintable = gtk::WidgetPaintable::new(Some(&child));
        let snap = gtk::Snapshot::new();
        paintable.snapshot(&snap, child.width() as f64, child.height() as f64);
        let node = snap.to_node().expect("node");
        let texture: gdk::Texture = win.renderer().expect("renderer").render_texture(&node, None);
        texture.save_to_png(std::path::Path::new(&dir).join(format!("{name}.png"))).expect("png");
    }
}

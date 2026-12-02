//! QR codes, always dark on light: that's what cameras expect.

use gtk::{gdk, glib, graphene, prelude::*, subclass::prelude::*};
use qrcodegen::{QrCode, QrCodeEcc};

/// The empty border the standard asks for.
const QUIET: i32 = 4;

/// What phones understand as a Wi-Fi network.
pub fn wifi(name: &str, password: Option<&str>, hidden: bool) -> String {
    let escape = |s: &str| {
        let mut out = String::new();
        for c in s.chars() {
            if matches!(c, '\\' | ';' | ',' | ':' | '"') {
                out.push('\\');
            }
            out.push(c);
        }
        out
    };
    let mut s = match password {
        // WPA3 as well: phones work out which.
        Some(p) => format!("WIFI:T:WPA;S:{};P:{};", escape(name), escape(p)),
        None => format!("WIFI:T:nopass;S:{};", escape(name)),
    };
    if hidden {
        s.push_str("H:true;");
    }
    s.push(';');
    s
}

/// Rows of dark (true) and light modules.
pub fn modules(text: &str) -> Option<Vec<Vec<bool>>> {
    let q = QrCode::encode_text(text, QrCodeEcc::Medium).ok()?;
    let n = q.size();
    Some((0..n).map(|y| (0..n).map(|x| q.get_module(x, y)).collect()).collect())
}

glib::wrapper! {
    pub struct Code(ObjectSubclass<imp::Code>) @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Code {
    /// `module`: pixels per square. `None` if the text is too long.
    pub fn new(text: &str, module: i32, label: &str) -> Option<Self> {
        let m = modules(text)?;
        let c: Code = glib::Object::builder()
            .property("accessible-role", gtk::AccessibleRole::Img)
            .property("halign", gtk::Align::Center)
            .property("valign", gtk::Align::Center)
            .build();
        c.update_property(&[gtk::accessible::Property::Label(label)]);
        c.imp().module.set(module);
        *c.imp().modules.borrow_mut() = m;
        Some(c)
    }
}

mod imp {
    use std::cell::{Cell, RefCell};

    use super::*;

    #[derive(Default)]
    pub struct Code {
        pub modules: RefCell<Vec<Vec<bool>>>,
        pub module: Cell<i32>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Code {
        const NAME: &'static str = "PapershellQrCode";
        type Type = super::Code;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for Code {}

    impl WidgetImpl for Code {
        fn measure(&self, _: gtk::Orientation, _: i32) -> (i32, i32, i32, i32) {
            let side = (self.modules.borrow().len() as i32 + 2 * QUIET) * self.module.get();
            (side, side, -1, -1)
        }

        fn snapshot(&self, s: &gtk::Snapshot) {
            let m = self.modules.borrow();
            let size = self.module.get() as f32;
            let side = (m.len() as i32 + 2 * QUIET) as f32 * size;
            let rect = graphene::Rect::new;
            s.append_color(&gdk::RGBA::WHITE, &rect(0.0, 0.0, side, side));
            for (y, row) in m.iter().enumerate() {
                let mut x = 0;
                while x < row.len() {
                    // Runs, so there are no seams.
                    let run = row[x..].iter().take_while(|d| **d).count();
                    if run > 0 {
                        let at = |v: usize| (v as i32 + QUIET) as f32 * size;
                        s.append_color(&gdk::RGBA::BLACK, &rect(at(x), at(y), run as f32 * size, size));
                    }
                    x += run.max(1);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texts() {
        assert_eq!(wifi("Home", Some("a;b"), false), r"WIFI:T:WPA;S:Home;P:a\;b;;");
        assert_eq!(wifi("Cafe", None, true), "WIFI:T:nopass;S:Cafe;H:true;;");
    }

    #[test]
    fn finders() {
        let m = modules("WIFI:T:WPA;S:Home;P:secret;;").unwrap();
        let n = m.len();
        assert!(n >= 21 && m.iter().all(|r| r.len() == n));
        // The three corners are there, the fourth isn't.
        for (y, x) in [(0, 0), (0, n - 7), (n - 7, 0)] {
            assert!((0..7).all(|i| m[y][x + i] && m[y + 6][x + i]) && !m[y + 1][x + 1] && m[y + 3][x + 3]);
        }
        assert!(modules(&"x".repeat(5000)).is_none());
    }
}

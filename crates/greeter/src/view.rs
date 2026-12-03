//! The picture: a background, and the card on every screen. Made of the boot
//! splash's own pictures, at the same places.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk::{gdk, glib, graphene, pango, prelude::*, subclass::prelude::*};
use papershell_core::theme::Theme;

use crate::login::{Login, Mode};
use crate::scene::{self, BODY, BULLET_STEP, BULLETS, CELL_STEP, CELLS, HEAD, HEIGHT, PAD, Scene, WIDTH};

macro_rules! pictures {
    ($($name:ident = $file:literal),+ $(,)?) => {
        pub struct Pictures { $($name: gdk::Texture),+ }
        impl Pictures {
            fn load(theme: Theme) -> Pictures {
                let load = |paper: &'static [u8], ink: &'static [u8]| {
                    let b = if theme == Theme::Ink { ink } else { paper };
                    gdk::Texture::from_bytes(&glib::Bytes::from_static(b)).expect("a picture of our own")
                };
                Pictures { $($name: load(
                    include_bytes!(concat!("../../../plymouth/themes/papershell-paper/", $file, ".png")),
                    include_bytes!(concat!("../../../plymouth/themes/papershell-ink/", $file, ".png")),
                )),+ }
            }
        }
    };
}

pictures! {
    card = "card",
    kanji_boot = "kanji-boot",
    kanji_key = "kanji-key",
    kanji_welcome = "kanji-welcome",
    label_boot = "label-boot",
    label_login = "label-login",
    label_check = "label-check",
    label_welcome = "label-welcome",
    cell = "cell",
    cell_on = "cell-on",
    entry = "entry",
    entry_wrong = "entry-wrong",
    bullet = "bullet",
    restart = "button-restart",
    poweroff = "button-poweroff",
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Restart,
    PowerOff,
}

pub struct Shared {
    pub login: RefCell<Login>,
    pub scene: RefCell<Scene>,
    pub theme: Theme,
    /// The screens; empty: the whole widget is one.
    pub screens: RefCell<Vec<gdk::Rectangle>>,
    pub hover: Cell<Option<Button>>,
    pub caps_lock: Cell<bool>,
}

glib::wrapper! {
    pub struct View(ObjectSubclass<imp::View>) @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

fn color(s: &str) -> gdk::RGBA {
    gdk::RGBA::parse(s).unwrap_or(gdk::RGBA::BLACK)
}

impl View {
    pub fn new(shared: Rc<Shared>) -> View {
        let v: View = glib::Object::builder().property("hexpand", true).property("vexpand", true).build();
        v.imp().pictures.replace(Some(Pictures::load(shared.theme)));
        v.imp().shared.replace(Some(shared));
        v
    }

    fn screens(&self, sh: &Shared) -> Vec<gdk::Rectangle> {
        let all = sh.screens.borrow();
        if all.is_empty() { vec![gdk::Rectangle::new(0, 0, self.width(), self.height())] } else { all.clone() }
    }

    /// Where a button is on a screen.
    fn place(p: &Pictures, b: Button, r: &gdk::Rectangle) -> (i32, i32, i32, i32) {
        let gap = 48;
        let total = p.restart.width() + gap + p.poweroff.width();
        let x = r.x() + (r.width() - total) / 2;
        let y = r.y() + r.height() - 64;
        match b {
            Button::Restart => (x, y, p.restart.width(), p.restart.height()),
            Button::PowerOff => (x + p.restart.width() + gap, y, p.poweroff.width(), p.poweroff.height()),
        }
    }

    pub fn button_at(&self, x: f64, y: f64) -> Option<Button> {
        let (sh, p) = (self.imp().shared.borrow(), self.imp().pictures.borrow());
        let (sh, p) = (sh.as_ref()?, p.as_ref()?);
        let hit = |b: Button, r: &gdk::Rectangle| {
            let (bx, by, w, h) = View::place(p, b, r);
            let m = 14;
            (bx - m..bx + w + m).contains(&(x as i32)) && (by - m..by + h + m).contains(&(y as i32))
        };
        self.screens(sh).iter().find_map(|r| [Button::Restart, Button::PowerOff].into_iter().find(|b| hit(*b, r)))
    }
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct View {
        pub shared: RefCell<Option<Rc<Shared>>>,
        pub pictures: RefCell<Option<Pictures>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for View {
        const NAME: &'static str = "PapershellGreeterView";
        type Type = super::View;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for View {}

    impl WidgetImpl for View {
        fn measure(&self, _: gtk::Orientation, _: i32) -> (i32, i32, i32, i32) {
            (0, 0, -1, -1)
        }

        fn snapshot(&self, s: &gtk::Snapshot) {
            let (sh, p) = (self.shared.borrow(), self.pictures.borrow());
            let (Some(sh), Some(p)) = (sh.as_ref(), p.as_ref()) else { return };
            let w = self.obj();
            let bg = color(sh.theme.palette().bg);
            s.append_color(&bg, &graphene::Rect::new(0.0, 0.0, w.width() as f32, w.height() as f32));
            for r in w.screens(sh) {
                self.card(s, sh, p, &r);
            }
        }
    }

    impl View {
        fn card(&self, s: &gtk::Snapshot, sh: &Shared, p: &Pictures, r: &gdk::Rectangle) {
            let (l, c) = (sh.login.borrow(), sh.scene.borrow());
            let pal = sh.theme.palette();
            let (cx, cy) = scene::corner(r.width(), r.height());
            let (left, top) = (r.x() + cx, r.y() + cy);
            let put = |t: &gdk::Texture, x: i32, y: i32, alpha: f32| {
                if alpha <= 0.0 {
                    return;
                }
                s.push_opacity(alpha.min(1.0) as f64);
                s.append_texture(t, &graphene::Rect::new(x as f32, y as f32, t.width() as f32, t.height() as f32));
                s.pop();
            };
            // (Plymouth cuts fractions off; so does integer division.)
            let centered = |t: &gdk::Texture| left + (WIDTH - t.width()) / 2;
            let in_body = |t: &gdk::Texture| top + (2 * HEAD + BODY - t.height()) / 2;
            let in_head = |t: &gdk::Texture| (left + WIDTH - PAD - t.width(), top + (HEAD - t.height()) / 2);
            let label = |t: &gdk::Texture, alpha: f32| {
                let (x, y) = in_head(t);
                put(t, x, y, alpha);
            };

            put(&p.card, left, top, c.shown);
            let before = (1.0 - c.asking - c.welcome).max(0.0);
            put(&p.kanji_boot, centered(&p.kanji_boot), in_body(&p.kanji_boot), c.shown * before);
            label(&p.label_boot, c.shown * before);
            put(&p.kanji_key, centered(&p.kanji_key), top + HEAD + 38, c.shown * c.asking);
            label(&p.label_login, c.shown * c.asking * (1.0 - c.checking));
            label(&p.label_check, c.shown * c.asking * c.checking);
            put(&p.kanji_welcome, centered(&p.kanji_welcome), in_body(&p.kanji_welcome), c.shown * c.welcome);
            label(&p.label_welcome, c.shown * c.welcome);

            // The field.
            let (bx, by) = (centered(&p.entry), top + HEAD + BODY - p.entry.height() - 32);
            put(&p.entry, bx, by, c.shown * c.asking);
            put(&p.entry_wrong, bx, by, c.shown * c.asking * c.wrong);
            let middle = by + (p.entry.height() - p.bullet.height()) / 2;
            if l.visible {
                let shown: String = l.typed.chars().rev().take(30).collect::<Vec<_>>().into_iter().rev().collect();
                self.line(s, &shown, left + WIDTH / 2, by + 10, &color(pal.text), c.shown * c.asking);
            } else {
                let n = l.typed.chars().count().min(BULLETS) as i32;
                let from = left + WIDTH / 2 - (n * BULLET_STEP - 5) / 2;
                for i in 0..n {
                    put(&p.bullet, from + i * BULLET_STEP, middle, c.shown * c.asking);
                }
            }

            let y = top + HEAD + BODY + (HEIGHT - HEAD - BODY - p.cell.height()) / 2;
            for i in 0..CELLS {
                let x = left + PAD + i as i32 * CELL_STEP;
                put(&p.cell, x, y, c.shown);
                put(&p.cell_on, x, y, c.shown * c.cells[i]);
            }

            // Below the card, where the splash puts its words.
            let words = c.shown * c.asking;
            let who = match &l.question {
                Some(q) => format!("{q} ({})", l.name()),
                None if l.users.len() > 1 => format!("‹  {}  ›", l.name()),
                None => l.name().to_owned(),
            };
            let x = left + WIDTH / 2;
            self.line(s, &who, x, top + HEIGHT + 22, &color(pal.muted), words);
            match &l.message {
                Some(m) => self.line(s, m, x, top + HEIGHT + 50, &color(if l.wrong { pal.red } else { pal.muted }), words),
                None if sh.caps_lock.get() => self.line(s, "Caps Lock is on.", x, top + HEIGHT + 50, &color(pal.muted), words),
                None => {}
            }

            for (b, t) in [(Button::Restart, &p.restart), (Button::PowerOff, &p.poweroff)] {
                let (x, y, _, _) = super::View::place(p, b, r);
                let lit = if sh.hover.get() == Some(b) { 1.0 } else { 0.6 };
                put(t, x, y, words * lit);
            }
        }

        fn line(&self, s: &gtk::Snapshot, text: &str, middle: i32, y: i32, color: &gdk::RGBA, alpha: f32) {
            if alpha <= 0.0 || text.is_empty() {
                return;
            }
            let layout = self.obj().create_pango_layout(Some(text));
            layout.set_font_description(Some(&pango::FontDescription::from_string("Sans 11")));
            let (w, _) = layout.pixel_size();
            s.save();
            s.push_opacity(alpha as f64);
            s.translate(&graphene::Point::new((middle - w / 2) as f32, y as f32));
            s.append_layout(&layout, color);
            s.pop();
            s.restore();
        }
    }
}

/// Is there something to animate?
pub fn still(sh: &Shared) -> bool {
    let l = sh.login.borrow();
    sh.scene.borrow().still(l.mode, l.wrong)
}

pub fn step(sh: &Shared, dt: f32) -> bool {
    let (mode, wrong) = {
        let l = sh.login.borrow();
        (l.mode, l.wrong)
    };
    sh.scene.borrow_mut().step(dt, mode, wrong);
    mode == Mode::Welcome && sh.scene.borrow().done()
}

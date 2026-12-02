//! One bar per monitor. Layout mirrors Skyward's header:
//!   [ 🔔 ] [ 一 二 三 ] ─────── [ network ] [ bluetooth ] [ VOL ▮▮▮▯▯ 40 ] [ LIGHT | DARK ] [ TUE 01 DEC  17:42 ] [ ⏻ ]

use std::cell::RefCell;
use std::rc::Rc;

use gtk::{glib, prelude::*};

use crate::bspwm::Desktop;
use crate::theme::Theme;
use crate::util::run;
use crate::x11::{self, Rect};

pub const BAR_HEIGHT: i32 = 38;

pub struct Bar {
    /// Monitor connector name, e.g. "DP-2" (matches bspwm's monitor name).
    pub monitor: String,
    /// Root x of the monitor's left edge.
    pub x: i32,
    /// Full monitor geometry.
    pub mon: Rect,
    window: gtk::ApplicationWindow,
    workspaces: gtk::Box,
    ws_buttons: RefCell<Vec<(String, gtk::Button)>>,
    light: gtk::Button,
    dark: gtk::Button,
    date: gtk::Label,
    time: gtk::Label,
}

fn set_class(w: &impl IsA<gtk::Widget>, class: &str, on: bool) {
    if on {
        w.add_css_class(class);
    } else {
        w.remove_css_class(class);
    }
}

fn mono_label(text: &str) -> gtk::Label {
    let l = gtk::Label::new(Some(text));
    l.add_css_class("label-mono");
    l
}

impl Bar {
    /// `first` cells go at the very left, `before` cells between the spacer and the theme switch; `after` cells go last.
    pub fn new(
        app: &gtk::Application,
        monitor: &gtk::gdk::Monitor,
        on_theme: Rc<dyn Fn(Theme)>,
        first: Vec<gtk::Widget>,
        before: Vec<gtk::Widget>,
        after: Vec<gtk::Widget>,
    ) -> Rc<Self> {
        let geo = monitor.geometry();
        let rect = Rect { x: geo.x(), y: geo.y(), w: geo.width() as u32, h: BAR_HEIGHT as u32 };
        let name = monitor.connector().map(|s| s.to_string()).unwrap_or_default();

        let window = gtk::ApplicationWindow::builder()
            .application(app)
            .title(format!("papershell bar {name}"))
            .decorated(false)
            .resizable(false)
            .default_width(geo.width())
            .default_height(BAR_HEIGHT)
            .build();
        window.add_css_class("papershell");

        let root = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        root.add_css_class("bar");

        for w in &first {
            root.append(w);
        }

        // Workspaces
        let workspaces = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        workspaces.add_css_class("cell");
        workspaces.add_css_class("workspaces");
        root.append(&workspaces);

        let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        spacer.add_css_class("spacer");
        spacer.set_hexpand(true);
        root.append(&spacer);
        for w in &before {
            root.append(w);
        }

        // Theme segmented control
        let theme_cell = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        theme_cell.add_css_class("cell");
        theme_cell.set_valign(gtk::Align::Fill);
        let seg = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        seg.add_css_class("segmented");
        seg.set_valign(gtk::Align::Center);
        let light = Self::seg_button("LIGHT");
        let dark = Self::seg_button("DARK");
        {
            let f = on_theme.clone();
            light.connect_clicked(move |_| f(Theme::Paper));
            let f = on_theme.clone();
            dark.connect_clicked(move |_| f(Theme::Ink));
        }
        seg.append(&light);
        seg.append(&dark);
        theme_cell.append(&seg);
        root.append(&theme_cell);

        // Clock
        let clock = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        clock.add_css_class("cell");
        let date = mono_label("");
        date.add_css_class("date");
        let time = mono_label("");
        time.add_css_class("time");
        clock.append(&date);
        clock.append(&time);
        root.append(&clock);
        for w in &after {
            root.append(w);
        }

        window.set_child(Some(&root));

        // Become a dock before the window manager ever sees us.
        window.connect_realize(move |w| match x11::xid(w) {
            Some(id) => {
                if let Err(e) = x11::make_top_dock(id, rect) {
                    eprintln!("papershell: dock setup failed: {e}");
                }
            }
            None => eprintln!("papershell: not running on X11; bar placement skipped"),
        });
        // GTK may reposition on map; put it back where it belongs, and sink it
        // below all windows so fullscreen apps cover it.
        let mon_name = name.clone();
        window.connect_map(move |w| {
            let w = w.clone();
            let mon_name = mon_name.clone();
            glib::idle_add_local_once(move || {
                if let Some(id) = x11::xid(&w) {
                    let _ = x11::move_to(id, rect);
                    if let Err(e) = x11::stack_below_clients(id, &mon_name) {
                        eprintln!("papershell: bar restack: {e}");
                    }
                }
            });
        });

        let bar = Rc::new(Bar {
            monitor: name,
            x: rect.x,
            mon: Rect { x: geo.x(), y: geo.y(), w: geo.width() as u32, h: geo.height() as u32 },
            window,
            workspaces,
            ws_buttons: RefCell::new(Vec::new()),
            light,
            dark,
            date,
            time,
        });
        bar.tick();
        bar.window.present();
        bar
    }

    fn seg_button(text: &str) -> gtk::Button {
        let b = gtk::Button::new();
        b.set_child(Some(&mono_label(text)));
        b.add_css_class("seg");
        b.set_cursor_from_name(Some("pointer"));
        b
    }

    pub fn set_theme(&self, theme: Theme) {
        set_class(&self.light, "selected", theme == Theme::Paper);
        set_class(&self.dark, "selected", theme == Theme::Ink);
    }

    pub fn set_workspaces(&self, desktops: &[Desktop]) {
        let mut buttons = self.ws_buttons.borrow_mut();
        let same = buttons.len() == desktops.len()
            && buttons.iter().zip(desktops).all(|((n, _), d)| *n == d.name);
        if !same {
            while let Some(child) = self.workspaces.first_child() {
                self.workspaces.remove(&child);
            }
            buttons.clear();
            for (i, d) in desktops.iter().enumerate() {
                let b = gtk::Button::new();
                let label = gtk::Label::new(Some(&d.name));
                label.add_css_class("ws-label");
                b.set_child(Some(&label));
                b.add_css_class("ws");
                b.set_cursor_from_name(Some("pointer"));
                // Select by position: names like 一 may repeat across monitors.
                let sel = format!("{}:^{}", self.monitor, i + 1);
                b.connect_clicked(move |_| run(&["bspc", "desktop", "-f", &sel]));
                self.workspaces.append(&b);
                buttons.push((d.name.clone(), b));
            }
        }
        for ((_, b), d) in buttons.iter().zip(desktops) {
            set_class(b, "active", d.focused);
            set_class(b, "occupied", d.occupied);
            set_class(b, "urgent", d.urgent);
        }
    }

    /// Update the clock. Cheap; called every second.
    pub fn tick(&self) {
        let Ok(now) = glib::DateTime::now_local() else { return };
        if let Ok(d) = now.format("%a %d %b") {
            self.date.set_text(&d.to_uppercase());
        }
        if let Ok(t) = now.format("%H:%M") {
            self.time.set_text(&t);
        }
    }
}

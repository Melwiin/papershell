//! One notification as a card, for the popups and the hub.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use gtk::gdk_pixbuf::{InterpType, Pixbuf};
use gtk::{gdk, gio, pango, prelude::*};

use super::model::{Notification, Urgency, ago};
use super::server::local_file;
use super::{Center, Closed, now};
use crate::util::home;

pub const WIDTH: i32 = 380;
/// Without the card's padding, and both borders.
const HERO: (i32, i32) = (WIDTH - 40, 150);

fn mono(s: &str, class: &str) -> gtk::Label {
    let l = gtk::Label::new(Some(s));
    l.add_css_class("label-mono");
    l.add_css_class(class);
    l.set_xalign(0.0);
    l
}

/// Cropped to exactly `w`×`h`, so it can't push the card around.
fn cover(pb: &Pixbuf, w: i32, h: i32) -> Option<gdk::Paintable> {
    let scale = (w as f64 / pb.width() as f64).max(h as f64 / pb.height() as f64);
    let (cw, ch) =
        (((w as f64 / scale) as i32).clamp(1, pb.width()), ((h as f64 / scale) as i32).clamp(1, pb.height()));
    let crop = pb.new_subpixbuf((pb.width() - cw) / 2, (pb.height() - ch) / 2, cw, ch);
    let pb = crop.scale_simple(w, h, InterpType::Bilinear)?;
    let f = if pb.has_alpha() { gdk::MemoryFormat::R8g8b8a8 } else { gdk::MemoryFormat::R8g8b8 };
    Some(gdk::MemoryTexture::new(w, h, f, &pb.read_pixel_bytes(), pb.rowstride() as usize).upcast())
}

/// Worth showing large: a wide enough picture, not an avatar.
fn is_hero(pb: &Pixbuf) -> bool {
    pb.width() >= 240 && pb.width() as f64 >= pb.height() as f64 * 1.3
}

/// Looking through every installed app takes a while; remembered per sender.
fn app_icon(n: &Notification) -> Option<gio::Icon> {
    thread_local!(static KNOWN: RefCell<HashMap<[String; 4], gio::Icon>> = RefCell::default());
    let key = [n.icon.clone(), n.image.clone(), n.desktop_entry.clone(), n.app.clone()];
    if let Some(i) = KNOWN.with_borrow(|k| k.get(&key).cloned()) {
        return Some(i);
    }
    let found = find_icon(n)?;
    KNOWN.with_borrow_mut(|k| {
        // Senders with a new picture file every time.
        if k.len() > 200 {
            k.clear();
        }
        k.insert(key, found.clone());
    });
    Some(found)
}

fn find_icon(n: &Notification) -> Option<gio::Icon> {
    if let Some(p) = local_file(&n.icon).or_else(|| local_file(&n.image)) {
        return Some(gio::FileIcon::new(&gio::File::for_path(p)).upcast());
    }
    let theme = gdk::Display::default().map(|d| gtk::IconTheme::for_display(&d))?;
    let named = |s: &str| (!s.is_empty() && !s.contains('/') && theme.has_icon(s)).then(|| gio::ThemedIcon::new(s).upcast());
    let entry = |s: &str| -> Option<gio::Icon> {
        let id = s.trim_end_matches(".desktop");
        if id.is_empty() {
            return None;
        }
        gio::AppInfo::all()
            .into_iter()
            .find(|a| {
                a.id().is_some_and(|i| i.trim_end_matches(".desktop").eq_ignore_ascii_case(id))
                    || a.display_name().eq_ignore_ascii_case(id)
            })
            .and_then(|a| a.icon())
    };
    named(&n.icon)
        .or_else(|| named(&n.image))
        .or_else(|| entry(&n.desktop_entry))
        .or_else(|| entry(&n.app))
        .or_else(|| named(&n.app.to_lowercase()))
}

fn tile(n: &Notification, picture: Option<&Pixbuf>) -> gtk::Box {
    let t = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    t.add_css_class("icon-tile");
    t.add_css_class("note-tile");
    t.set_valign(gtk::Align::Start);
    t.set_homogeneous(true);
    let w: gtk::Widget = if let Some(p) = picture.and_then(|p| cover(p, 40, 40)) {
        t.add_css_class("picture");
        // (A gtk::Picture would grow with the text beside it.)
        let pic = gtk::Image::from_paintable(Some(&p));
        pic.set_pixel_size(40);
        pic.upcast()
    } else if let Some(g) = n.icon.strip_prefix("glyph:") {
        // Ours: a character of the Nerd Font.
        papershell_core::icon::Icon::new(g, 24).upcast()
    } else if let Some(i) = app_icon(n) {
        let img = gtk::Image::from_gicon(&i);
        img.set_pixel_size(24);
        img.upcast()
    } else {
        let l = gtk::Label::new(Some(if n.urgency == Urgency::Critical { "\u{f071}" } else { "\u{f0f3}" }));
        l.add_css_class("icon");
        l.upcast()
    };
    w.set_halign(gtk::Align::Center);
    w.set_valign(gtk::Align::Center);
    t.append(&w);
    t
}

/// The card. `lines`: how much of a long text to show.
pub fn build(center: &Rc<Center>, n: &Notification, lines: i32) -> gtk::Box {
    let card = gtk::Box::new(gtk::Orientation::Vertical, 12);
    card.add_css_class("note");
    match n.urgency {
        Urgency::Critical => card.add_css_class("critical"),
        Urgency::Low => card.add_css_class("low"),
        Urgency::Normal => {}
    }
    let picture = center.picture(n.id);
    let hero = picture.as_ref().filter(|p| is_hero(p));
    let avatar = picture.as_ref().filter(|p| !is_hero(p));

    let top = gtk::Box::new(gtk::Orientation::Horizontal, 14);
    top.append(&tile(n, avatar));
    let col = gtk::Box::new(gtk::Orientation::Vertical, 4);
    col.set_hexpand(true);
    let head = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    let app = mono(&n.app.to_uppercase(), "note-app");
    app.set_ellipsize(pango::EllipsizeMode::End);
    app.set_hexpand(true);
    head.append(&app);
    head.append(&mono(&ago(n.time, now()), "note-time"));
    let x = gtk::Button::new();
    x.add_css_class("note-x");
    x.set_cursor_from_name(Some("pointer"));
    x.set_focusable(false);
    x.update_property(&[gtk::accessible::Property::Label("Dismiss")]);
    let g = gtk::Label::new(Some("\u{f00d}"));
    g.add_css_class("icon");
    x.set_child(Some(&g));
    let (weak, id) = (Rc::downgrade(center), n.id);
    x.connect_clicked(move |_| {
        if let Some(c) = weak.upgrade() {
            c.close(id, Closed::Dismissed);
        }
    });
    head.append(&x);
    col.append(&head);
    if !n.title.is_empty() {
        let l = gtk::Label::new(Some(&n.title));
        l.add_css_class("note-title");
        wrap(&l, 2);
        col.append(&l);
    }
    if !n.body.is_empty() {
        let l = gtk::Label::new(None);
        l.add_css_class("note-body");
        l.set_markup(&n.body);
        wrap(&l, lines);
        let weak = Rc::downgrade(center);
        l.connect_activate_link(move |_, url| {
            if let Some(c) = weak.upgrade() {
                c.open_link(url);
            }
            gtk::glib::Propagation::Stop
        });
        col.append(&l);
    }
    top.append(&col);
    card.append(&top);

    if let Some(p) = hero.and_then(|p| cover(p, HERO.0, HERO.1)) {
        let pic = gtk::Picture::for_paintable(&p);
        pic.add_css_class("note-hero");
        pic.set_size_request(HERO.0, HERO.1);
        pic.set_halign(gtk::Align::Start);
        card.append(&pic);
    }
    if let Some(v) = n.progress {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        let meter = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        meter.set_hexpand(true);
        meter.set_valign(gtk::Align::Center);
        for i in 0..20 {
            let c = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            c.add_css_class("meter-cell");
            c.set_hexpand(true);
            if i * 5 < v {
                c.add_css_class("on");
            }
            meter.append(&c);
        }
        row.append(&meter);
        row.append(&mono(&format!("{v} %"), "note-time"));
        card.append(&row);
    }
    if n.buttons().next().is_some() {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        row.set_homogeneous(true);
        for a in n.buttons().take(4) {
            let b = gtk::Button::new();
            b.add_css_class("btn-outline");
            b.add_css_class("note-action");
            b.set_cursor_from_name(Some("pointer"));
            b.set_focusable(false);
            let l = gtk::Label::new(Some(&a.label));
            l.set_ellipsize(pango::EllipsizeMode::End);
            b.set_child(Some(&l));
            let (weak, n, id) = (Rc::downgrade(center), n.clone(), a.id.clone());
            b.connect_clicked(move |_| {
                if let Some(c) = weak.upgrade() {
                    c.act(&n, &id);
                }
            });
            row.append(&b);
        }
        card.append(&row);
    }

    // Anywhere else: the notification's own action, if it has one.
    if n.default_action().is_some() {
        card.add_css_class("clickable");
        card.set_cursor_from_name(Some("pointer"));
        let click = gtk::GestureClick::new();
        let (weak, n) = (Rc::downgrade(center), n.clone());
        click.connect_released(move |g, _, _, _| {
            if let Some(c) = weak.upgrade() {
                g.set_state(gtk::EventSequenceState::Claimed);
                c.act(&n, "default");
            }
        });
        card.add_controller(click);
    }
    let middle = gtk::GestureClick::new();
    middle.set_button(gdk::BUTTON_MIDDLE);
    let (weak, id) = (Rc::downgrade(center), n.id);
    middle.connect_released(move |_, _, _, _| {
        if let Some(c) = weak.upgrade() {
            c.close(id, Closed::Dismissed);
        }
    });
    card.add_controller(middle);
    card
}

fn wrap(l: &gtk::Label, lines: i32) {
    l.set_xalign(0.0);
    l.set_wrap(true);
    l.set_wrap_mode(pango::WrapMode::WordChar);
    l.set_lines(lines);
    l.set_ellipsize(pango::EllipsizeMode::End);
    l.set_max_width_chars(34);
}

/// "~/x" → a real path (for the command line).
pub fn expand(s: &str) -> String {
    match s.strip_prefix("~/") {
        Some(r) => home().join(r).display().to_string(),
        None => s.to_owned(),
    }
}

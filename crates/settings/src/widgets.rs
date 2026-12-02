//! Building blocks in the Paper/Ink style.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk::{glib, prelude::*};

pub fn mono(text: &str) -> gtk::Label {
    let l = gtk::Label::new(Some(text));
    l.add_css_class("label-mono");
    l
}

pub fn text(text: &str, class: &str) -> gtk::Label {
    let l = gtk::Label::new(Some(text));
    l.add_css_class(class);
    l.set_xalign(0.0);
    l.set_wrap(true);
    l.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    l
}

pub fn button(label: &str, class: &str, on_click: impl Fn() + 'static) -> gtk::Button {
    let b = gtk::Button::new();
    b.add_css_class(class);
    b.set_cursor_from_name(Some("pointer"));
    b.set_valign(gtk::Align::Center);
    b.set_child(Some(&mono(label)));
    b.connect_clicked(move |_| on_click());
    b
}

/// A titled card; rows inside are separated by hairlines.
pub fn section(title: &str, rows: &[gtk::Widget]) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Vertical, 10);
    b.add_css_class("set-section");
    let t = mono(title);
    t.add_css_class("section-title");
    t.set_xalign(0.0);
    b.append(&t);
    let card = gtk::Box::new(gtk::Orientation::Vertical, 0);
    card.add_css_class("set-card");
    for r in rows {
        card.append(r);
    }
    b.append(&card);
    b
}

/// Title and description on the left, the control on the right.
pub fn row(title: &str, desc: &str, control: &impl IsA<gtk::Widget>) -> gtk::Widget {
    let b = gtk::Box::new(gtk::Orientation::Horizontal, 24);
    b.add_css_class("set-row");
    let left = gtk::Box::new(gtk::Orientation::Vertical, 3);
    left.set_hexpand(true);
    left.set_valign(gtk::Align::Center);
    left.append(&text(title, "set-title"));
    if !desc.is_empty() {
        left.append(&text(desc, "set-desc"));
    }
    b.append(&left);
    control.set_valign(gtk::Align::Center);
    b.append(control);
    b.upcast()
}

/// Title and description above a full-width control.
pub fn wide_row(title: &str, desc: &str, control: &impl IsA<gtk::Widget>) -> gtk::Widget {
    let b = gtk::Box::new(gtk::Orientation::Vertical, 12);
    b.add_css_class("set-row");
    let head = gtk::Box::new(gtk::Orientation::Vertical, 3);
    head.append(&text(title, "set-title"));
    if !desc.is_empty() {
        head.append(&text(desc, "set-desc"));
    }
    b.append(&head);
    b.append(control);
    b.upcast()
}

/// One of several choices: `(value, label)`.
pub fn segmented(options: &[(String, String)], selected: &str, on_pick: impl Fn(&str) + 'static) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    b.add_css_class("segmented");
    b.add_css_class("set-segmented");
    let on_pick = Rc::new(on_pick);
    let buttons: Rc<Vec<gtk::Button>> = Rc::new(
        options
            .iter()
            .map(|(_, label)| {
                let s = gtk::Button::new();
                s.add_css_class("seg");
                s.set_cursor_from_name(Some("pointer"));
                s.set_child(Some(&mono(label)));
                s
            })
            .collect(),
    );
    for (i, (value, _)) in options.iter().enumerate() {
        let s = &buttons[i];
        if value == selected {
            s.add_css_class("selected");
        }
        let (all, value, on_pick) = (Rc::downgrade(&buttons), value.clone(), on_pick.clone());
        s.connect_clicked(move |me| {
            if me.has_css_class("selected") {
                return;
            }
            for o in all.upgrade().iter().flat_map(|v| v.iter()) {
                o.remove_css_class("selected");
            }
            me.add_css_class("selected");
            on_pick(&value);
        });
        b.append(s);
    }
    // The buttons hold only weak references to each other; the box keeps them.
    let keep = buttons.clone();
    b.connect_destroy(move |_| {
        let _ = &keep;
    });
    b
}

pub fn choices(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter().map(|(v, l)| (v.to_string(), l.to_string())).collect()
}

pub fn toggle(on: bool, f: impl Fn(bool) + 'static) -> gtk::Box {
    segmented(&choices(&[("on", "ON"), ("off", "OFF")]), if on { "on" } else { "off" }, move |v| f(v == "on"))
}

/// [−] 5 % [+]
pub fn stepper(value: i64, (min, max, step): (i64, i64, i64), unit: &str, f: impl Fn(i64) + 'static) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    b.add_css_class("stepper");
    let now = Rc::new(Cell::new(value));
    let shown = mono("");
    shown.add_css_class("stepper-value");
    let (less, more) = (gtk::Button::new(), gtk::Button::new());
    for (btn, sign) in [(&less, "−"), (&more, "+")] {
        btn.add_css_class("stepper-btn");
        btn.set_cursor_from_name(Some("pointer"));
        btn.set_child(Some(&gtk::Label::new(Some(sign))));
    }
    let unit = unit.to_owned();
    let refresh: Rc<dyn Fn()> = {
        let (now, shown, less, more) = (now.clone(), shown.clone(), less.downgrade(), more.downgrade());
        Rc::new(move || {
            let v = now.get();
            shown.set_text(&format!("{v}{unit}"));
            if let (Some(l), Some(m)) = (less.upgrade(), more.upgrade()) {
                l.set_sensitive(v > min);
                m.set_sensitive(v < max);
            }
        })
    };
    refresh();
    let f = Rc::new(f);
    for (btn, delta) in [(&less, -step), (&more, step)] {
        let (now, refresh, f) = (now.clone(), refresh.clone(), f.clone());
        btn.connect_clicked(move |_| {
            let v = (now.get() + delta).clamp(min, max);
            if v != now.replace(v) {
                refresh();
                f(v);
            }
        });
    }
    b.append(&less);
    b.append(&shown);
    b.append(&more);
    b
}

/// A line with a block to drag. `moved` is called all the time, `done` at rest.
pub fn slider(
    value: i64,
    (min, max): (i64, i64),
    label: impl Fn(i64) -> String + 'static,
    moved: impl Fn(i64) + 'static,
    done: impl Fn(i64) + 'static,
) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Horizontal, 16);
    let scale = gtk::Scale::with_range(gtk::Orientation::Horizontal, min as f64, max as f64, 1.0);
    scale.add_css_class("set-slider");
    scale.set_draw_value(false);
    scale.set_hexpand(true);
    scale.set_cursor_from_name(Some("pointer"));
    scale.set_value(value as f64);
    let shown = mono(&label(value));
    shown.add_css_class("set-slider-value");
    shown.set_xalign(1.0);
    // Saved once it has been still for a moment, however it was moved.
    let last = Rc::new(Cell::new(value));
    let timer: Rc<RefCell<Option<gtk::glib::SourceId>>> = Rc::default();
    let (done, l) = (Rc::new(done), shown.clone());
    scale.connect_value_changed(move |s| {
        let v = s.value().round() as i64;
        if last.replace(v) == v {
            return;
        }
        l.set_text(&label(v));
        moved(v);
        if let Some(t) = timer.take() {
            t.remove();
        }
        let (t, done) = (timer.clone(), done.clone());
        let id = gtk::glib::timeout_add_local_once(std::time::Duration::from_millis(180), move || {
            t.take();
            done(v);
        });
        timer.replace(Some(id));
    });
    b.append(&scale);
    b.append(&shown);
    b
}

/// A text field that calls `commit` on Enter or when you leave it. If `commit`
/// returns an error, the field turns red and the message shows below.
pub fn field(value: &str, placeholder: &str, commit: impl Fn(&str) -> Result<(), String> + 'static) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Vertical, 4);
    let e = gtk::Entry::new();
    e.add_css_class("set-entry");
    e.set_text(value);
    e.set_placeholder_text(Some(placeholder));
    e.set_hexpand(true);
    let err = text("", "set-error");
    err.set_visible(false);
    b.append(&e);
    b.append(&err);
    let last = Rc::new(std::cell::RefCell::new(value.to_owned()));
    let commit = Rc::new(commit);
    let apply: Rc<dyn Fn(&gtk::Entry)> = {
        let err = err.downgrade();
        Rc::new(move |e: &gtk::Entry| {
            let v = e.text().to_string();
            if v == *last.borrow() {
                return;
            }
            let r = commit(&v);
            let Some(err) = err.upgrade() else { return };
            match r {
                Ok(()) => {
                    *last.borrow_mut() = v;
                    e.remove_css_class("bad");
                    err.set_visible(false);
                }
                Err(m) => {
                    e.add_css_class("bad");
                    err.set_text(&m);
                    err.set_visible(true);
                }
            }
        })
    };
    let a = apply.clone();
    e.connect_activate(move |e| a(e));
    let focus = gtk::EventControllerFocus::new();
    let weak = e.downgrade();
    focus.connect_leave(move |_| {
        if let Some(e) = weak.upgrade() {
            apply(&e);
        }
    });
    e.add_controller(focus);
    b
}

pub fn icon_button(glyph: &str, tip: &str, f: impl Fn() + 'static) -> gtk::Button {
    let b = gtk::Button::new();
    b.add_css_class("icon-btn");
    b.set_cursor_from_name(Some("pointer"));
    b.set_valign(gtk::Align::Start);
    b.update_property(&[gtk::accessible::Property::Label(tip)]);
    let l = gtk::Label::new(Some(glyph));
    l.add_css_class("icon");
    b.set_child(Some(&l));
    b.connect_clicked(move |_| f());
    b
}

/// A box that never gets wider than `max`, so lines stay readable when the
/// window is tiled across a whole screen.
pub fn clamp(child: &impl IsA<gtk::Widget>, max: i32) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Vertical, 0);
    b.append(child);
    let layout: clamp::Clamp = glib::Object::new();
    layout.set_max(max);
    b.set_layout_manager(Some(layout));
    b
}

mod clamp {
    use std::cell::Cell;

    use gtk::subclass::prelude::*;
    use gtk::{glib, prelude::*};

    glib::wrapper! {
        pub struct Clamp(ObjectSubclass<Imp>) @extends gtk::LayoutManager;
    }

    impl Clamp {
        pub fn set_max(&self, max: i32) {
            self.imp().max.set(max);
        }
    }

    #[derive(Default)]
    pub struct Imp {
        max: Cell<i32>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Imp {
        const NAME: &'static str = "PapershellClamp";
        type Type = Clamp;
        type ParentType = gtk::LayoutManager;
    }

    impl ObjectImpl for Imp {}

    impl Imp {
        /// Width the child gets when `width` is available.
        fn inner(&self, child: &gtk::Widget, width: i32) -> i32 {
            let min = child.measure(gtk::Orientation::Horizontal, -1).0;
            width.min(self.max.get().max(min))
        }
    }

    impl LayoutManagerImpl for Imp {
        fn request_mode(&self, _: &gtk::Widget) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::HeightForWidth
        }

        fn measure(&self, w: &gtk::Widget, o: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            let Some(c) = w.first_child() else { return (0, 0, -1, -1) };
            let size = if o == gtk::Orientation::Vertical && for_size >= 0 { self.inner(&c, for_size) } else { for_size };
            let (min, nat, _, _) = c.measure(o, size);
            (min, nat, -1, -1)
        }

        fn allocate(&self, w: &gtk::Widget, width: i32, height: i32, _: i32) {
            let Some(c) = w.first_child() else { return };
            let inner = self.inner(&c, width);
            let x = (width - inner) / 2;
            c.size_allocate(&gtk::Allocation::new(x, 0, inner, height), -1);
        }
    }
}

/// One of many choices, in a list that opens on click.
pub fn select(options: &[(String, String)], selected: &str, on_pick: impl Fn(&str) + 'static) -> gtk::MenuButton {
    let b = gtk::MenuButton::new();
    b.add_css_class("select");
    b.set_cursor_from_name(Some("pointer"));
    let face = gtk::Box::new(gtk::Orientation::Horizontal, 16);
    let shown = options.iter().find(|(v, _)| v == selected).map_or("", |(_, l)| l.as_str());
    let l = gtk::Label::new(Some(shown));
    l.set_xalign(0.0);
    l.set_hexpand(true);
    face.append(&l);
    let arrow = gtk::Label::new(Some("\u{f107}"));
    arrow.add_css_class("icon");
    face.append(&arrow);
    b.set_child(Some(&face));

    let list = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let pop = gtk::Popover::new();
    pop.add_css_class("set-pop");
    pop.set_has_arrow(false);
    pop.set_halign(gtk::Align::End);
    let on_pick = Rc::new(on_pick);
    for (value, label) in options {
        let o = gtk::Button::new();
        o.add_css_class("set-option");
        o.set_cursor_from_name(Some("pointer"));
        if value == selected {
            o.add_css_class("selected");
        }
        let l = gtk::Label::new(Some(label));
        l.set_xalign(0.0);
        o.set_child(Some(&l));
        let (pop, value, on_pick) = (pop.downgrade(), value.clone(), on_pick.clone());
        o.connect_clicked(move |_| {
            if let Some(p) = pop.upgrade() {
                p.popdown();
            }
            on_pick(&value);
        });
        list.append(&o);
    }
    let scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_height(true)
        .propagate_natural_width(true)
        .max_content_height(340)
        .child(&list)
        .build();
    pop.set_child(Some(&scroll));
    b.set_popover(Some(&pop));
    b
}

/// Run `f` once the current event is done (so a widget isn't destroyed inside
/// its own signal handler).
pub fn later(f: impl FnOnce() + 'static) {
    glib::idle_add_local_once(f);
}

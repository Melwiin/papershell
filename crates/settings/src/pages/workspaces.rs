use std::rc::Rc;

use gtk::{gdk, prelude::*};
use papershell_core::config::{self, Change, Workspaces};
use papershell_core::workspaces::monitors;

use crate::app::App;
use crate::widgets::{choices, icon_button, mono, row, section, segmented, stepper, text, toggle, wide_row};

/// The number keys only go this far (Super+1 … Super+9).
const KEYS: usize = 9;

/// Labels the current setup uses.
fn needed(cfg: &Workspaces, mons: usize) -> usize {
    if cfg.restart_per_monitor { cfg.per_monitor } else { cfg.per_monitor * mons.max(1) }
}

pub fn build(app: &Rc<App>) -> Vec<gtk::Box> {
    let cfg = app.store.get().workspaces;
    let mons = monitors(&cfg);

    let preview = gtk::Box::new(gtk::Orientation::Vertical, 10);
    for (pos, m) in mons.iter().enumerate() {
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 18);
        let name = mono(m);
        name.add_css_class("set-mon");
        name.set_xalign(0.0);
        line.append(&name);
        for i in 0..cfg.per_monitor {
            let l = gtk::Label::new(Some(&cfg.label(pos, i)));
            l.add_css_class("set-ws");
            line.append(&l);
        }
        preview.append(&line);
    }

    let max = if cfg.restart_per_monitor { KEYS } else { KEYS / mons.len().max(1) }.max(cfg.per_monitor);
    let a = Rc::downgrade(app);
    let count = stepper(cfg.per_monitor as i64, (1, max as i64, 1), "", move |v| {
        if let Some(a) = a.upgrade() {
            a.save(&[Change::int("workspaces", "per_monitor", v)]);
            a.rebuild();
        }
    });
    let a = Rc::downgrade(app);
    let numbering = segmented(
        &choices(&[("continue", "CONTINUE"), ("restart", "RESTART")]),
        if cfg.restart_per_monitor { "restart" } else { "continue" },
        move |v| {
            if let Some(a) = a.upgrade() {
                a.save(&[Change::bool("workspaces", "restart_per_monitor", v == "restart")]);
                a.rebuild();
            }
        },
    );

    let a = Rc::downgrade(app);
    let drag = toggle(app.store.get().windows.drag, move |v| {
        if let Some(a) = a.upgrade() {
            a.save(&[Change::bool("windows", "drag", v)]);
        }
    });

    let mut out = vec![
        section("RESULT", &[wrap(&preview)]),
        section(
            "LAYOUT",
            &[
                row(
                    "Workspaces per monitor",
                    "Super+1 to 9 reach them. With fewer workspaces, windows on removed ones move to a remaining one.",
                    &count,
                ),
                row(
                    "Numbering",
                    "Continue counts on from one monitor to the next. Restart begins again on each.",
                    &numbering,
                ),
                wide_row("Labels", "Any short text works: 一, 1, web, …", &labels(app, &cfg, mons.len())),
            ],
        ),
    ];
    if mons.len() > 1 {
        out.push(order(app, &mons));
    }
    out.push(section(
        "WINDOWS",
        &[row(
            "Drag to rearrange",
            "Super + left drag lifts a tiled window out; let go, it's tiled there. Off: it swaps places with others.",
            &drag,
        )],
    ));
    out
}

fn wrap(w: &gtk::Box) -> gtk::Widget {
    let b = gtk::Box::new(gtk::Orientation::Vertical, 0);
    b.add_css_class("set-row");
    b.append(w);
    b.upcast()
}

fn labels(app: &Rc<App>, cfg: &Workspaces, mons: usize) -> gtk::Box {
    let col = gtk::Box::new(gtk::Orientation::Vertical, 8);
    let flow = gtk::FlowBox::new();
    flow.set_selection_mode(gtk::SelectionMode::None);
    flow.set_max_children_per_line(10);
    flow.set_column_spacing(8);
    flow.set_row_spacing(8);
    flow.set_halign(gtk::Align::Start);
    let err = text("", "set-error");
    err.set_visible(false);

    let n = needed(cfg, mons);
    // Labels beyond the ones in use stay in the file untouched.
    let mut all = cfg.labels.clone();
    for i in all.len()..n {
        all.push((i + 1).to_string());
    }
    let mut entries = Vec::new();
    for l in all.iter().take(n) {
        let e = gtk::Entry::new();
        e.add_css_class("set-entry");
        e.add_css_class("set-label-entry");
        e.set_text(l);
        e.set_max_length(12);
        e.set_width_chars(3);
        e.set_max_width_chars(6);
        EntryExt::set_alignment(&e, 0.5);
        flow.append(&e);
        entries.push(e);
    }
    let entries = Rc::new(entries);
    let commit: Rc<dyn Fn()> = {
        let (a, entries, err) = (Rc::downgrade(app), Rc::downgrade(&entries), err.downgrade());
        Rc::new(move || {
            let (Some(a), Some(entries), Some(err)) = (a.upgrade(), entries.upgrade(), err.upgrade()) else { return };
            let mut new = all.clone();
            for (i, e) in entries.iter().enumerate() {
                new[i] = e.text().trim().to_owned();
                match config::label_problem(&new[i]) {
                    Some(_) => e.add_css_class("bad"),
                    None => e.remove_css_class("bad"),
                }
            }
            if new == a.store.get().workspaces.labels {
                err.set_visible(false);
                return;
            }
            match config::labels_problem(&new[..entries.len()]) {
                Some(p) => {
                    err.set_text(&p);
                    err.set_visible(true);
                }
                None => {
                    err.set_visible(false);
                    if a.save(&[Change::list("workspaces", "labels", &new)]) {
                        a.rebuild();
                    }
                }
            }
        })
    };
    for e in entries.iter() {
        let c = commit.clone();
        e.connect_activate(move |_| c());
        let focus = gtk::EventControllerFocus::new();
        let c = commit.clone();
        focus.connect_leave(move |_| c());
        e.add_controller(focus);
    }
    // Keeps the list alive as long as the fields are.
    let keep = entries.clone();
    flow.connect_destroy(move |_| {
        let _ = &keep;
    });
    col.append(&flow);
    col.append(&err);
    col
}

/// "2560×1440 · left", from GDK.
fn describe(name: &str) -> String {
    let Some(d) = gdk::Display::default() else { return String::new() };
    let list = d.monitors();
    let all: Vec<gdk::Monitor> = (0..list.n_items()).filter_map(|i| list.item(i).and_downcast()).collect();
    let Some(m) = all.iter().find(|m| m.connector().as_deref() == Some(name)) else { return String::new() };
    let g = m.geometry();
    let mut s = format!("{}×{}", g.width(), g.height());
    if all.len() > 1 {
        let x = g.x();
        if all.iter().all(|o| o.geometry().x() >= x) {
            s += " · left";
        } else if all.iter().all(|o| o.geometry().x() <= x) {
            s += " · right";
        }
    }
    s
}

fn order(app: &Rc<App>, mons: &[String]) -> gtk::Box {
    let mut rows = Vec::new();
    for (i, m) in mons.iter().enumerate() {
        let btns = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        for (glyph, tip, j) in [("\u{f062}", "Move up", i.wrapping_sub(1)), ("\u{f063}", "Move down", i + 1)] {
            let (a, list) = (Rc::downgrade(app), mons.to_vec());
            let b = icon_button(glyph, tip, move || {
                let Some(a) = a.upgrade() else { return };
                let mut new = list.clone();
                new.swap(i, j);
                if a.save(&[Change::list("workspaces", "monitors", &new)]) {
                    a.rebuild();
                }
            });
            b.set_sensitive(j < mons.len());
            btns.append(&b);
        }
        rows.push(row(&format!("{}.  {m}", i + 1), &describe(m), &btns));
    }
    section("NUMBERING ORDER", &rows)
}

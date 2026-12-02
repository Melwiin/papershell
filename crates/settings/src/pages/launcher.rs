use std::cell::RefCell;
use std::rc::Rc;

use gtk::prelude::*;
use papershell_core::config::{self, Change, WebSearch};

use crate::app::App;
use crate::widgets::{button, icon_button, later, mono, section, text, wide_row};

pub fn build(app: &Rc<App>) -> Vec<gtk::Box> {
    let cfg = app.store.get().launcher;
    let web = gtk::Box::new(gtk::Orientation::Vertical, 8);
    fill_web(app, &web, Rc::new(RefCell::new(cfg.web)), None);
    let dirs = gtk::Box::new(gtk::Orientation::Vertical, 8);
    fill_dirs(app, &dirs, &cfg.file_ignore);
    vec![
        section(
            "WEB SHORTCUTS",
            &[wide_row(
                "Search the web from the launcher",
                "Type a key and some words, like “g cats”. {} in the address becomes the words. The first one is used when nothing else matches.",
                &web,
            )],
        ),
        section(
            "FILE SEARCH",
            &[wide_row("Folders to skip", "By name, anywhere in your home folder. Hidden folders are always skipped.", &dirs)],
        ),
    ]
}

/// The list is edited as a draft and saved once every row makes sense.
/// `focus`: row whose first field gets the cursor.
fn fill_web(app: &Rc<App>, col: &gtk::Box, draft: Rc<RefCell<Vec<WebSearch>>>, focus: Option<usize>) {
    while let Some(c) = col.first_child() {
        col.remove(&c);
    }
    let err = text("", "set-error");
    err.set_visible(false);

    let save: Rc<dyn Fn()> = {
        let (a, draft, err) = (Rc::downgrade(app), draft.clone(), err.downgrade());
        Rc::new(move || {
            let (Some(a), Some(err)) = (a.upgrade(), err.upgrade()) else { return };
            let list = draft.borrow().clone();
            match config::web_problem(&list) {
                Some(p) => {
                    err.set_text(&format!("Not saved yet: {p}"));
                    err.set_visible(true);
                }
                None => {
                    err.set_visible(false);
                    if list != a.store.get().launcher.web {
                        a.save(&[Change::web(&list)]);
                    }
                }
            }
        })
    };
    // Reorder / add / remove: change the draft, save, show it again.
    let change = {
        let (a, col, draft) = (Rc::downgrade(app), col.downgrade(), draft.clone());
        let save = save.clone();
        Rc::new(move |f: &dyn Fn(&mut Vec<WebSearch>), focus: Option<usize>| {
            f(&mut draft.borrow_mut());
            let incomplete = config::web_problem(&draft.borrow()).is_some();
            save();
            let (a, col, draft) = (a.clone(), col.clone(), draft.clone());
            later(move || {
                if let (Some(a), Some(col)) = (a.upgrade(), col.upgrade()) {
                    fill_web(&a, &col, draft, focus.filter(|_| incomplete));
                }
            });
        })
    };

    let n = draft.borrow().len();
    for i in 0..n {
        let w = draft.borrow()[i].clone();
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        for (part, value, hint, chars) in [(0, &w.key, "key", 4), (1, &w.name, "Name", 9), (2, &w.url, "https://…?q={}", 8)] {
            let e = gtk::Entry::new();
            e.add_css_class("set-entry");
            e.set_text(value);
            e.set_placeholder_text(Some(hint));
            e.set_width_chars(chars);
            if part < 2 {
                e.set_max_width_chars(chars);
            }
            e.set_hexpand(part == 2);
            if part != 1 {
                e.add_css_class("set-entry-mono");
            }
            let d = draft.clone();
            e.connect_changed(move |e| {
                if let Some(w) = d.borrow_mut().get_mut(i) {
                    let t = e.text().trim().to_owned();
                    match part {
                        0 => w.key = t,
                        1 => w.name = t,
                        _ => w.url = t,
                    }
                }
            });
            let s = save.clone();
            e.connect_activate(move |_| s());
            let f = gtk::EventControllerFocus::new();
            let s = save.clone();
            f.connect_leave(move |_| s());
            e.add_controller(f);
            if part == 0 && focus == Some(i) {
                let weak = e.downgrade();
                later(move || {
                    if let Some(e) = weak.upgrade() {
                        e.grab_focus();
                    }
                });
            }
            line.append(&e);
        }
        let c = change.clone();
        let up = icon_button("\u{f062}", "Move up", move || c(&|v| v.swap(i, i - 1), None));
        up.set_sensitive(i > 0);
        line.append(&up);
        let c = change.clone();
        let del = icon_button("\u{f00d}", "Remove", move || {
            c(
                &|v| {
                    v.remove(i);
                },
                None,
            )
        });
        line.append(&del);
        col.append(&line);
    }
    let c = change.clone();
    let add = button("ADD SHORTCUT", "btn-outline", move || {
        c(&|v| v.push(WebSearch { key: String::new(), name: String::new(), url: String::new() }), Some(n))
    });
    add.set_halign(gtk::Align::Start);
    col.append(&err);
    col.append(&add);
    if config::web_problem(&draft.borrow()).is_some() {
        save();
    }
}

fn fill_dirs(app: &Rc<App>, col: &gtk::Box, dirs: &[String]) {
    let flow = gtk::FlowBox::new();
    flow.set_selection_mode(gtk::SelectionMode::None);
    flow.set_max_children_per_line(12);
    flow.set_column_spacing(8);
    flow.set_row_spacing(8);
    flow.set_halign(gtk::Align::Start);
    for (i, d) in dirs.iter().enumerate() {
        let chip = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        chip.add_css_class("chip");
        chip.append(&mono(d));
        let (a, dirs) = (Rc::downgrade(app), dirs.to_vec());
        chip.append(&icon_button("\u{f00d}", &format!("Remove {d}"), move || {
            let Some(a) = a.upgrade() else { return };
            let mut new = dirs.clone();
            new.remove(i);
            if a.save(&[Change::list("launcher", "file_ignore", &new)]) {
                a.rebuild();
            }
        }));
        flow.append(&chip);
    }
    col.append(&flow);

    let add = gtk::Entry::new();
    add.add_css_class("set-entry");
    add.add_css_class("set-entry-mono");
    add.set_placeholder_text(Some("folder name, then Enter"));
    add.set_width_chars(26);
    add.set_halign(gtk::Align::Start);
    let (a, dirs) = (Rc::downgrade(app), dirs.to_vec());
    add.connect_activate(move |e| {
        let Some(a) = a.upgrade() else { return };
        let name = e.text().trim().trim_matches('/').to_owned();
        if name.is_empty() || dirs.contains(&name) {
            return;
        }
        if name.contains('/') {
            a.complain("Just the folder's name, without a path.");
            return;
        }
        let mut new = dirs.clone();
        new.push(name);
        if a.save(&[Change::list("launcher", "file_ignore", &new)]) {
            a.rebuild();
        }
    });
    col.append(&add);
}

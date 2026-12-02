use std::rc::Rc;

use gtk::prelude::*;
use papershell_core::config::Change;

use crate::app::App;
use crate::widgets::{button, choices, row, section, segmented, select, stepper, toggle, wide_row};

pub fn build(app: &Rc<App>) -> Vec<gtk::Box> {
    let cfg = app.store.get().notifications;
    let save = |c: fn(&str) -> Change| {
        let a = Rc::downgrade(app);
        move |v: &str| {
            if let Some(a) = a.upgrade() {
                a.save(&[c(v)]);
            }
        }
    };
    let number = |c: fn(i64) -> Change| {
        let a = Rc::downgrade(app);
        move |v: i64| {
            if let Some(a) = a.upgrade() {
                a.save(&[c(v)]);
            }
        }
    };
    let corner = select(
        &choices(&[
            ("top-right", "TOP RIGHT"),
            ("top-left", "TOP LEFT"),
            ("bottom-right", "BOTTOM RIGHT"),
            ("bottom-left", "BOTTOM LEFT"),
        ]),
        &cfg.position,
        save(|v| Change::text("notifications", "position", v)),
    );
    let monitor = segmented(
        &choices(&[("focused", "FOCUSED"), ("main", "MAIN")]),
        &cfg.monitor,
        save(|v| Change::text("notifications", "monitor", v)),
    );
    let seconds = stepper(
        cfg.seconds as i64,
        (1, 60, 1),
        " s",
        number(|v| Change::int("notifications", "seconds", v)),
    );
    let low = stepper(
        cfg.seconds_low as i64,
        (1, 60, 1),
        " s",
        number(|v| Change::int("notifications", "seconds_low", v)),
    );
    let max = stepper(cfg.max as i64, (1, 10, 1), "", number(|v| Change::int("notifications", "max", v)));
    let a = Rc::downgrade(app);
    let over = toggle(cfg.over_fullscreen, move |v| {
        if let Some(a) = a.upgrade() {
            a.save(&[Change::bool("notifications", "over_fullscreen", v)]);
        }
    });

    let tests = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    for (label, name) in
        [("SIMPLE", "simple"), ("CRITICAL", "critical"), ("PICTURE", "image"), ("PROGRESS", "progress"), ("MANY", "burst")]
    {
        let a = Rc::downgrade(app);
        tests.append(&button(label, "btn-outline", move || {
            if let Some(a) = a.upgrade() {
                a.tell_shell(&["notify", "test", name]);
            }
        }));
    }
    let a = Rc::downgrade(app);
    let clear = button("CLEAR", "btn-outline", move || {
        if let Some(a) = a.upgrade() {
            a.tell_shell(&["notify", "test", "clear"]);
        }
    });

    vec![
        section(
            "POPUPS",
            &[
                row("Corner", "", &corner),
                row("Screen", "The one you're working on, or always the main one.", &monitor),
                row("Time on screen", "Critical ones stay until you dismiss them.", &seconds),
                row("Time for unimportant ones", "", &low),
                row("At once", "More wait until there's room.", &max),
                row("Over fullscreen apps", "Otherwise they wait in the hub. Critical ones always show.", &over),
            ],
        ),
        section(
            "TRY IT",
            &[
                wide_row("Send a test", "The same as “papershell notify test” in a terminal.", &tests),
                row("Remove the tests", "", &clear),
            ],
        ),
    ]
}

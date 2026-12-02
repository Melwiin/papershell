use std::rc::Rc;

use gtk::prelude::*;
use papershell_core::config::{Change, Power};

use crate::app::App;
use crate::widgets::{choices, field, row, section, segmented, toggle};

pub fn build(app: &Rc<App>) -> Vec<gtk::Box> {
    let cfg = app.store.get().power;
    let defaults = Power::default();
    let themed = cfg.lock == "themed";

    let a = Rc::downgrade(app);
    let kind = segmented(
        &choices(&[("themed", "THEMED"), ("custom", "COMMAND")]),
        if themed { "themed" } else { "custom" },
        move |v| {
            if let Some(a) = a.upgrade() {
                let lock = if v == "themed" { "themed" } else { "i3lock" };
                a.save(&[Change::text("power", "lock", lock)]);
                a.rebuild();
            }
        },
    );
    let mut lock = vec![row("Lock screen", "Themed uses i3lock-color in the current Paper or Ink colours.", &kind)];
    if !themed {
        lock.push(row("Lock command", "", &command(app, "lock", &cfg.lock, &defaults.lock)));
    }
    let a = Rc::downgrade(app);
    let first = toggle(cfg.lock_on_suspend, move |v| {
        if let Some(a) = a.upgrade() {
            a.save(&[Change::bool("power", "lock_on_suspend", v)]);
        }
    });
    lock.push(row("Lock before suspending", "", &first));

    let cmds = [
        ("Suspend", "suspend", &cfg.suspend, &defaults.suspend),
        ("Log out", "logout", &cfg.logout, &defaults.logout),
        ("Reboot", "reboot", &cfg.reboot, &defaults.reboot),
        ("Shut down", "shutdown", &cfg.shutdown, &defaults.shutdown),
    ];
    let rows: Vec<_> = cmds.iter().map(|(title, key, v, d)| row(title, "", &command(app, key, v, d))).collect();
    vec![section("LOCK", &lock), section("COMMANDS", &rows)]
}

fn command(app: &Rc<App>, key: &'static str, value: &str, default: &str) -> gtk::Box {
    let a = Rc::downgrade(app);
    let f = field(value, default, move |v| {
        let v = v.trim();
        if v.is_empty() {
            return Err("This can't be empty.".into());
        }
        let a = a.upgrade().ok_or("closed")?;
        a.store.set(&[Change::text("power", key, v)])
    });
    f.set_size_request(260, -1);
    f.set_hexpand(false);
    f
}

use std::rc::Rc;

use papershell_core::config::Change;

use crate::app::App;
use crate::widgets::{row, section, stepper};

pub fn build(app: &Rc<App>) -> Vec<gtk::Box> {
    let cfg = app.store.get().audio;
    let a = Rc::downgrade(app);
    let step = stepper(cfg.step as i64, (1, 20, 1), " %", move |v| {
        if let Some(a) = a.upgrade() {
            a.save(&[Change::int("audio", "step", v)]);
        }
    });
    let a = Rc::downgrade(app);
    let max = stepper(cfg.max_volume as i64, (50, 150, 10), " %", move |v| {
        if let Some(a) = a.upgrade() {
            a.save(&[Change::int("audio", "max_volume", v)]);
        }
    });
    vec![section(
        "VOLUME",
        &[
            row("Scroll step", "How much one scroll tick on the bar changes the volume.", &step),
            row("Highest volume", "Above 100 % the sound is boosted, which can distort.", &max),
        ],
    )]
}

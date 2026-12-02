//! Icons from the Nerd Font, centred on what's actually drawn. As plain text they
//! sit off: the glyphs are wider than the room the font gives them.

use gtk::{glib, graphene, pango, prelude::*, subclass::prelude::*};

glib::wrapper! {
    pub struct Icon(ObjectSubclass<imp::Icon>) @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Icon {
    /// In a box of `size` pixels. Font size and color come from CSS.
    pub fn new(glyph: &str, size: i32) -> Self {
        let i: Icon = glib::Object::builder()
            .property("accessible-role", gtk::AccessibleRole::Presentation)
            .property("halign", gtk::Align::Center)
            .property("valign", gtk::Align::Center)
            .build();
        i.add_css_class("icon");
        i.imp().size.set(size);
        i.set(glyph);
        i
    }

    pub fn set(&self, glyph: &str) {
        if *self.imp().glyph.borrow() != glyph {
            *self.imp().glyph.borrow_mut() = glyph.to_owned();
            self.queue_draw();
        }
    }

    pub fn glyph(&self) -> String {
        self.imp().glyph.borrow().clone()
    }
}

mod imp {
    use std::cell::{Cell, RefCell};

    use super::*;

    #[derive(Default)]
    pub struct Icon {
        pub glyph: RefCell<String>,
        pub size: Cell<i32>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Icon {
        const NAME: &'static str = "PapershellIcon";
        type Type = super::Icon;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for Icon {}

    impl WidgetImpl for Icon {
        fn measure(&self, _: gtk::Orientation, _: i32) -> (i32, i32, i32, i32) {
            (self.size.get(), self.size.get(), -1, -1)
        }

        fn snapshot(&self, s: &gtk::Snapshot) {
            let w = self.obj();
            let layout = w.create_pango_layout(Some(&self.glyph.borrow()));
            let (ink, _) = layout.extents();
            let px = |v: i32| v as f32 / pango::SCALE as f32;
            // Whole pixels, so it stays sharp. Vertically that's where the baseline goes.
            let x = ((w.width() as f32 - px(ink.width())) / 2.0 - px(ink.x())).round();
            let baseline = px(layout.baseline());
            let middle = px(ink.y()) + px(ink.height()) / 2.0 - baseline;
            // Halves go up: the extents count the soft edge below.
            let y = (w.height() as f32 / 2.0 - middle - 0.1).round() - baseline;
            s.translate(&graphene::Point::new(x, y));
            s.append_layout(&layout, &w.color());
        }
    }
}

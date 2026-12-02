use std::path::Path;
use std::rc::Rc;

use gtk::gdk_pixbuf::{InterpType, Pixbuf};
use gtk::{gdk, gio, glib, prelude::*};
use papershell_core::config::Change;
use papershell_core::state::State;
use papershell_core::theme::Theme;
use papershell_core::wallpaper::{self, Entry};
use papershell_core::workspaces::monitors;

use crate::app::App;
use crate::widgets::{choices, field, mono, row, section, segmented, text, toggle, wide_row};

const THUMB: (i32, i32) = (168, 95);

fn id(t: Theme) -> &'static str {
    match t {
        Theme::Paper => "paper",
        Theme::Ink => "ink",
    }
}

pub fn build(app: &Rc<App>) -> Vec<gtk::Box> {
    let cfg = app.store.get();
    let state = State::load();

    let a = Rc::downgrade(app);
    let theme = segmented(&choices(&[("paper", "LIGHT"), ("ink", "DARK")]), id(state.theme), move |v| {
        if let Some(a) = a.upgrade() {
            a.wallpaper_theme.set(None);
            a.tell_shell(&["theme", v]);
        }
    });

    // Which wallpaper is being chosen.
    let mons = monitors(&cfg.workspaces);
    let edit_theme = app.wallpaper_theme.get().unwrap_or(state.theme);
    let edit_mon = app.wallpaper_monitor.borrow().clone().filter(|m| mons.contains(m));
    let pickers = gtk::Box::new(gtk::Orientation::Vertical, 8);
    pickers.set_halign(gtk::Align::Start);
    let a = Rc::downgrade(app);
    pickers.append(&segmented(&choices(&[("paper", "FOR LIGHT"), ("ink", "FOR DARK")]), id(edit_theme), move |v| {
        if let Some(a) = a.upgrade() {
            a.wallpaper_theme.set(Theme::parse(v));
            a.rebuild();
        }
    }));
    if mons.len() > 1 {
        let mut opts = choices(&[("", "ALL SCREENS")]);
        opts.extend(mons.iter().map(|m| (m.clone(), m.clone())));
        let a = Rc::downgrade(app);
        pickers.append(&segmented(&opts, edit_mon.as_deref().unwrap_or(""), move |v| {
            if let Some(a) = a.upgrade() {
                *a.wallpaper_monitor.borrow_mut() = (!v.is_empty()).then(|| v.to_owned());
                a.rebuild();
            }
        }));
    }

    let mut c = pickers.first_child();
    while let Some(w) = c {
        w.set_halign(gtk::Align::Start);
        c = w.next_sibling();
    }

    // Green square = showing on the screens being edited.
    let saved = state.wallpapers.for_theme(edit_theme);
    let shown: Vec<_> = mons
        .iter()
        .filter(|m| edit_mon.as_ref().is_none_or(|e| e == *m))
        .filter_map(|m| saved.get(m).cloned())
        .collect();
    let flow = gtk::FlowBox::new();
    flow.set_selection_mode(gtk::SelectionMode::None);
    flow.set_homogeneous(true);
    flow.set_max_children_per_line(6);
    flow.set_column_spacing(4);
    flow.set_row_spacing(4);
    let dir = wallpaper::expand(&cfg.wallpaper.dir);
    let (weak_app, weak_flow) = (Rc::downgrade(app), flow.downgrade());
    glib::spawn_future_local(async move {
        let d = dir.clone();
        let Ok(entries) = gio::spawn_blocking(move || wallpaper::scan_blocking(&d)).await else { return };
        let (Some(app), Some(flow)) = (weak_app.upgrade(), weak_flow.upgrade()) else { return };
        if entries.is_empty() {
            flow.append(&text(&format!("No pictures in {}", dir.display()), "set-desc"));
        }
        for e in entries {
            flow.append(&thumb(&app, &e, edit_theme, edit_mon.clone(), shown.contains(&e.path)));
        }
    });
    let walls = gtk::Box::new(gtk::Orientation::Vertical, 16);
    walls.append(&pickers);
    walls.append(&flow);

    let a = Rc::downgrade(app);
    let folder = field(&cfg.wallpaper.dir, "~/Pictures", move |v| {
        if !wallpaper::expand(v.trim()).is_dir() {
            return Err("There's no folder there.".into());
        }
        let a = a.upgrade().ok_or("closed")?;
        a.store.set(&[Change::text("wallpaper", "dir", v.trim())])?;
        a.rebuild();
        Ok(())
    });
    folder.set_size_request(260, -1);
    folder.set_hexpand(false);
    let a = Rc::downgrade(app);
    let position = segmented(
        &choices(&[("top", "TOP"), ("center", "CENTER"), ("bottom", "BOTTOM")]),
        &cfg.wallpaper.position,
        move |v| {
            if let Some(a) = a.upgrade() {
                a.save(&[Change::text("wallpaper", "position", v)]);
            }
        },
    );
    let a = Rc::downgrade(app);
    let preview = toggle(cfg.wallpaper.live_preview, move |v| {
        if let Some(a) = a.upgrade() {
            a.save(&[Change::bool("wallpaper", "live_preview", v)]);
        }
    });

    vec![
        section(
            "THEME",
            &[row("Light or dark", "Switches the whole desktop: shell, terminals, window borders and apps.", &theme)],
        ),
        section(
            "WALLPAPER",
            &[wide_row("Picture", "Each theme remembers its own, for every screen.", &walls)],
        ),
        section(
            "PICKER",
            &[
                row("Wallpaper folder", "", &folder),
                row("Picker position", "Where the strip opens on the active screen.", &position),
                row("Live preview", "Show each picture on the desktop while browsing.", &preview),
            ],
        ),
    ]
}

fn thumb(app: &Rc<App>, e: &Entry, theme: Theme, mon: Option<String>, shown: bool) -> gtk::Button {
    let b = gtk::Button::new();
    b.add_css_class("wp-item");
    b.set_cursor_from_name(Some("pointer"));
    b.update_property(&[gtk::accessible::Property::Label(&e.name)]);
    let col = gtk::Box::new(gtk::Orientation::Vertical, 6);
    let over = gtk::Overlay::new();
    let pic = gtk::Picture::new();
    pic.add_css_class("wp-thumb");
    pic.set_size_request(THUMB.0, THUMB.1);
    pic.set_content_fit(gtk::ContentFit::Cover);
    pic.set_paintable(cover(&e.thumb, THUMB.0, THUMB.1).as_ref());
    over.set_child(Some(&pic));
    if shown {
        let dot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        dot.add_css_class("wp-current");
        dot.set_halign(gtk::Align::End);
        dot.set_valign(gtk::Align::Start);
        over.add_overlay(&dot);
    }
    col.append(&over);
    let tag = mono(if e.is_dark() { "DARK" } else { "LIGHT" });
    tag.add_css_class("wp-tag");
    tag.add_css_class(if e.is_dark() { "dark" } else { "light" });
    tag.set_halign(gtk::Align::Start);
    col.append(&tag);
    b.set_child(Some(&col));
    let (a, path) = (Rc::downgrade(app), e.path.clone());
    b.connect_clicked(move |_| {
        let Some(a) = a.upgrade() else { return };
        let path = path.to_string_lossy();
        let mut args = vec!["wallpaper", "set", &path, "--theme", id(theme)];
        if let Some(m) = &mon {
            args.extend(["--monitor", m]);
        }
        a.tell_shell(&args);
    });
    b
}

/// The thumbnail cropped to exactly `w`×`h`, so it can't stretch its cell.
fn cover(path: &Path, w: i32, h: i32) -> Option<gdk::Paintable> {
    let pb = Pixbuf::from_file(path).ok()?;
    let scale = (w as f64 / pb.width() as f64).max(h as f64 / pb.height() as f64);
    let (cw, ch) = (((w as f64 / scale) as i32).clamp(1, pb.width()), ((h as f64 / scale) as i32).clamp(1, pb.height()));
    let crop = pb.new_subpixbuf((pb.width() - cw) / 2, (pb.height() - ch) / 2, cw, ch);
    let pb = crop.scale_simple(w, h, InterpType::Bilinear)?;
    let format = if pb.has_alpha() { gdk::MemoryFormat::R8g8b8a8 } else { gdk::MemoryFormat::R8g8b8 };
    Some(gdk::MemoryTexture::new(w, h, format, &pb.read_pixel_bytes(), pb.rowstride() as usize).upcast())
}

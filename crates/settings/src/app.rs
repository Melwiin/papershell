//! The window: page list on the left, the page on the right.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use gtk::{gdk, gio, glib, prelude::*};
use papershell_core::config::Change;
use papershell_core::icon::Icon;
use papershell_core::state::{self, State};
use papershell_core::{config, hotreload, theme};

use crate::pages::{self, Page};
use crate::store::Store;
use crate::{shell, widgets};

const CSS: &str = include_str!("settings.css");
const CSS_SOURCE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/src/settings.css");
const PAGE_WIDTH: i32 = 780;

pub struct App {
    pub store: Store,
    pub window: gtk::ApplicationWindow,
    provider: gtk::CssProvider,
    page: Cell<Page>,
    nav: RefCell<Vec<(Page, gtk::Button)>>,
    scroller: gtk::ScrolledWindow,
    banner: gtk::Label,
    /// Bumped on every message, so an old timeout doesn't hide a new one.
    banner_gen: Cell<u32>,
    pub shell_running: Cell<bool>,
    status: gtk::Label,
    status_dot: gtk::Box,
    /// Wallpaper page: which theme and monitor are being edited.
    pub wallpaper_theme: Cell<Option<theme::Theme>>,
    pub wallpaper_monitor: RefCell<Option<String>>,
    /// The Displays page's draft.
    pub displays: Rc<pages::displays::Model>,
    pub controller: pages::controller::Model,
    pub network: pages::network::Model,
    pub bluetooth: pages::bluetooth::Model,
    pub storage: pages::storage::Model,
    /// Below the page: unsaved changes, or "keep these changes?".
    bar: gtk::Box,
    /// What the bar shows, so it's only rebuilt when that changes.
    bar_shows: RefCell<String>,
    watchers: RefCell<Vec<gio::FileMonitor>>,
}

thread_local! {
    /// The one window's state; the shell watcher's callbacks need to reach it.
    static APP: RefCell<Option<Rc<App>>> = const { RefCell::new(None) };
}

/// Show the window (creating it the first time), on `page` if given.
pub fn open(gapp: &gtk::Application, page: Option<Page>) {
    let existing = APP.with(|a| a.borrow().clone());
    let app = match existing {
        Some(a) => a,
        None => {
            let a = App::new(gapp);
            APP.with(|s| *s.borrow_mut() = Some(a.clone()));
            shell::watch(|running| {
                APP.with(|a| {
                    if let Some(a) = a.borrow().as_ref() {
                        a.set_running(running);
                    }
                })
            });
            a.go(Page::Appearance);
            a
        }
    };
    if let Some(p) = page {
        app.go(p);
    }
    app.window.present();
}

impl App {
    pub fn new(gapp: &gtk::Application) -> Rc<App> {
        let window = gtk::ApplicationWindow::builder()
            .application(gapp)
            .title("papershell settings")
            .decorated(false)
            .default_width(1080)
            .default_height(760)
            .build();
        window.add_css_class("papershell");
        window.add_css_class("settings");

        let provider = gtk::CssProvider::new();
        provider.connect_parsing_error(|_, section, err| eprintln!("settings CSS {}: {err}", section.to_str()));
        let display = gdk::Display::default().expect("no display");
        gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_USER);

        // Sidebar
        let side = gtk::Box::new(gtk::Orientation::Vertical, 0);
        side.add_css_class("set-side");
    // The labels inside expand; the sidebar itself must not.
    side.set_hexpand(false);
        let head = gtk::Box::new(gtk::Orientation::Vertical, 6);
        head.add_css_class("set-side-head");
        let kicker = widgets::mono("PAPERSHELL");
        kicker.add_css_class("section-title");
        kicker.set_xalign(0.0);
        head.append(&kicker);
        head.append(&widgets::text("Settings", "set-side-title"));
        side.append(&head);
        let list = gtk::Box::new(gtk::Orientation::Vertical, 0);
        list.add_css_class("set-nav-list");
        side.append(
            &gtk::ScrolledWindow::builder()
                .hscrollbar_policy(gtk::PolicyType::Never)
                .vscrollbar_policy(gtk::PolicyType::External)
                .vexpand(true)
                .child(&list)
                .build(),
        );
        let foot = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        foot.add_css_class("set-side-foot");
        let status_dot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        status_dot.add_css_class("status-dot");
        status_dot.set_valign(gtk::Align::Center);
        let status = widgets::mono("");
        status.add_css_class("section-title");
        foot.append(&status_dot);
        foot.append(&status);
        side.append(&foot);

        // Page
        let scroller = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Automatic)
            .hexpand(true)
            .vexpand(true)
            .build();
        let banner = widgets::text("", "set-banner");
        banner.set_visible(false);
        let main = gtk::Box::new(gtk::Orientation::Vertical, 0);
        main.append(&banner);
        main.append(&scroller);
        let bar = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        bar.add_css_class("set-bar");
        bar.set_visible(false);
        main.append(&bar);
        let root = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        root.append(&side);
        root.append(&main);
        window.set_child(Some(&root));

        let app = Rc::new(App {
            store: Store::load(),
            window,
            provider,
            page: Cell::new(Page::Appearance),
            nav: RefCell::default(),
            scroller,
            banner,
            banner_gen: Cell::new(0),
            shell_running: Cell::new(false),
            status,
            status_dot,
            wallpaper_theme: Cell::new(None),
            wallpaper_monitor: RefCell::default(),
            displays: pages::displays::Model::new(),
            controller: pages::controller::Model::new(),
            network: Default::default(),
            bluetooth: Default::default(),
            storage: Default::default(),
            bar,
            bar_shows: RefCell::default(),
            watchers: RefCell::default(),
        });

        let mut group = "";
        for p in Page::ALL {
            let b = gtk::Button::new();
            b.add_css_class("set-nav");
            b.set_cursor_from_name(Some("pointer"));
            let h = gtk::Box::new(gtk::Orientation::Horizontal, 12);
            let g = Icon::new(p.glyph(), 18);
            let l = gtk::Label::new(Some(p.title()));
            l.set_xalign(0.0);
            l.set_hexpand(true);
            let n = widgets::mono(&p.digit().map(|d| d.to_string()).unwrap_or_default());
            n.add_css_class("set-nav-key");
            h.append(&g);
            h.append(&l);
            h.append(&n);
            b.set_child(Some(&h));
            let weak = Rc::downgrade(&app);
            b.connect_clicked(move |_| {
                if let Some(a) = weak.upgrade() {
                    a.go(p);
                }
            });
            if p.group() != group {
                group = p.group();
                let t = widgets::mono(group);
                t.add_css_class("section-title");
                t.add_css_class("set-nav-group");
                t.set_xalign(0.0);
                // Goes with the only page in it.
                if Page::ALL.into_iter().filter(|q| q.group() == group).count() == 1 {
                    b.bind_property("visible", &t, "visible").sync_create().build();
                }
                list.append(&t);
            }
            list.append(&b);
            app.nav.borrow_mut().push((p, b));
        }

        // Ctrl+1…9 and 0 switch pages.
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(&app);
        keys.connect_key_pressed(move |_, key, _, mods| {
            let digit = key.to_unicode().and_then(|c| c.to_digit(10));
            let page = Page::ALL.into_iter().find(|p| digit.is_some() && p.digit() == digit);
            match (weak.upgrade(), mods.contains(gdk::ModifierType::CONTROL_MASK), page) {
                (Some(a), true, Some(p)) => {
                    a.go(p);
                    glib::Propagation::Stop
                }
                _ => glib::Propagation::Proceed,
            }
        });
        app.window.add_controller(keys);

        // Addresses on trial don't outlive the window.
        let weak = Rc::downgrade(&app);
        app.window.connect_close_request(move |_| {
            if let Some(a) = weak.upgrade() {
                a.network.restore();
                a.bluetooth.left();
            }
            glib::Propagation::Proceed
        });

        app.apply_css();
        app.watch_files();
        pages::displays::watch(&app);
        pages::controller::watch(&app, |a| {
            let there = a.controller.found().is_some();
            for (p, b) in a.nav.borrow().iter() {
                if *p == Page::Controller {
                    b.set_visible(there);
                }
            }
            if a.page.get() == Page::Controller {
                a.rebuild();
            }
        });
        app.set_running(false);
        app
    }

    fn apply_css(&self) {
        let own = std::fs::read_to_string(CSS_SOURCE).unwrap_or_else(|_| CSS.to_owned());
        let shared = hotreload::css_source()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .unwrap_or_else(|| theme::CSS_TEMPLATE.to_owned());
        let css = theme::css(&format!("{shared}\n{own}"), State::load().theme.palette());
        self.provider.load_from_string(&css);
    }

    fn watch_files(self: &Rc<Self>) {
        let mut w = Vec::new();
        // Edited by hand, or by us.
        let weak = Rc::downgrade(self);
        w.extend(hotreload::watch(&config::path(), Duration::from_millis(150), move || {
            if let Some(a) = weak.upgrade() {
                if a.store.reread() {
                    a.rebuild();
                }
            }
        }));
        // The shell saves theme and wallpapers here.
        let weak = Rc::downgrade(self);
        w.extend(hotreload::watch(&state::path(), Duration::from_millis(120), move || {
            if let Some(a) = weak.upgrade() {
                a.apply_css();
                if a.page.get() == Page::Appearance {
                    a.rebuild();
                }
            }
        }));
        // Dev: restyle on save.
        for p in [Some(CSS_SOURCE.into()), hotreload::css_source()].into_iter().flatten() {
            if p.is_file() {
                let weak = Rc::downgrade(self);
                w.extend(hotreload::watch(&p, Duration::from_millis(60), move || {
                    if let Some(a) = weak.upgrade() {
                        a.apply_css();
                    }
                }));
            }
        }
        self.watchers.borrow_mut().extend(w);
    }

    fn set_running(&self, running: bool) {
        self.shell_running.set(running);
        self.status.set_text(if running { "SHELL RUNNING" } else { "SHELL NOT RUNNING" });
        if running {
            self.status_dot.remove_css_class("off");
        } else {
            self.status_dot.add_css_class("off");
        }
    }

    pub fn go(self: &Rc<Self>, p: Page) {
        if p != self.page.get() {
            self.displays.refresh();
        }
        if p != Page::Bluetooth {
            self.bluetooth.left();
        }
        self.page.set(p);
        for (q, b) in self.nav.borrow().iter() {
            if *q == p {
                b.add_css_class("selected");
            } else {
                b.remove_css_class("selected");
            }
        }
        self.show_page();
        self.scroller.vadjustment().set_value(0.0);
    }

    /// Build the current page again (after a change from outside), keeping the
    /// scroll position.
    pub fn rebuild(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        widgets::later(move || {
            let Some(a) = weak.upgrade() else { return };
            let at = a.scroller.vadjustment().value();
            a.show_page();
            let weak = Rc::downgrade(&a);
            glib::timeout_add_local_once(Duration::from_millis(20), move || {
                if let Some(a) = weak.upgrade() {
                    a.scroller.vadjustment().set_value(at);
                }
            });
        });
    }

    fn show_page(self: &Rc<Self>) {
        let p = self.page.get();
        let body = gtk::Box::new(gtk::Orientation::Vertical, 28);
        body.add_css_class("set-page");
        let head = gtk::Box::new(gtk::Orientation::Vertical, 6);
        head.append(&widgets::text(p.title(), "set-page-title"));
        head.append(&widgets::text(p.about(), "set-desc"));
        body.append(&head);
        match self.store.error() {
            // Nothing can be written until the file parses again; About still works.
            Some(e) if p != Page::About => body.append(&pages::broken_config(self, &e)),
            _ => {
                for s in pages::build(self, p) {
                    body.append(&s);
                }
            }
        }
        self.scroller.set_child(Some(&widgets::clamp(&body, PAGE_WIDTH)));
    }

    /// Keep a file monitor alive for as long as the window.
    pub fn add_watch(&self, w: Option<gio::FileMonitor>) {
        self.watchers.borrow_mut().extend(w);
    }

    pub fn scroll_top(&self) {
        self.scroller.vadjustment().set_value(0.0);
    }

    pub fn page(&self) -> Page {
        self.page.get()
    }

    /// Fill the bar below the page (nothing: hide it). `key` says what it's
    /// showing; the same key again leaves it alone.
    pub fn set_bar(&self, key: &str, fill: impl FnOnce(&gtk::Box)) {
        if *self.bar_shows.borrow() == key {
            return;
        }
        *self.bar_shows.borrow_mut() = key.to_owned();
        while let Some(c) = self.bar.first_child() {
            self.bar.remove(&c);
        }
        self.bar.set_visible(!key.is_empty());
        fill(&self.bar);
    }

    /// Save settings; problems show in the banner.
    pub fn save(self: &Rc<Self>, changes: &[Change]) -> bool {
        match self.store.set(changes) {
            Ok(()) => true,
            Err(e) => {
                self.complain(&e);
                false
            }
        }
    }

    /// Run `papershell …`; problems show in the banner.
    pub fn tell_shell(self: &Rc<Self>, args: &[&str]) {
        let weak = Rc::downgrade(self);
        shell::command(args, move |r| {
            if let (Some(a), Err(e)) = (weak.upgrade(), r) {
                a.complain(&e);
                a.rebuild();
            }
        });
    }

    pub fn open_path(self: &Rc<Self>, path: &std::path::Path) {
        let uri = gio::File::for_path(path).uri();
        if let Err(e) = gio::AppInfo::launch_default_for_uri(&uri, gio::AppLaunchContext::NONE) {
            self.complain(&format!("{}: {e}", path.display()));
        }
    }

    pub fn complain(self: &Rc<Self>, msg: &str) {
        eprintln!("papershell settings: {msg}");
        self.banner.set_text(msg);
        self.banner.set_visible(true);
        let mine = self.banner_gen.get() + 1;
        self.banner_gen.set(mine);
        let weak = Rc::downgrade(self);
        glib::timeout_add_seconds_local_once(8, move || {
            if let Some(a) = weak.upgrade().filter(|a| a.banner_gen.get() == mine) {
                a.banner.set_visible(false);
            }
        });
    }
}

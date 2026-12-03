//! The running shell: owns config, stylesheet, theme, bars, panels and hot reload.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::Duration;

use gtk::{gdk, gio, glib, prelude::*};

use crate::audio::{AudioCell, AudioCtl, AudioPanel};
use crate::bar::Bar;
use crate::config::{self, Config};
use crate::launcher::model::ShellCmd;
use crate::bluetooth::{BluetoothPanel, Pairing};
use crate::network::NetworkPanel;
use crate::notifications::{Center, Surroundings};
use crate::launcher::{self, Launcher};
use crate::panel::{self, Panel};
use crate::picker::{self, Picker, Target};
use crate::power::{self, PowerPanel};
use crate::state::State;
use crate::theme::{self, Theme};
use crate::wallpaper::{self, Fill};
use crate::{bspwm, hotreload, util, workspaces};
use papershell_core::bluetooth::{self, Bluetooth};
use papershell_core::network::{self, Network};

pub struct Shell {
    provider: gtk::CssProvider,
    /// CSS template — the source file on disk in dev, else the built-in copy.
    css_template: RefCell<String>,
    theme: Cell<Theme>,
    config: RefCell<Config>,
    bars: RefCell<Vec<Rc<Bar>>>,
    audio: Rc<AudioCtl>,
    audio_cells: RefCell<Vec<Rc<AudioCell>>>,
    audio_ui: Rc<AudioPanel>,
    audio_panel: Rc<Panel>,
    network: Option<NetworkBits>,
    bluetooth: Option<BluetoothBits>,
    drag: Option<crate::drag::Drag>,
    drives: RefCell<Option<Rc<crate::drives::Drives>>>,
    alerts: RefCell<Option<Rc<crate::connections::alerts::Alerts>>>,
    power_ui: Rc<PowerPanel>,
    power_panel: Rc<Panel>,
    power_cells: RefCell<Vec<gtk::Button>>,
    picker: Rc<Picker>,
    launcher: Rc<Launcher>,
    dashboard: Rc<crate::dashboard::Dashboard>,
    /// Polkit authentication agent (password prompts for admin actions).
    polkit: RefCell<Option<Rc<crate::polkit::Agent>>>,
    /// "Keep these changes?" while a screen layout is being tried.
    _confirm: Rc<crate::display_cards::Confirm>,
    display_popup: Rc<crate::display_popup::DisplayPopup>,
    notifications: RefCell<Option<Rc<Center>>>,
    controllers: RefCell<Option<Rc<crate::controller::Controllers>>>,
    /// Monitor the picker was opened on.
    picker_monitor: RefCell<String>,
    /// We are the XSETTINGS manager (live GTK theme/cursor for other apps).
    xsettings: RefCell<Option<crate::xsettings::XSettings>>,
    /// File monitors must stay alive to keep delivering events.
    watchers: RefCell<Vec<gio::FileMonitor>>,
}

/// The network panel. Missing only without a system bus.
struct NetworkBits {
    ctl: Rc<Network>,
    ui: Rc<NetworkPanel>,
    panel: Rc<Panel>,
    cells: RefCell<Vec<gtk::Button>>,
    _agent: Option<network::agent::Agent>,
}

impl NetworkBits {
    fn start(app: &gtk::Application, shell: &Weak<Shell>) -> Result<Self, glib::Error> {
        let ctl = Network::start(&papershell_core::bus::system()?);
        let (w1, w2, w3, w4) = (shell.clone(), shell.clone(), shell.clone(), shell.clone());
        let ui = NetworkPanel::new(
            &ctl,
            crate::network::Callbacks {
                typing: Box::new(move |on| {
                    if let Some(n) = w1.upgrade().as_ref().and_then(|s| s.network.as_ref()) {
                        n.panel.set_typing(on);
                    }
                }),
                show: Box::new(move || {
                    if let Some(s) = w2.upgrade().filter(|s| s.network.as_ref().is_some_and(|n| !n.panel.is_open())) {
                        s.toggle_panel_named("network");
                    }
                }),
                settings: Box::new(move || {
                    if let Some(s) = w4.upgrade() {
                        s.close_panels();
                    }
                    util::open_settings(Some("network"));
                }),
                browse: Box::new(move |uri| {
                    if let Some(s) = w3.upgrade() {
                        s.close_panels();
                    }
                    util::run(&["xdg-open", uri]);
                }),
            },
        );
        let panel = Panel::new(app, "network", 400, &ui.widget);
        let u = Rc::downgrade(&ui);
        panel.connect_hide(move || {
            if let Some(u) = u.upgrade() {
                u.closed();
            }
        });
        let (u1, u2) = (Rc::downgrade(&ui), Rc::downgrade(&ui));
        let agent = network::agent::start(
            &ctl,
            move |r| {
                if let Some(u) = u1.upgrade() {
                    u.ask(r);
                }
            },
            move |connection| {
                if let Some(u) = u2.upgrade() {
                    u.ask_no_more(connection);
                }
            },
        );
        let agent = agent.inspect_err(|e| eprintln!("papershell: network passwords: {e}")).ok();
        Ok(NetworkBits { ctl, ui, panel, cells: RefCell::default(), _agent: agent })
    }
}

/// The Bluetooth panel and its questions. Missing only without a system bus.
struct BluetoothBits {
    ctl: Rc<Bluetooth>,
    ui: Rc<BluetoothPanel>,
    panel: Rc<Panel>,
    cells: RefCell<Vec<gtk::Button>>,
    _pairing: Rc<Pairing>,
    _agent: Option<bluetooth::agent::Agent>,
}

impl BluetoothBits {
    fn start(app: &gtk::Application, shell: &Weak<Shell>) -> Result<Self, glib::Error> {
        let ctl = Bluetooth::start(&papershell_core::bus::system()?);
        let w = shell.clone();
        let ui = BluetoothPanel::new(&ctl, move || {
            if let Some(s) = w.upgrade() {
                s.close_panels();
            }
            util::open_settings(Some("bluetooth"));
        });
        let panel = Panel::new(app, "bluetooth", 400, &ui.widget);
        let u = Rc::downgrade(&ui);
        panel.connect_hide(move || {
            if let Some(u) = u.upgrade() {
                u.closed();
            }
        });
        let w = shell.clone();
        let pairing = Pairing::new(app, &ctl, move || w.upgrade()?.focused_bar().map(|b| b.mon));
        let (p1, p2) = (Rc::downgrade(&pairing), Rc::downgrade(&pairing));
        let agent = bluetooth::agent::start(
            &ctl,
            move |q| {
                if let Some(p) = p1.upgrade() {
                    p.ask(q);
                }
            },
            move || {
                if let Some(p) = p2.upgrade() {
                    p.over();
                }
            },
        );
        let agent = agent.inspect_err(|e| eprintln!("papershell: bluetooth pairing: {e}")).ok();
        Ok(BluetoothBits { ctl, ui, panel, cells: RefCell::default(), _pairing: pairing, _agent: agent })
    }
}

/// Load config, falling back to defaults (and saying why) if the file is broken.
pub fn load_config() -> Config {
    config::load().unwrap_or_else(|e| {
        eprintln!("papershell: config error, using defaults: {e}");
        Config::default()
    })
}

impl Shell {
    pub fn start(app: &gtk::Application) -> Rc<Self> {
        let display = gdk::Display::default().expect("no display");
        let provider = gtk::CssProvider::new();
        gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_USER);
        provider.connect_parsing_error(|_, section, err| {
            eprintln!("papershell: CSS {}: {err}", section.to_str());
        });

        let css_source = hotreload::css_source();
        let template = css_source
            .as_deref()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .unwrap_or_else(|| theme::CSS_TEMPLATE.to_owned());

        let config = load_config();
        workspaces::apply(&config.workspaces);
        let audio = AudioCtl::start(config.audio.step, config.audio.max_volume);

        let shell = Rc::new_cyclic(|weak: &Weak<Shell>| {
            let audio_ui = AudioPanel::new(&audio);
            let audio_panel = Panel::new(app, "audio", 400, &audio_ui.widget);

            let w = weak.clone();
            let power_ui = PowerPanel::new(move |action| {
                if let Some(s) = w.upgrade() {
                    s.close_panels();
                    power::perform(action, &s.config.borrow().power, s.theme.get().palette());
                }
            });
            let w = weak.clone();
            power_ui.connect_settings(move || {
                if let Some(s) = w.upgrade() {
                    s.close_panels();
                }
                util::open_settings(None);
            });
            let power_panel = Panel::new(app, "power", 300, &power_ui.widget);
            let w = weak.clone();
            power_panel.connect_hide(move || {
                if let Some(s) = w.upgrade() {
                    s.power_ui.disarm();
                }
            });

            let w1 = weak.clone();
            let w2 = weak.clone();
            let w3 = weak.clone();
            let picker = Picker::new(
                app,
                picker::Callbacks {
                    preview: Box::new(move |path, target| {
                        if let Some(s) = w1.upgrade() {
                            s.preview_wallpaper(path, target);
                        }
                    }),
                    commit: Box::new(move |path, target| {
                        if let Some(s) = w2.upgrade() {
                            s.commit_wallpaper(path, target);
                        }
                    }),
                    cancel: Box::new(move || {
                        if let Some(s) = w3.upgrade() {
                            s.apply_wallpapers();
                        }
                    }),
                },
            );

            let w1 = weak.clone();
            let w2 = weak.clone();
            let launcher = Launcher::new(
                app,
                launcher::Callbacks {
                    commands: Box::new(move || match w1.upgrade() {
                        Some(s) => s.launcher_commands(),
                        None => Vec::new(),
                    }),
                    shell: Box::new(move |cmd| {
                        if let Some(s) = w2.upgrade() {
                            s.run_shell_cmd(cmd);
                        }
                    }),
                },
            );

            let network = NetworkBits::start(app, weak)
                .inspect_err(|e| eprintln!("papershell: network: {e}"))
                .ok();
            let bluetooth = BluetoothBits::start(app, weak)
                .inspect_err(|e| eprintln!("papershell: bluetooth: {e}"))
                .ok();

            Shell {
                provider,
                css_template: RefCell::new(template),
                theme: Cell::new(State::load().theme),
                config: RefCell::new(config),
                bars: RefCell::default(),
                audio: audio.clone(),
                audio_cells: RefCell::default(),
                audio_ui,
                audio_panel,
                network,
                bluetooth,
                alerts: RefCell::default(),
                drives: RefCell::default(),
                drag: crate::drag::Drag::start().inspect_err(|e| eprintln!("papershell: dragging: {e}")).ok(),
                power_ui,
                power_panel,
                power_cells: RefCell::default(),
                xsettings: RefCell::new(match crate::xsettings::XSettings::start() {
                    Ok(x) => Some(x),
                    Err(e) => {
                        eprintln!("papershell: not managing XSETTINGS: {e}");
                        None
                    }
                }),
                picker,
                launcher,
                dashboard: crate::dashboard::Dashboard::new(app, State::load().theme),
                polkit: RefCell::default(),
                _confirm: crate::display_cards::Confirm::start(app),
                display_popup: crate::display_popup::DisplayPopup::new(app),
                notifications: RefCell::default(),
                controllers: RefCell::default(),
                picker_monitor: RefCell::default(),
                watchers: RefCell::default(),
            }
        });

        // Notifications.
        let (w1, w2) = (Rc::downgrade(&shell), Rc::downgrade(&shell));
        let center = Center::start(
            app,
            Surroundings {
                config: Box::new(move || w1.upgrade().map(|s| s.config.borrow().notifications.clone()).unwrap_or_default()),
                place: Box::new(move |which| w2.upgrade()?.popup_place(which)),
            },
        );
        *shell.notifications.borrow_mut() = Some(center.clone());

        // What they have to say.
        let weak = Rc::downgrade(&shell);
        center.connect_own(move |action| {
            let Some(s) = weak.upgrade() else { return };
            let panel = match action {
                crate::connections::alerts::NETWORK => "network",
                crate::connections::alerts::BLUETOOTH => "bluetooth",
                crate::drives::ACTION => return util::open_settings(Some("storage")),
                _ => return,
            };
            if !s.panel_open(panel) {
                s.toggle_panel_named(panel);
            }
        });
        let (w1, w2, c) = (Rc::downgrade(&shell), Rc::downgrade(&shell), Rc::downgrade(&center));
        *shell.alerts.borrow_mut() = Some(crate::connections::alerts::Alerts::start(
            shell.network().as_ref(),
            shell.bluetooth().as_ref(),
            crate::connections::alerts::Surroundings {
                config: Box::new(move || w1.upgrade().map(|s| s.config.borrow().clone()).unwrap_or_default()),
                open: Box::new(move |p| w2.upgrade().is_some_and(|s| s.panel_open(p))),
                tell: Box::new(move |n| {
                    if let Some(c) = c.upgrade() {
                        c.add(n, None);
                    }
                }),
            },
        ));

        let (w, c) = (Rc::downgrade(&shell), Rc::downgrade(&center));
        *shell.drives.borrow_mut() = Some(crate::drives::Drives::start(
            move || w.upgrade().is_some_and(|s| s.config.borrow().storage.notify),
            move |n| {
                if let Some(c) = c.upgrade() {
                    c.add(n, None);
                }
            },
        ));

        if let Some(b) = &shell.bluetooth {
            let w = Rc::downgrade(&shell);
            crate::bluetooth::start::follow(&b.ctl, move || {
                w.upgrade().map(|s| s.config.borrow().bluetooth.start.clone()).unwrap_or_default()
            });
        }

        // PlayStation 5 controllers.
        let weak = Rc::downgrade(&shell);
        *shell.controllers.borrow_mut() = Some(crate::controller::Controllers::start(move || {
            weak.upgrade().map(|s| s.config.borrow().controller.clone()).unwrap_or_default()
        }));

        // Polkit agent: prompts appear on the focused monitor.
        let weak = Rc::downgrade(&shell);
        let agent = crate::polkit::Agent::start(app, move || weak.upgrade()?.focused_bar().map(|b| b.mon));
        *shell.polkit.borrow_mut() = Some(agent);

        // Theme buttons in every bar call back into the shell.
        let weak = Rc::downgrade(&shell);
        let on_theme: Rc<dyn Fn(Theme)> = Rc::new(move |t| {
            if let Some(s) = weak.upgrade() {
                s.set_theme(t);
            }
        });

        let monitors = display.monitors();
        for i in 0..monitors.n_items() {
            let Some(m) = monitors.item(i).and_downcast::<gdk::Monitor>() else { continue };
            let mon_x = m.geometry().x();

            let weak = Rc::downgrade(&shell);
            let audio_cell = AudioCell::new(&shell.audio, move |cell| {
                if let Some(s) = weak.upgrade() {
                    s.toggle_panel(&s.audio_panel, panel::right_edge(cell, mon_x));
                }
            });
            let mut before: Vec<gtk::Widget> = Vec::new();
            if let Some(n) = &shell.network {
                let weak = Rc::downgrade(&shell);
                let w = weak.clone();
                let shown = move || w.upgrade().is_none_or(|s| s.config.borrow().network.show_in_bar);
                let cell = crate::network::cell(&n.ctl, shown, move |b| {
                    if let Some(s) = weak.upgrade() {
                        s.toggle_network(panel::right_edge(b, mon_x));
                    }
                });
                before.push(cell.clone().upcast());
                n.cells.borrow_mut().push(cell);
            }
            if let Some(bt) = &shell.bluetooth {
                let weak = Rc::downgrade(&shell);
                let w = weak.clone();
                let settings = move || w.upgrade().map(|s| s.config.borrow().bluetooth.clone()).unwrap_or_default();
                let cell = crate::bluetooth::cell(&bt.ctl, settings, move |b| {
                    if let Some(s) = weak.upgrade() {
                        s.toggle_bluetooth(panel::right_edge(b, mon_x));
                    }
                });
                before.push(cell.clone().upcast());
                bt.cells.borrow_mut().push(cell);
            }
            before.push(audio_cell.widget.clone().upcast());

            let weak = Rc::downgrade(&shell);
            let power_cell = power::cell(move |b| {
                if let Some(s) = weak.upgrade() {
                    s.power_ui.refresh();
                    s.toggle_panel(&s.power_panel, panel::right_edge(b, mon_x));
                }
            });

            let weak = Rc::downgrade(&shell);
            let here = m.connector().map(|c| c.to_string()).unwrap_or_default();
            let bell = crate::notifications::cell(&center, move || {
                if let Some(s) = weak.upgrade() {
                    s.toggle_hub(Some(&here));
                }
            });

            let bar = Bar::new(
                app,
                &m,
                on_theme.clone(),
                vec![bell.upcast()],
                before,
                vec![power_cell.clone().upcast()],
            );
            shell.power_cells.borrow_mut().push(power_cell);
            shell.bars.borrow_mut().push(bar);
            shell.audio_cells.borrow_mut().push(audio_cell);
        }

        shell.set_theme(shell.theme.get());

        if let Some(d) = &shell.drag {
            d.set(shell.config.borrow().windows.drag);
        }

        // Games that re-create their window stay on their own desktop.
        bspwm::keep_windows_home();

        // Workspaces
        let weak = Rc::downgrade(&shell);
        bspwm::subscribe(move |reports| {
            let Some(s) = weak.upgrade() else { return };
            for bar in s.bars.borrow().iter() {
                if let Some(r) = reports.iter().find(|r| r.name == bar.monitor) {
                    bar.set_workspaces(&r.desktops);
                }
            }
        });

        // Panels close when focus moves elsewhere.
        let weak = Rc::downgrade(&shell);
        bspwm::on_focus_change(move || {
            if let Some(s) = weak.upgrade() {
                s.focus_moved();
            }
        });

        // Clock
        let weak = Rc::downgrade(&shell);
        glib::timeout_add_seconds_local(1, move || {
            let Some(s) = weak.upgrade() else { return glib::ControlFlow::Break };
            for bar in s.bars.borrow().iter() {
                bar.tick();
            }
            glib::ControlFlow::Continue
        });

        shell.rescan_wallpapers();
        shell.launcher.ensure_index();
        shell.setup_watchers(css_source);
        watch_monitors(&display);
        let weak = Rc::downgrade(&shell);
        let weak2 = weak.clone();
        // Screens that were plugged in but off, last time we looked.
        let unused: RefCell<Option<Vec<String>>> = RefCell::default();
        crate::hotplug::Hotplug::start(
            move |new| {
                let weak = weak.clone();
                // bspwm hears about the change at the same time; let it go first.
                glib::timeout_add_local_once(Duration::from_millis(500), move || {
                    let Some(s) = weak.upgrade() else { return };
                    s.apply_workspaces();
                    if new.is_some() && !s.display_popup.is_open() {
                        s.toggle_display_popup();
                    }
                });
            },
            move |now| {
                let Some(s) = weak2.upgrade() else { return };
                s.apply_workspaces();
                let before = unused.replace(Some(now.clone()));
                let fresh = before.is_some_and(|b| now.iter().any(|x| !b.contains(x)));
                if let Some(bar) = s.focused_bar().filter(|_| fresh) {
                    s.display_popup.say(
                        bar.mon,
                        "A screen was connected",
                        "It stays off for now: switching screens on while running can freeze this graphics driver.",
                    );
                }
            },
        );
        shell
    }

    fn panels(&self) -> Vec<&Rc<Panel>> {
        let mut v = vec![&self.audio_panel, &self.power_panel];
        v.extend(self.network.as_ref().map(|n| &n.panel));
        v.extend(self.bluetooth.as_ref().map(|b| &b.panel));
        v
    }

    fn toggle_bluetooth(&self, x_right: i32) {
        let Some(b) = &self.bluetooth else { return };
        if !b.panel.is_open() {
            b.ui.opened();
        }
        self.toggle_panel(&b.panel, x_right);
    }

    fn toggle_network(&self, x_right: i32) {
        let Some(n) = &self.network else { return };
        if !n.panel.is_open() {
            n.ui.opened();
        }
        self.toggle_panel(&n.panel, x_right);
    }

    fn toggle_panel(&self, which: &Rc<Panel>, x_right: i32) {
        for p in self.panels() {
            if !Rc::ptr_eq(p, which) {
                p.hide();
            }
        }
        which.toggle_at(x_right);
    }

    /// Open/close a panel by name under the bar of the focused monitor (for hotkeys).
    pub fn toggle_panel_named(&self, name: &str) -> bool {
        let focused = std::process::Command::new("bspc")
            .args(["query", "-M", "-m", "focused", "--names"])
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
            .unwrap_or_default();
        let bars = self.bars.borrow();
        let i = bars.iter().position(|b| b.monitor == focused).unwrap_or(0);
        let Some(bar) = bars.get(i) else { return false };
        match name {
            "audio" => {
                let cells = self.audio_cells.borrow();
                let Some(c) = cells.get(i) else { return false };
                self.toggle_panel(&self.audio_panel, panel::right_edge(&c.widget, bar.x));
            }
            "network" => {
                let Some(n) = &self.network else { return false };
                let Some(c) = n.cells.borrow().get(i).cloned() else { return false };
                self.toggle_network(panel::right_edge(&c, bar.x));
            }
            "bluetooth" => {
                let Some(b) = &self.bluetooth else { return false };
                let Some(c) = b.cells.borrow().get(i).cloned() else { return false };
                self.toggle_bluetooth(panel::right_edge(&c, bar.x));
            }
            "power" => {
                let cells = self.power_cells.borrow();
                let Some(c) = cells.get(i) else { return false };
                self.power_ui.refresh();
                self.toggle_panel(&self.power_panel, panel::right_edge(c, bar.x));
            }
            _ => return false,
        }
        true
    }

    pub fn close_panels(&self) {
        for p in self.panels() {
            p.hide();
        }
        self.close_popups();
    }

    /// The same, but a panel that's being typed into stays.
    fn focus_moved(&self) {
        for p in self.panels() {
            p.hide_unless_typing();
        }
        self.close_popups();
    }

    fn close_popups(&self) {
        self.picker.cancel();
        self.launcher.hide();
        self.dashboard.hide();
        self.display_popup.hide();
        if let Some(c) = self.notifications.borrow().as_ref() {
            c.hide_hub();
        }
    }

    pub fn network(&self) -> Option<Rc<Network>> {
        self.network.as_ref().map(|n| n.ctl.clone())
    }

    pub fn bluetooth(&self) -> Option<Rc<Bluetooth>> {
        self.bluetooth.as_ref().map(|b| b.ctl.clone())
    }

    fn panel_open(&self, name: &str) -> bool {
        match name {
            "network" => self.network.as_ref().is_some_and(|n| n.panel.is_open()),
            _ => self.bluetooth.as_ref().is_some_and(|b| b.panel.is_open()),
        }
    }

    pub fn notifications(&self) -> Option<Rc<Center>> {
        self.notifications.borrow().clone()
    }

    /// Open the notification hub on a monitor (the focused one), or close it.
    pub fn toggle_hub(self: &Rc<Self>, monitor: Option<&str>) {
        let Some(c) = self.notifications() else { return };
        if c.hub_open() {
            return c.hide_hub();
        }
        self.close_panels();
        let bar = match monitor {
            Some(m) => self.bars.borrow().iter().find(|b| b.monitor == m).cloned(),
            None => self.focused_bar(),
        };
        if let Some(bar) = bar {
            c.toggle_hub(bar.mon);
        }
    }

    /// Where notification popups go.
    fn popup_place(&self, which: &str) -> Option<(String, crate::x11::Rect)> {
        let bar = if which == "main" {
            let main = papershell_core::displays::server::read().ok()?.screens.into_iter().find(|s| s.primary)?.connector;
            self.bars.borrow().iter().find(|b| b.monitor == main).cloned()
        } else {
            None
        };
        let bar = bar.or_else(|| self.focused_bar())?;
        Some((bar.monitor.clone(), bar.mon))
    }

    pub fn toggle_display_popup(self: &Rc<Self>) {
        if self.display_popup.is_open() {
            return self.display_popup.hide();
        }
        self.close_panels();
        if let Some(bar) = self.focused_bar() {
            self.display_popup.show(bar.mon);
        }
    }

    pub fn toggle_dashboard(self: &Rc<Self>) {
        if self.dashboard.is_open() {
            self.dashboard.hide();
            return;
        }
        for p in self.panels() {
            p.hide();
        }
        self.picker.cancel();
        self.launcher.hide();
        let Some(bar) = self.focused_bar() else { return };
        self.dashboard.toggle(bar.mon);
    }

    // ───────────── Launcher ─────────────

    fn focused_bar(&self) -> Option<Rc<Bar>> {
        let focused = std::process::Command::new("bspc")
            .args(["query", "-M", "-m", "focused", "--names"])
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
            .unwrap_or_default();
        let bars = self.bars.borrow();
        bars.iter().find(|b| b.monitor == focused).or(bars.first()).cloned()
    }

    pub fn toggle_launcher(self: &Rc<Self>) {
        let t = std::time::Instant::now();
        self.toggle_launcher_inner();
        crate::util::log_slow("toggle_launcher (total)", t, "");
    }

    fn toggle_launcher_inner(self: &Rc<Self>) {
        if self.launcher.is_open() {
            self.launcher.hide();
            return;
        }
        for p in self.panels() {
            p.hide();
        }
        self.picker.cancel();
        let Some(bar) = self.focused_bar() else { return };
        let cfg = self.config.borrow().launcher.clone();
        self.launcher.toggle(bar.mon, cfg);
    }

    fn launcher_commands(&self) -> Vec<crate::launcher::model::Item> {
        let st = self.audio.state();
        let muted = st.sink().is_some_and(|s| s.mute);
        let sinks: Vec<_> = st
            .sinks
            .iter()
            .map(|d| crate::launcher::sources::Sink {
                name: d.name.clone(),
                description: d.description.clone(),
                default: d.name == st.default_sink,
            })
            .collect();
        let net = self.network.as_ref().map(|n| n.ctl.state());
        let bt = self.bluetooth.as_ref().map(|b| b.ctl.state());
        let connections = crate::connections::commands(net.as_ref(), bt.as_ref());
        crate::launcher::sources::commands(self.theme.get(), muted, &sinks, connections)
    }

    fn run_shell_cmd(self: &Rc<Self>, cmd: ShellCmd) {
        match cmd {
            ShellCmd::Theme(t) => self.set_theme(t),
            ShellCmd::ToggleTheme => self.set_theme(self.theme.get().toggled()),
            ShellCmd::WallpaperPicker => self.toggle_wallpaper_picker(),
            ShellCmd::Dashboard => self.toggle_dashboard(),
            ShellCmd::Displays => self.toggle_display_popup(),
            ShellCmd::Notifications => self.toggle_hub(None),
            ShellCmd::ToggleDoNotDisturb => {
                if let Some(c) = self.notifications() {
                    c.set_do_not_disturb(!c.do_not_disturb());
                }
            }
            ShellCmd::Settings => util::open_settings(None),
            ShellCmd::AudioPanel => {
                self.toggle_panel_named("audio");
            }
            ShellCmd::NetworkPanel => {
                self.toggle_panel_named("network");
            }
            ShellCmd::BluetoothPanel => {
                self.toggle_panel_named("bluetooth");
            }
            ShellCmd::Wifi(_) | ShellCmd::Join(_) | ShellCmd::Hotspot(_) | ShellCmd::Vpn(..) => {
                let Some(n) = self.network() else { return };
                match cmd {
                    ShellCmd::Wifi(on) => n.set_wifi(on),
                    ShellCmd::Join(ssid) => n.join(&ssid, None),
                    ShellCmd::Hotspot(true) => n.start_hotspot(),
                    ShellCmd::Hotspot(false) => n.leave(),
                    ShellCmd::Vpn(path, on) => n.set_vpn(&path, on),
                    _ => {}
                }
            }
            ShellCmd::Bluetooth(on) => {
                if let Some(b) = self.bluetooth() {
                    b.set_on(on);
                }
            }
            ShellCmd::Device(path, on) => {
                if let Some(b) = self.bluetooth() {
                    if on { b.connect_device(&path) } else { b.disconnect_device(&path) }
                }
            }
            ShellCmd::PowerPanel => {
                self.toggle_panel_named("power");
            }
            ShellCmd::ToggleMute => {
                if let Some(s) = self.audio.state().sink() {
                    self.audio.toggle_sink_mute(&s.name);
                }
            }
            ShellCmd::SetSink(name) => self.audio.set_default_sink(&name),
            ShellCmd::Power(a) => power::perform(a, &self.config.borrow().power, self.theme.get().palette()),
        }
    }

    // ───────────── Wallpapers ─────────────

    fn wallpaper_dir(&self) -> std::path::PathBuf {
        wallpaper::expand(&self.config.borrow().wallpaper.dir)
    }

    /// Rescan the wallpaper folder in the background and refresh the picker.
    fn rescan_wallpapers(self: &Rc<Self>) {
        let dir = self.wallpaper_dir();
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let Ok(entries) = gio::spawn_blocking(move || wallpaper::scan_blocking(&dir)).await else { return };
            if let Some(s) = weak.upgrade() {
                s.picker.set_entries(entries);
            }
        });
    }

    /// What every monitor should show for the current theme, with `overrides` on top.
    fn wallpaper_jobs(&self, overrides: &[(String, std::path::PathBuf)]) -> Vec<(crate::x11::Rect, Fill)> {
        let theme = self.theme.get();
        let state = State::load();
        let saved = state.wallpapers.for_theme(theme);
        // A connector can be renamed (another cable); its socket can't.
        let setup = papershell_core::displays::server::read().ok();
        let remembered = |monitor: &str| {
            saved.get(monitor).or_else(|| {
                let s = setup.as_ref()?;
                let socket = |c: &str| s.sockets.iter().find(|(n, _)| n == c).map(|(_, s)| s.clone());
                let here = socket(monitor)?;
                saved.iter().find(|(m, _)| socket(m).as_ref() == Some(&here)).map(|(_, p)| p)
            })
            // A screen never seen before: what the others show.
            .or_else(|| saved.values().next())
        };
        self.bars
            .borrow()
            .iter()
            .map(|b| {
                let chosen = overrides
                    .iter()
                    .find(|(m, _)| *m == b.monitor)
                    .map(|(_, p)| p.clone())
                    .or_else(|| remembered(&b.monitor).filter(|p| p.exists()).cloned());
                let fill = match chosen {
                    Some(p) => Fill::Image(p),
                    None => Fill::Color(theme.palette().bg.to_owned()),
                };
                (b.mon, fill)
            })
            .collect()
    }

    /// Show the saved wallpapers of the current theme (plain theme color where none is set).
    pub fn apply_wallpapers(&self) {
        wallpaper::apply(self.wallpaper_jobs(&[]));
    }

    fn target_monitors(&self, target: Target) -> Vec<String> {
        match target {
            Target::Screen => vec![self.picker_monitor.borrow().clone()],
            Target::Both => self.bars.borrow().iter().map(|b| b.monitor.clone()).collect(),
        }
    }

    fn preview_wallpaper(&self, path: &std::path::Path, target: Target) {
        let overrides: Vec<_> = self.target_monitors(target).into_iter().map(|m| (m, path.to_path_buf())).collect();
        wallpaper::apply(self.wallpaper_jobs(&overrides));
    }

    fn commit_wallpaper(&self, path: &std::path::Path, target: Target) {
        let theme = self.theme.get();
        let mut state = State::load();
        for m in self.target_monitors(target) {
            state.wallpapers.for_theme_mut(theme).insert(m, path.to_path_buf());
        }
        state.save();
        self.apply_wallpapers();
    }

    /// Set the wallpaper of one theme (default: the current one) on one monitor
    /// (default: all of them). Used by the settings app.
    pub fn set_wallpaper(&self, path: &std::path::Path, theme: Option<Theme>, monitor: Option<&str>) -> Result<(), String> {
        if gtk::gdk_pixbuf::Pixbuf::file_info(path).is_none() {
            return Err(format!("{} is not an image", path.display()));
        }
        let theme = theme.unwrap_or(self.theme.get());
        let mons: Vec<String> = match monitor {
            Some(m) if self.bars.borrow().iter().any(|b| b.monitor == m) => vec![m.to_owned()],
            Some(m) => return Err(format!("no monitor {m}")),
            None => self.target_monitors(Target::Both),
        };
        let mut state = State::load();
        for m in mons {
            state.wallpapers.for_theme_mut(theme).insert(m, path.to_path_buf());
        }
        state.save();
        self.apply_wallpapers();
        Ok(())
    }

    /// Open the picker on the focused monitor, or close it (reverting) if open.
    pub fn toggle_wallpaper_picker(self: &Rc<Self>) {
        if self.picker.is_open() {
            self.picker.cancel();
            return;
        }
        for p in self.panels() {
            p.hide();
        }
        let focused = std::process::Command::new("bspc")
            .args(["query", "-M", "-m", "focused", "--names"])
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
            .unwrap_or_default();
        let bars = self.bars.borrow();
        let Some(bar) = bars.iter().find(|b| b.monitor == focused).or(bars.first()) else { return };
        *self.picker_monitor.borrow_mut() = bar.monitor.clone();
        let current = State::load().wallpapers.for_theme(self.theme.get()).get(&bar.monitor).cloned();
        let cfg = self.config.borrow().wallpaper.clone();
        let mon = bar.mon;
        drop(bars);
        self.picker.show(mon, &cfg.position, current, cfg.live_preview);
        self.rescan_wallpapers();
    }

    fn setup_watchers(self: &Rc<Self>, css_source: Option<std::path::PathBuf>) {
        let mut watchers = Vec::new();

        // CSS: re-read and re-apply on save.
        if let Some(path) = css_source {
            let weak = Rc::downgrade(self);
            let p = path.clone();
            watchers.extend(hotreload::watch(&path, Duration::from_millis(60), move || {
                let Some(s) = weak.upgrade() else { return };
                match std::fs::read_to_string(&p) {
                    Ok(css) => {
                        *s.css_template.borrow_mut() = css;
                        s.apply_css();
                        eprintln!("papershell: CSS reloaded");
                    }
                    Err(e) => eprintln!("papershell: reading {}: {e}", p.display()),
                }
            }));
            eprintln!("papershell: live CSS from {}", path.display());
        }

        // Config: apply on save.
        let weak = Rc::downgrade(self);
        watchers.extend(hotreload::watch(&config::path(), Duration::from_millis(150), move || {
            if let Some(s) = weak.upgrade() {
                s.reload_config();
            }
        }));

        // Code: exec into the new binary after a rebuild.
        if let Some(exe) = hotreload::current_exe() {
            let e = exe.clone();
            watchers.extend(hotreload::watch(&exe, Duration::from_millis(400), move || {
                if hotreload::probe(&e) {
                    util::kill_tracked();
                    hotreload::reexec(&e);
                } else {
                    eprintln!("papershell: new binary didn't start; keeping the current one");
                }
            }));
        }

        *self.watchers.borrow_mut() = watchers;
    }

    fn reload_config(&self) {
        match config::load() {
            Ok(c) => {
                if c.workspaces != self.config.borrow().workspaces {
                    workspaces::apply(&c.workspaces);
                }
                self.audio.step.set(c.audio.step);
                let max_changed = self.audio.max.replace(c.audio.max_volume) != c.audio.max_volume;
                *self.config.borrow_mut() = c;
                if max_changed {
                    self.audio_ui.invalidate();
                }
                if let Some(c) = self.controllers.borrow().as_ref() {
                    c.refresh();
                }
                if let Some(d) = &self.drag {
                    d.set(self.config.borrow().windows.drag);
                }
                if let Some(n) = &self.network {
                    n.ctl.poke();
                }
                if let Some(b) = &self.bluetooth {
                    b.ctl.poke();
                }
                eprintln!("papershell: config reloaded");
            }
            Err(e) => eprintln!("papershell: config error, keeping previous: {e}"),
        }
    }

    pub fn workspaces_config(&self) -> crate::config::Workspaces {
        self.config.borrow().workspaces.clone()
    }

    pub fn apply_workspaces(&self) {
        workspaces::apply(&self.config.borrow().workspaces);
    }

    pub fn theme(&self) -> Theme {
        self.theme.get()
    }

    fn apply_css(&self) {
        let css = theme::css(&self.css_template.borrow(), self.theme.get().palette());
        self.provider.load_from_string(&css);
    }

    pub fn set_theme(&self, t: Theme) {
        self.theme.set(t);
        self.apply_css();
        for bar in self.bars.borrow().iter() {
            bar.set_theme(t);
        }
        self.dashboard.set_theme(t);
        theme::apply_external(t);
        if let Some(x) = self.xsettings.borrow_mut().as_mut() {
            if let Err(e) = x.publish(&crate::xsettings::for_theme(papershell_core::desktop::name(t), theme::CURSOR_THEME, theme::CURSOR_SIZE)) {
                eprintln!("papershell: xsettings: {e}");
            }
        }
        let mut state = State::load();
        state.theme = t;
        state.save();
        // Each theme remembers its own wallpapers.
        self.apply_wallpapers();
    }
}

/// (connector, x, y, width, height) of every monitor, for change detection.
fn layout(display: &gdk::Display) -> Vec<(String, i32, i32, i32, i32)> {
    let ms = display.monitors();
    let mut v: Vec<_> = (0..ms.n_items())
        .filter_map(|i| ms.item(i).and_downcast::<gdk::Monitor>())
        .map(|m| {
            let g = m.geometry();
            (m.connector().map(|c| c.to_string()).unwrap_or_default(), g.x(), g.y(), g.width(), g.height())
        })
        .collect();
    v.sort();
    v
}

/// When monitors are added, removed or rearranged (xrandr, hotplug), rebuild the
/// whole shell by exec'ing into ourselves — the same path hot reload uses.
fn watch_monitors(display: &gdk::Display) {
    let initial = layout(display);
    let pending = Rc::new(Cell::new(false));
    let d = display.clone();
    let check: Rc<dyn Fn()> = Rc::new(move || {
        if pending.replace(true) {
            return;
        }
        let (d, pending, initial) = (d.clone(), pending.clone(), initial.clone());
        // Let xrandr finish (it changes several monitors one after another).
        glib::timeout_add_local_once(Duration::from_millis(700), move || {
            pending.set(false);
            if layout(&d) == initial {
                return;
            }
            eprintln!("papershell: monitor layout changed — rebuilding");
            if let Some(exe) = hotreload::current_exe() {
                util::kill_tracked();
                hotreload::reexec(&exe);
            }
        });
    });
    let ms = display.monitors();
    let c = check.clone();
    ms.connect_items_changed(move |_, _, _, _| c());
    for i in 0..ms.n_items() {
        if let Some(m) = ms.item(i).and_downcast::<gdk::Monitor>() {
            let c = check.clone();
            m.connect_notify_local(Some("geometry"), move |_, _| c());
        }
    }
}

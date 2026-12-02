//! papershell — a Paper/Ink desktop shell for bspwm on X11.
//!
//! Usage:
//!   papershell                 start the shell (bars on every monitor)
//!   papershell theme [toggle]  switch between Paper and Ink
//!   papershell theme paper|ink|light|dark
//!   papershell panel audio|power  open/close a panel on the focused monitor
//!   papershell workspace N     focus workspace N (as numbered in the config)
//!   papershell send N          move the focused window to workspace N
//!   papershell dashboard       open/close the dashboard (Super+D)
//!   papershell launcher        open/close the launcher (Super+Space)
//!   papershell wallpaper       open/close the wallpaper picker on the focused monitor
//!   papershell workspaces      (re)create bspwm desktops from the config
//!   papershell quit            stop the running shell
//!
//! The first instance owns the desktop; later invocations are forwarded to it
//! over D-Bus (GApplication single-instance), so hotkeys are instant.

mod audio;
mod bar;
mod bspwm;
mod dashboard;
mod launcher;
mod panel;
mod picker;
mod polkit;
mod power;
mod shell;
mod wallpaper;
mod x11;
mod xsettings;

// Re-exported at the root so the modules can say `crate::theme` etc.
use papershell_core::{config, hotreload, state, theme, util, workspaces};

use std::cell::RefCell;
use std::rc::Rc;

use gtk::{gio, glib, prelude::*};

use shell::Shell;
use state::State;
use theme::Theme;

const APP_ID: &str = "dev.papershell.Shell";
const USAGE: &str = "usage: papershell [theme [toggle|paper|ink|light|dark] | panel audio|power | dashboard | launcher | wallpaper | workspace N | send N | workspaces | quit]\n";

fn main() -> glib::ExitCode {
    // Used by hot reload to check a freshly built binary actually starts.
    if std::env::args().nth(1).as_deref() == Some("probe") {
        return glib::ExitCode::SUCCESS;
    }

    let app = gtk::Application::builder()
        .application_id(APP_ID)
        .flags(gio::ApplicationFlags::HANDLES_COMMAND_LINE)
        .build();

    let shell: Rc<RefCell<Option<Rc<Shell>>>> = Rc::default();

    app.connect_command_line(move |app, cmd| {
        let args: Vec<String> = cmd
            .arguments()
            .iter()
            .skip(1)
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        let args: Vec<&str> = args.iter().map(String::as_str).collect();

        match args.as_slice() {
            [] => {
                if shell.borrow().is_none() {
                    *shell.borrow_mut() = Some(Shell::start(app));
                } else {
                    cmd.printerr_literal("papershell is already running\n");
                }
                glib::ExitCode::SUCCESS
            }
            ["theme", rest @ ..] => {
                let current = match shell.borrow().as_ref() {
                    Some(s) => s.theme(),
                    None => State::load().theme,
                };
                let next = match rest {
                    [] | ["toggle"] => current.toggled(),
                    [name] => match Theme::parse(name) {
                        Some(t) => t,
                        None => {
                            cmd.printerr_literal(USAGE);
                            return glib::ExitCode::FAILURE;
                        }
                    },
                    _ => {
                        cmd.printerr_literal(USAGE);
                        return glib::ExitCode::FAILURE;
                    }
                };
                match shell.borrow().as_ref() {
                    Some(s) => s.set_theme(next),
                    None => {
                        // Shell not running: still switch everything else.
                        theme::apply_external(next);
                        let mut st = State::load();
                        st.theme = next;
                        st.save();
                    }
                }
                glib::ExitCode::SUCCESS
            }
            ["panel", name] => {
                let ok = match shell.borrow().as_ref() {
                    Some(s) => s.toggle_panel_named(name),
                    None => {
                        cmd.printerr_literal("papershell is not running\n");
                        return glib::ExitCode::FAILURE;
                    }
                };
                if ok {
                    glib::ExitCode::SUCCESS
                } else {
                    cmd.printerr_literal(USAGE);
                    glib::ExitCode::FAILURE
                }
            }
            [verb @ ("workspace" | "send"), n] => {
                let Ok(n) = n.parse::<usize>() else {
                    cmd.printerr_literal(USAGE);
                    return glib::ExitCode::FAILURE;
                };
                let cfg = match shell.borrow().as_ref() {
                    Some(s) => s.workspaces_config(),
                    None => shell::load_config().workspaces,
                };
                match workspaces::selector(&cfg, n) {
                    Some(sel) if *verb == "workspace" => util::run(&["bspc", "desktop", "-f", &sel]),
                    Some(sel) => util::run(&["bspc", "node", "-d", &sel]),
                    None => return glib::ExitCode::FAILURE,
                }
                glib::ExitCode::SUCCESS
            }
            ["dashboard"] => {
                match shell.borrow().as_ref() {
                    Some(s) => s.toggle_dashboard(),
                    None => {
                        cmd.printerr_literal("papershell is not running\n");
                        return glib::ExitCode::FAILURE;
                    }
                }
                glib::ExitCode::SUCCESS
            }
            ["launcher"] => {
                match shell.borrow().as_ref() {
                    Some(s) => s.toggle_launcher(),
                    None => {
                        cmd.printerr_literal("papershell is not running\n");
                        return glib::ExitCode::FAILURE;
                    }
                }
                glib::ExitCode::SUCCESS
            }
            ["wallpaper"] => {
                match shell.borrow().as_ref() {
                    Some(s) => s.toggle_wallpaper_picker(),
                    None => {
                        cmd.printerr_literal("papershell is not running\n");
                        return glib::ExitCode::FAILURE;
                    }
                }
                glib::ExitCode::SUCCESS
            }
            ["workspaces"] => {
                match shell.borrow().as_ref() {
                    Some(s) => s.apply_workspaces(),
                    None => workspaces::apply(&shell::load_config().workspaces),
                }
                glib::ExitCode::SUCCESS
            }
            ["quit"] => {
                app.quit();
                glib::ExitCode::SUCCESS
            }
            _ => {
                cmd.printerr_literal(USAGE);
                glib::ExitCode::FAILURE
            }
        }
    });

    app.run()
}

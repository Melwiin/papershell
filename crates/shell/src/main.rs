//! papershell — a Paper/Ink desktop shell for bspwm on X11.
//!
//! Usage:
//!   papershell                 start the shell (bars on every monitor)
//!   papershell theme [toggle]  switch between Paper and Ink
//!   papershell theme paper|ink|light|dark
//!   papershell panel audio|network|bluetooth|power  open/close a panel on the focused monitor
//!   papershell workspace N     focus workspace N (as numbered in the config)
//!   papershell send N          move the focused window to workspace N
//!   papershell dashboard       open/close the dashboard (Super+D)
//!   papershell launcher        open/close the launcher (Super+Space)
//!   papershell wallpaper       open/close the wallpaper picker on the focused monitor
//!   papershell wallpaper set FILE [--theme paper|ink] [--monitor NAME]
//!   papershell settings [PAGE] open the settings app
//!   papershell restart         restart the running shell in place
//!   papershell notify TITLE [BODY] …  make a notification (`notify --help`)
//!   papershell notify test     ready-made notifications to try
//!   papershell notifications   open/close the hub; list | clear | close ID | act ID ACTION | dnd [on|off|toggle]
//!   papershell network         open/close the network panel; status | list | wifi on|off | connect NAME | …
//!   papershell bluetooth       open/close the Bluetooth panel; status | list | on | off | connect NAME | …
//!   papershell displays        what's connected, and what papershell would do
//!   papershell workspaces      (re)create bspwm desktops from the config
//!   papershell quit            stop the running shell
//!
//! The first instance owns the desktop; later invocations are forwarded to it
//! over D-Bus (GApplication single-instance), so hotkeys are instant.

mod audio;
mod bar;
mod bluetooth;
mod bspwm;
mod connections;
mod controller;
mod dashboard;
mod display_cards;
mod display_popup;
mod displays;
mod drag;
mod drives;
mod hotplug;
mod launcher;
mod network;
mod notifications;
mod panel;
mod parts;
mod picker;
mod polkit;
mod power;
mod shell;
#[cfg(test)]
mod test_ui;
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
const USAGE: &str = "usage: papershell [theme [toggle|paper|ink|light|dark] | panel audio|network|bluetooth|power | dashboard | launcher | wallpaper [set FILE [--theme paper|ink] [--monitor NAME]] | settings [PAGE] | notify … | notifications … | network … | bluetooth … | displays … | restart | workspace N | send N | workspaces | quit]\n";

fn main() -> glib::ExitCode {
    // Used by hot reload to check a freshly built binary actually starts.
    if std::env::args().nth(1).as_deref() == Some("probe") {
        return glib::ExitCode::SUCCESS;
    }

    // Needs no running shell (nor GTK) — except for windows to identify screens.
    let args: Vec<String> = std::env::args().skip(1).collect();
    let word = |i: usize| args.get(i).map(String::as_str);
    if word(0) == Some("displays") && !matches!(word(1), Some("identify" | "popup")) {
        return glib::ExitCode::from(displays::run(&args[1..]));
    }

    // A client of the running notification service.
    if word(0) == Some("notify") {
        return glib::ExitCode::from(notifications::cli::run(&args[1..]));
    }

    // What `papershell workspaces` would do, without doing it.
    if word(0) == Some("workspaces") && word(1) == Some("--plan") {
        let ops = workspaces::dry_run(&shell::load_config().workspaces);
        println!("{}", if ops.is_empty() { "Nothing to do.".to_owned() } else { ops.join("\n") });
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
            ["wallpaper", "set", file, opts @ ..] => {
                let (mut theme, mut monitor) = (None, None);
                for o in opts.chunks(2) {
                    match o {
                        ["--theme", t] if Theme::parse(t).is_some() => theme = Theme::parse(t),
                        ["--monitor", m] => monitor = Some(*m),
                        _ => {
                            cmd.printerr_literal(USAGE);
                            return glib::ExitCode::FAILURE;
                        }
                    }
                }
                let Some(s) = shell.borrow().clone() else {
                    cmd.printerr_literal("papershell is not running\n");
                    return glib::ExitCode::FAILURE;
                };
                // Relative to the caller's directory, not the shell's.
                let path = cmd.create_file_for_arg(file).path().unwrap_or_default();
                match s.set_wallpaper(&path, theme, monitor) {
                    Ok(()) => glib::ExitCode::SUCCESS,
                    Err(e) => {
                        cmd.printerr_literal(&format!("{e}\n"));
                        glib::ExitCode::FAILURE
                    }
                }
            }
            ["notifications", rest @ ..] => {
                let Some(s) = shell.borrow().clone() else {
                    cmd.printerr_literal("papershell is not running\n");
                    return glib::ExitCode::FAILURE;
                };
                match notifications::command(&s, rest) {
                    Ok(text) => {
                        cmd.print_literal(&text);
                        glib::ExitCode::SUCCESS
                    }
                    Err(e) => {
                        cmd.printerr_literal(&format!("{e}\n"));
                        glib::ExitCode::FAILURE
                    }
                }
            }
            [what @ ("network" | "bluetooth"), rest @ ..] => {
                let Some(s) = shell.borrow().clone() else {
                    cmd.printerr_literal("papershell is not running\n");
                    return glib::ExitCode::FAILURE;
                };
                let r = match *what {
                    "network" => connections::cli::network(&s, rest),
                    _ => connections::cli::bluetooth(&s, rest),
                };
                match r {
                    Ok(text) => {
                        cmd.print_literal(&text);
                        glib::ExitCode::SUCCESS
                    }
                    Err(e) => {
                        cmd.printerr_literal(&format!("{e}\n"));
                        glib::ExitCode::FAILURE
                    }
                }
            }
            ["displays", "popup"] => {
                let Some(s) = shell.borrow().clone() else {
                    cmd.printerr_literal("papershell is not running\n");
                    return glib::ExitCode::FAILURE;
                };
                s.toggle_display_popup();
                glib::ExitCode::SUCCESS
            }
            ["displays", "identify"] => {
                if shell.borrow().is_none() {
                    cmd.printerr_literal("papershell is not running\n");
                    return glib::ExitCode::FAILURE;
                }
                display_cards::identify(app);
                glib::ExitCode::SUCCESS
            }
            ["settings", page @ ..] if page.len() <= 1 => {
                util::open_settings(page.first().copied());
                glib::ExitCode::SUCCESS
            }
            ["restart"] => {
                if shell.borrow().is_none() {
                    cmd.printerr_literal("papershell is not running\n");
                    return glib::ExitCode::FAILURE;
                }
                // After the reply has gone out.
                glib::timeout_add_local_once(std::time::Duration::from_millis(150), || {
                    if let Some(exe) = hotreload::current_exe() {
                        util::kill_tracked();
                        hotreload::reexec(&exe);
                    }
                });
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

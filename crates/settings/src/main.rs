//! papershell settings — a normal window, separate from the shell.
//!
//! Usage: papershell-settings [page]   (appearance, workspaces, launcher, …)
//!
//! Edits `config.toml` (comments and layout survive); the running shell applies
//! changes the moment the file is saved. Theme and wallpapers belong to the
//! shell, so those go through `papershell theme` / `papershell wallpaper set`.

mod app;
mod live;
mod pages;
mod shell;
mod store;
#[cfg(test)]
mod ui_test;
mod widgets;

use gtk::{gio, glib, prelude::*};

const APP_ID: &str = "dev.papershell.Settings";

fn main() -> glib::ExitCode {
    // Before we become the single instance: a typo must not get in the way of
    // the next start.
    if let Some(arg) = std::env::args().nth(1) {
        if pages::Page::parse(&arg).is_none() {
            let names: Vec<String> = pages::Page::ALL.iter().map(|p| p.title().to_lowercase()).collect();
            eprintln!("no page called {arg:?} — there is: {}", names.join(", "));
            return glib::ExitCode::FAILURE;
        }
    }
    // WM_CLASS — not "papershell", which picom treats as shell popups.
    glib::set_prgname(Some("papershell-settings"));
    glib::set_application_name("papershell settings");
    // Single instance: a second start focuses the open window (and its page).
    // Dev: run a second, separate copy (e.g. against a throwaway config).
    let id = std::env::var("PAPERSHELL_SETTINGS_ID").unwrap_or_else(|_| APP_ID.into());
    let app = gtk::Application::builder()
        .application_id(id)
        .flags(gio::ApplicationFlags::HANDLES_COMMAND_LINE)
        .build();
    app.connect_command_line(|app, cmd| {
        let page = cmd.arguments().get(1).and_then(|a| pages::Page::parse(&a.to_string_lossy()));
        app::open(app, page);
        glib::ExitCode::SUCCESS
    });
    app.run()
}

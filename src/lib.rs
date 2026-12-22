//! Tables: a small, quick spreadsheet.

#![forbid(unsafe_code)]

mod actions;
#[cfg(unix)]
mod agent;
mod app;
#[cfg(unix)]
mod connect;
mod edit;
mod engine;
#[cfg(not(target_arch = "wasm32"))]
mod file;
mod grid;
#[cfg(unix)]
mod mcp;
mod samples;
mod store;
mod swipe;
#[cfg(not(target_arch = "wasm32"))]
mod sync;
mod theme;
mod ui;
#[cfg(test)]
mod ui_tests;
#[cfg(unix)]
mod update;

use app::App;
use rune::{AppSpec, Titlebar, Tx};
#[cfg(not(target_arch = "wasm32"))]
use rune::{MenuItem, Shortcut};

fn spec(init: fn() -> App) -> AppSpec<App> {
    AppSpec {
        min_size: Some((720.0, 420.0)),
        families: if cfg!(target_os = "macos") {
            ("system-ui", "ui-monospace")
        } else {
            ("Inter", "ui-monospace")
        },
        poll: Some(App::poll),
        on_key: Some(App::key),
        ..AppSpec::new("Tables", (1180.0, 760.0), init, ui::view)
    }
}

fn build(init: fn() -> App) -> rune::App<App> {
    let app = rune::App::new(spec(init))
        .titlebar(Titlebar::new(ui::BAR_H))
        .on_popup_menu(|s: &mut App, request, _| s.menu = Some(request))
        .on_close(leave)
        .on_quit(leave);
    #[cfg(not(target_arch = "wasm32"))]
    let app = menus().into_iter().fold(app, rune::App::menu_item);
    // Files opened from Finder, or dropped on the Dock icon.
    #[cfg(not(target_arch = "wasm32"))]
    let app = app.on_open_files(|s: &mut App, paths, tx| {
        for path in paths {
            s.open_csv(path, tx);
        }
    });
    app
}

/// Keeps everything typed so far before the window goes.
fn leave(s: &mut App, tx: &mut Tx) {
    s.settle(tx);
    #[cfg(not(target_arch = "wasm32"))]
    s.flush();
}

/// The Mac menu bar. Undo, Cut, Copy, Paste and Select All are in the standard Edit menu, which
/// sends the same keys the grid listens for.
#[cfg(not(target_arch = "wasm32"))]
fn menus() -> Vec<MenuItem<App>> {
    macro_rules! item {
        ($menu:literal, $title:literal, $id:literal) => {
            MenuItem::new($title, |s: &mut App, tx: &mut Tx| {
                s.command($id, tx);
            })
            .id($id)
            .menu($menu)
        };
        ($menu:literal, $title:literal, $id:literal, $keys:literal) => {{
            let item = item!($menu, $title, $id);
            match $keys.parse::<Shortcut>() {
                Ok(keys) => item.key_equivalent(keys),
                Err(_) => item,
            }
        }};
    }
    let items = vec![
        item!("File", "New Table", "new", "cmd+n"),
        item!("File", "Open CSV…", "open-csv", "cmd+o"),
        item!("File", "Save", "save-csv", "cmd+s"),
        item!("File", "Save As…", "save-as", "cmd+shift+s"),
        item!("File", "Export CSV…", "export", "cmd+shift+e"),
        MenuItem::separator().menu("File"),
        item!("File", "Keep Tables in Folder…", "folder"),
        item!("File", "Connect Claude or ChatGPT…", "agents"),
        item!("Format", "Bold", "bold", "cmd+b"),
        item!("Format", "Italic", "italic", "cmd+i"),
        MenuItem::separator().menu("Format"),
        item!("Format", "Automatic", "auto"),
        item!("Format", "Number", "number"),
        item!("Format", "Currency", "currency"),
        item!("Format", "Percent", "percent"),
        item!("Format", "Date", "date"),
        item!("Format", "Plain Text", "text"),
        item!("Table", "Insert Row Above", "row-above"),
        item!("Table", "Insert Row Below", "row-below"),
        item!("Table", "Insert Column Before", "col-left"),
        item!("Table", "Insert Column After", "col-right"),
        MenuItem::separator().menu("Table"),
        item!("Table", "Delete Rows", "delete-rows"),
        item!("Table", "Delete Columns", "delete-cols"),
        MenuItem::separator().menu("Table"),
        item!("Table", "Sort Ascending", "sort-up"),
        item!("Table", "Sort Descending", "sort-down"),
        item!("Table", "Fill Down", "fill-down", "cmd+d"),
        item!("Table", "Fill Right", "fill-right", "cmd+r"),
        item!("View", "Show or Hide Sidebar", "sidebar", "cmd+\\"),
    ];
    #[cfg(unix)]
    if cfg!(target_os = "macos") {
        // Without a menu named, it goes under About in the app's own.
        let updates = MenuItem::new("Check for Updates…", |s: &mut App, _| s.updates.check());
        return std::iter::once(updates).chain(items).collect();
    }
    items
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen::prelude::wasm_bindgen(start))]
pub fn start() {
    let app = build(App::launch);
    #[cfg(not(target_arch = "wasm32"))]
    let app = {
        let handle = app.handle();
        app.on_ready(move |_| {
            sync::start(handle.clone());
            #[cfg(unix)]
            {
                mcp::listen(handle.clone());
                connect::start(handle.clone());
                if cfg!(target_os = "macos") {
                    update::start(handle.clone());
                }
            }
        })
    };
    #[cfg(unix)]
    let app = {
        if std::env::args().any(|a| a == mcp::BEHIND) {
            app.open_inactive()
        } else {
            app
        }
    };
    app.run();
}

/// Serves Tables to a local agent over standard input and output.
#[cfg(unix)]
pub fn serve_mcp() {
    mcp::serve();
}

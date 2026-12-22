//! The window around the grid: the list of tables, the toolbar, the formula bar, and what floats
//! over them.

use rune::{
    Align, Color, Cx, El, Icon, LocalTime, PointerPress, PopupItem, PopupMenu, ScrollSpec, Side,
    Spring, Tx, col, el, icon, row, text, text_input,
};
use rune_kit::{Kit, Menu, MenuMetrics, ScrollBar};

use crate::actions;
use crate::app::{App, Popover, now_ms, now_serial};
use crate::edit::Place;
use crate::engine::tailwind::HUES;
use crate::engine::{Calc, Cell, Format, HAlign, Pos, Tint, Value, date, value};
use crate::grid;
use crate::store::{self, Doc};
use crate::swipe;
use crate::theme::{PACE, Theme, font, icons, theme};

pub const BAR_H: f32 = 52.0;
const SIDEBAR_W: f32 = 248.0;
const LIST_PAD: f32 = 10.0;
/// How wide a table's row in the list is.
pub const ENTRY_W: f32 = SIDEBAR_W - 2.0 * LIST_PAD;

pub fn view(app: &App, cx: &mut Cx<App>) -> El {
    // Presses in the toolbar leave the keyboard with the grid.
    cx.keyboard_focus_only();
    let dark = cx.system_dark();
    let t = theme(dark);
    let mut kit = Kit::neutral(dark);
    kit.c.bg_accent = t.accent;
    kit.metrics.menu = Some(MenuMetrics {
        padding: 4.0,
        separator_above: 4.0,
        separator_below: 4.0,
        fill: Some(t.panel),
        ..MenuMetrics::kit(&kit)
    });
    let hair = if cx.env().scale >= 1.5 { 0.5 } else { 1.0 };
    let lights = cx.titlebar_inset();

    let main = col()
        .key("main")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .fill(t.bg)
        .child(toolbar(app, &t, if app.sidebar { 0.0 } else { lights }))
        .child(formula_bar(app, &t, hair))
        .child(grid::view(app, &t, &kit, hair));
    let mut root = row()
        .w_full()
        .h_full()
        .fill(t.bg)
        .on_paste(|s: &mut App, text: &str, tx: &mut Tx| s.paste(text, tx));
    if app.sidebar {
        root = root.child(sidebar(app, &t, &kit, hair, lights));
    }
    root = root.child(main);
    if let Some(pill) = summary(app, &t) {
        root = root.child(pill);
    }
    if app.editing.is_some() {
        root = root.children(assist(app, &t));
    }
    if let Some(p) = app.popover {
        root = root.child(
            el().key("popover-scrim")
                .absolute(0.0, 0.0)
                .w_full()
                .h_full()
                .hover_passes_below()
                .on_press(|s: &mut App| s.popover = None),
        );
        root = root.child(match p {
            #[cfg(unix)]
            Popover::Agents => agents(app, &t, hair),
            Popover::TextColor | Popover::Fill => palette(app, &t, p),
        });
        if app.more_colors && matches!(p, Popover::TextColor | Popover::Fill) {
            root = root.child(tailwind(app, &t, p));
        }
    }
    if let Some(req) = &app.menu {
        let mut layer = Vec::new();
        Menu::from_popup_menu(
            "menu",
            req,
            |s: &mut App, picked: Option<&str>, tx: &mut Tx| {
                s.menu = None;
                tx.resolve_popup_menu(picked);
            },
        )
        .build(&kit, &mut layer);
        root = root.children(layer);
    }
    root.time_scale(PACE)
}

fn button(t: &Theme, key: &str, label: &str) -> El {
    el().key(key.to_string())
        .role("button")
        .label(label.to_string())
        .help(label.to_string())
        .focusable(true)
        .h(28.0)
        .min_w(28.0)
        .center()
        .radius(7.0)
        .hover(t.hover)
        .press(t.press)
}

fn icon_button(t: &Theme, key: &str, label: &str, glyph: &'static Icon, on: bool) -> El {
    let b =
        button(t, key, label).child(icon(glyph, 18.0).color(if on { t.accent } else { t.muted }));
    if on { b.fill(t.accent.alpha(0.13)) } else { b }
}

fn command(id: &'static str) -> impl Fn(&mut App, &mut Tx) {
    move |s, tx| {
        s.command(id, tx);
    }
}

fn open_menu(tx: &mut Tx, menu: PopupMenu, anchor: &str) {
    tx.popup_menu(menu, anchor, |s: &mut App, id, tx| {
        if let Some(id) = id {
            s.command(id, tx);
        }
    });
}

// The list of tables

fn sidebar(app: &App, t: &Theme, kit: &Kit, hair: f32, lights: f32) -> El {
    let top = row()
        .w_full()
        .h(BAR_H)
        .items_center()
        .pl(if lights > 0.0 { lights + 8.0 } else { 18.0 })
        .pr(12.0)
        .gap(2.0)
        .window_drag()
        .child(if lights > 0.0 {
            el().grow(1.0)
        } else {
            text("Tables")
                .font(font(15.0, 600.0))
                .color(t.text)
                .grow(1.0)
        })
        .child(
            icon_button(t, "hide-sidebar", "Hide Sidebar", &icons::SIDEBAR, false)
                .on_press(command("sidebar")),
        )
        .child(icon_button(t, "new", "New Table", &icons::COMPOSE, false).on_press(command("new")));

    let query = &app.search.text;
    let mut search = row()
        .mx(12.0)
        .mb(8.0)
        .h(30.0)
        .px(8.0)
        .gap(6.0)
        .items_center()
        .radius(8.0)
        .fill(t.field)
        .child(icon(&icons::SEARCH, 15.0).color(t.muted))
        .child(
            text_input(&app.search, font(13.0, 400.0))
                .key("search")
                .label("Search tables")
                .placeholder("Search", t.muted)
                .single_line()
                .color(t.text)
                .caret(t.accent, t.accent.alpha(0.25))
                .align_y(Align::Center)
                .no_focus_ring()
                .grow(1.0)
                .h_full()
                .on_edit(|s: &mut App| &mut s.search)
                .on_submit(|s: &mut App, tx| {
                    let first = s.listed().next().map(|d| d.id.clone());
                    if let Some(id) = first {
                        s.select_doc(&id, tx);
                    }
                }),
        );
    if !query.is_empty() {
        search = search.child(
            el().key("clear-search")
                .role("button")
                .label("Clear search")
                .size(18.0, 18.0)
                .center()
                .radius(9.0)
                .hover(t.hover)
                .child(icon(&icons::CLOSE, 13.0).color(t.muted))
                .on_press(|s: &mut App| s.search.clear()),
        );
    }

    let open = &app.doc().id;
    let today = today();
    let rows: Vec<El> = if app.showing_deleted {
        let now = now_ms();
        (app.deleted.iter())
            .filter(|g| app.listed().any(|d| d.id == g.doc.id))
            .map(|g| deleted_entry(app, t, &g.doc, store::KEEP_MS - (now - g.at)))
            .collect()
    } else {
        (app.listed())
            .map(|d| entry(app, t, d, d.id == *open, today))
            .collect()
    };
    let mut list = col()
        .key("list")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .px(LIST_PAD)
        .pb(12.0)
        .gap(2.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        });
    list = if rows.is_empty() {
        list.child(
            text("No matches")
                .font(font(13.0, 400.0))
                .color(t.muted)
                .align(Align::Center)
                .w_full()
                .mt(24.0),
        )
    } else {
        list.children(rows)
    };

    let mut bottom = row().mx(LIST_PAD).mb(8.0).gap(2.0).items_center();
    #[cfg(not(target_arch = "wasm32"))]
    {
        bottom = bottom.child(storage(app, t).grow(1.0).min_w(0.0));
    }
    #[cfg(target_arch = "wasm32")]
    {
        bottom = bottom.child(el().grow(1.0));
    }
    if !app.deleted.is_empty() {
        let on = app.showing_deleted;
        let count = app.deleted.len().to_string();
        // Tinted like the toolbar's buttons that are on.
        let ink = if on { t.accent } else { t.muted };
        let mut deleted = footer_button(
            t,
            "recently-deleted",
            "Recently Deleted",
            &icons::TRASH,
            count,
            ink,
        )
        .help("Recently Deleted")
        .on_press(command("deleted"));
        if on {
            deleted = deleted.checked(true).fill(selected_fill(t));
        }
        bottom = bottom.child(deleted);
    }
    #[cfg(unix)]
    let footer = [
        update_button(app, t).map(|b| b.mx(LIST_PAD)),
        agents_button(app, t).map(|b| b.mx(LIST_PAD)),
        Some(bottom),
    ];
    #[cfg(not(unix))]
    let footer = [Some(bottom)];
    let footer = footer.into_iter().flatten();
    row()
        .key("sidebar")
        .w(SIDEBAR_W)
        .h_full()
        .fill(t.sidebar)
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .h_full()
                .child(top)
                .child(search)
                .children(app.showing_deleted.then(|| deleted_head(t)))
                .child(list.scroll_bar(kit))
                .children(footer),
        )
        .child(el().w(hair).h_full().fill(t.edge))
}

fn footer_button(
    t: &Theme,
    key: &str,
    label: &str,
    glyph: &'static Icon,
    shown: String,
    ink: Color,
) -> El {
    row()
        .key(key.to_string())
        .role("button")
        .label(label.to_string())
        .focusable(true)
        .h(28.0)
        .px(8.0)
        .gap(7.0)
        .items_center()
        .radius(6.0)
        .hover(t.hover)
        .child(icon(glyph, 15.0).color(ink))
        .child(text(shown).font(font(12.0, 400.0)).color(ink))
}

/// Offers a newer version once there is one.
#[cfg(unix)]
fn update_button(app: &App, t: &Theme) -> Option<El> {
    let version = app.updates.available.as_ref()?;
    let shown = if app.updates.installing {
        "Updating…".into()
    } else {
        format!("Update to {version}")
    };
    Some(
        footer_button(
            t,
            "update",
            &shown,
            &icons::DOWNLOAD,
            shown.clone(),
            t.accent,
        )
        .on_press(|s: &mut App| s.updates.install()),
    )
}

/// Offers to connect the apps with agents found on this Mac. Without one there is nothing to offer.
#[cfg(unix)]
fn agents_button(app: &App, t: &Theme) -> Option<El> {
    let agents = &app.connect.agents;
    let on: Vec<&str> = (agents.iter().filter(|a| a.is_connected()))
        .map(|a| a.kind.name())
        .collect();
    let shown = if on.is_empty() {
        let found: Vec<&str> = agents.iter().map(|a| a.kind.name()).collect();
        format!("Connect {}", found.join(" or "))
    } else {
        format!("{} connected", on.join(" and "))
    };
    (!agents.is_empty()).then(|| {
        footer_button(t, "agents", &shown, &icons::SPARK, shown.clone(), t.muted)
            .on_press(command("agents"))
    })
}

/// Where the tables are kept, and the way to change it.
#[cfg(not(target_arch = "wasm32"))]
fn storage(app: &App, t: &Theme) -> El {
    let place = app.place();
    let glyph = if app.link.dir.is_some() {
        &icons::CLOUD
    } else {
        &icons::LAPTOP
    };
    let mut line = footer_button(t, "storage", "Where tables are kept", glyph, place, t.muted);
    if let Some(trouble) = &app.link.trouble {
        line = line.help(trouble.clone()).child(
            text(trouble.clone())
                .font(font(12.0, 400.0))
                .color(t.danger)
                .truncate()
                .grow(1.0)
                .min_w(0.0),
        );
    }
    line.on_press(|s: &mut App, tx: &mut Tx| {
        tx.popup_menu(s.place_menu(), "storage", |s: &mut App, id, tx| {
            if let Some(id) = id {
                s.pick_place(id, tx);
            }
        });
    })
}

/// The fill of the open table's row in the list.
fn selected_fill(t: &Theme) -> Color {
    t.accent.alpha(if t.dark { 0.28 } else { 0.18 })
}

fn entry(app: &App, t: &Theme, d: &Doc, open: bool, today: f64) -> El {
    let title = if open {
        app.title.text.trim()
    } else {
        d.title.as_str()
    };
    let title = if title.is_empty() { "Untitled" } else { title };
    let (id, menu_id) = (d.id.clone(), d.id.clone());
    let preview = preview(app, d, open);
    let e = col()
        .key(format!("table-{}", d.id))
        .role("button")
        .label(format!("{title}, {preview}"))
        .focusable(true)
        .w_full()
        .px(10.0)
        .py(8.0)
        .gap(2.0)
        .radius(8.0)
        .on_press(move |s: &mut App, tx: &mut Tx| {
            if s.swipe.is_open(&id) {
                s.swipe.close();
            } else {
                s.select_doc(&id, tx);
            }
        })
        .on_secondary_press(move |_: &mut App, at: PointerPress, tx: &mut Tx| {
            let id = menu_id.clone();
            let menu = PopupMenu::new()
                .item(PopupItem::new("duplicate", "Duplicate"))
                .separator()
                .item(PopupItem::new("delete", "Delete").destructive(true));
            tx.popup_menu(menu, at, move |s: &mut App, picked, tx| match picked {
                Some("duplicate") => s.duplicate_doc(&id, tx),
                Some("delete") => s.delete_doc(&id, tx),
                _ => {}
            });
        })
        .child(text(title).font(font(13.0, 600.0)).color(t.text).truncate())
        .child(
            row()
                .w_full()
                .gap(6.0)
                .child(
                    text(when(d.modified, today))
                        .font(font(12.0, 400.0))
                        .color(t.text),
                )
                .child(
                    text(preview)
                        .font(font(12.0, 400.0))
                        .color(if open { t.secondary } else { t.muted })
                        .truncate()
                        .grow(1.0),
                ),
        );
    let e = if open {
        e.fill(selected_fill(t))
    } else {
        e.hover(t.hover)
    };
    swipeable(app, d, e)
}

/// What can be done to a deleted table, from its menu or its swipe.
fn deleted_menu() -> PopupMenu {
    PopupMenu::new()
        .item(PopupItem::new("recover", "Recover"))
        .separator()
        .item(PopupItem::new("purge", "Delete Permanently").destructive(true))
}

fn deleted_pick(s: &mut App, id: &str, picked: Option<&str>, tx: &mut Tx) {
    match picked {
        Some("recover") => s.restore(id, tx),
        Some("purge") => purge_asking(s, id, tx),
        _ => {}
    }
}

/// Deletes a deleted table for good once the person says so, as Notes asks. Where there is no
/// native alert to ask with, as in tests and browsers, it deletes straight away.
fn purge_asking(s: &mut App, id: &str, tx: &mut Tx) {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let answer =
            rune::MessageDialog::new("Are you sure you want to delete the table permanently?")
                .detail("You cannot undo this action.")
                .button(rune::MessageButton::default_action("Delete"))
                .button(rune::MessageButton::cancel("Cancel"))
                .try_show();
        if answer.is_supported() && answer.clicked() != Some(0) {
            return;
        }
    }
    s.purge(id, tx);
}

/// Above the deleted tables: what they are, and how long they're kept.
fn deleted_head(t: &Theme) -> El {
    col()
        .w_full()
        .px(2.0 * LIST_PAD)
        .pt(2.0)
        .pb(8.0)
        .gap(2.0)
        .child(
            text("Recently Deleted")
                .font(font(15.0, 600.0))
                .color(t.text),
        )
        .child(
            text("Deleted for good after 30 days.")
                .font(font(12.0, 400.0))
                .color(t.muted)
                .wrap(),
        )
}

/// A deleted table in the list, with how long it has left.
fn deleted_entry(app: &App, t: &Theme, d: &Doc, left_ms: i64) -> El {
    let title = if d.title.is_empty() {
        "Untitled"
    } else {
        d.title.as_str()
    };
    let days = (left_ms.max(0) + 86_399_999) / 86_400_000;
    let left = if days == 1 {
        "1 day left".into()
    } else {
        format!("{days} days left")
    };
    let preview = preview(app, d, false);
    let (id, menu_id, key) = (d.id.clone(), d.id.clone(), format!("table-{}", d.id));
    let e = col()
        .key(key.clone())
        .role("button")
        .label(format!("{title}, {left}, {preview}"))
        .focusable(true)
        .w_full()
        .px(10.0)
        .py(8.0)
        .gap(2.0)
        .radius(8.0)
        .hover(t.hover)
        .on_press(move |s: &mut App, tx: &mut Tx| {
            if s.swipe.is_open(&id) {
                s.swipe.close();
                return;
            }
            let id = id.clone();
            tx.popup_menu(
                deleted_menu(),
                key.clone(),
                move |s: &mut App, picked, tx| {
                    deleted_pick(s, &id, picked, tx);
                },
            );
        })
        .on_secondary_press(move |_: &mut App, at: PointerPress, tx: &mut Tx| {
            let id = menu_id.clone();
            tx.popup_menu(deleted_menu(), at, move |s: &mut App, picked, tx| {
                deleted_pick(s, &id, picked, tx);
            });
        })
        .child(text(title).font(font(13.0, 600.0)).color(t.text).truncate())
        .child(
            row()
                .w_full()
                .gap(6.0)
                .child(text(left).font(font(12.0, 400.0)).color(t.text))
                .child(
                    text(preview)
                        .font(font(12.0, 400.0))
                        .color(t.muted)
                        .truncate()
                        .grow(1.0),
                ),
        );
    swipeable(app, d, e)
}

/// A row in the list with buttons waiting at its right edge, which a swipe to the left uncovers
/// in place, as in Notes. Past them Delete stretches, and in the list of tables a long swipe
/// deletes: the other button dims and the trash slides to Delete's left end to say so.
fn swipeable(app: &App, d: &Doc, row_el: El) -> El {
    let deleted = app.showing_deleted;
    let x = app.swipe.offset(&d.id);
    let shown = app.swipe.is_open(&d.id);
    let armed = app.swipe.is_armed(&d.id);
    let uncovered = (-x).max(0.0);
    let delete_w = (uncovered - swipe::BUTTON_W).max(swipe::BUTTON_W);
    // Delete sits against the right edge, and the other button left of it.
    let button = |name: &str, glyph, face: u32, act: fn(&mut App, &str, &mut Tx)| {
        let id = d.id.clone();
        let (w, from) = match name {
            "Delete" => (delete_w, 0.0),
            _ => (swipe::BUTTON_W, swipe::BUTTON_W),
        };
        // A circle grows and fades in as the row slides off its place.
        let grown = ((uncovered - from - 8.0) / (swipe::BUTTON_W - 16.0)).clamp(0.0, 1.0);
        let pill = w - swipe::BUTTON_W + swipe::CIRCLE;
        let mut face = row()
            .key(format!("{name}-{id}"))
            .role("button")
            .label(name.to_string())
            .help(name.to_string())
            .w(pill)
            .h(swipe::CIRCLE)
            .items_center()
            .radius(swipe::CIRCLE / 2.0)
            .fill(Color::srgb(face))
            .press(Color::srgba(0x0000_0026))
            .scale(grown)
            .opacity(grown)
            .child(icon(glyph, 16.0).color(Color::srgb(0xFF_FFFF)))
            .on_press(move |s: &mut App, tx: &mut Tx| act(s, &id, tx));
        // The glyph sits where it would in a circle at the pill's left end once armed.
        face = face.pl(if armed && from == 0.0 {
            (swipe::CIRCLE - 16.0) / 2.0
        } else {
            (pill - 16.0) / 2.0
        });
        if armed && from > 0.0 {
            face = face.opacity(grown * 0.5);
        }
        row().w(w).h_full().center().child(face)
    };
    let (first, last) = if deleted {
        (
            button("Recover", &icons::RECOVER, 0x00_7AFF, App::restore),
            button("Delete", &icons::TRASH, 0xFF_3B30, purge_asking),
        )
    } else {
        (
            button("Duplicate", &icons::COPY, 0x8E_8E93, App::duplicate_doc),
            button("Delete", &icons::TRASH, 0xFF_3B30, App::delete_doc),
        )
    };
    // The buttons keep their places against the right edge, cut to what the row has uncovered.
    let tray_w = swipe::BUTTON_W + delete_w;
    let tray = row()
        .absolute(uncovered - tray_w, 0.0)
        .w(tray_w)
        .h_full()
        .child(first)
        .child(last);
    let mut buttons = el()
        .absolute(ENTRY_W - uncovered, 0.0)
        .w(uncovered)
        .h_full()
        .clip_soft(0.0)
        .child(tray);
    if !shown {
        buttons = buttons.a11y_hidden();
    }
    let id = d.id.clone();
    el().key(format!("row-of-{}", d.id))
        .w_full()
        .clip_soft(0.0)
        .on_wheel(move |s: &mut App, ev, tx| s.swipe_wheel(&id, !deleted, ev, tx))
        .child(row_el.offset(x, 0.0))
        .child(buttons)
}

/// The first words in a table, under its title in the list.
fn preview(app: &App, d: &Doc, open: bool) -> String {
    let words = grid_words(app, d, open);
    if words.is_empty() {
        "Empty table".into()
    } else {
        words.join(", ")
    }
}

/// What the first cells of column A show, formulas included.
fn grid_words(app: &App, d: &Doc, open: bool) -> Vec<String> {
    let sheet = &d.sheet;
    let first = u32::from(sheet.header);
    let cells: Vec<Pos> = (first..sheet.used().1.min(first + 8))
        .map(|r| Pos::new(0, r))
        .collect();
    // Only the open table has results; another needs its own only when formulas fill column A.
    let own;
    let calc = if open {
        Some(&app.calc)
    } else if cells
        .iter()
        .any(|p| sheet.cell(*p).is_some_and(Cell::is_formula))
    {
        own = {
            let mut c = Calc::default();
            c.run(sheet, now_serial());
            c
        };
        Some(&own)
    } else {
        None
    };
    cells
        .into_iter()
        .map(|p| calc.map_or_else(|| sheet.input(p).to_string(), |c| c.display(sheet, p)))
        .filter(|s| !s.trim().is_empty())
        .take(3)
        .collect()
}

fn local_serial(ms: i64) -> f64 {
    let l = LocalTime::at(ms);
    date::serial(i64::from(l.year), i64::from(l.month), i64::from(l.day))
}

fn today() -> f64 {
    local_serial(now_ms())
}

/// The time today, then Yesterday, the weekday, and the date, as Notes dates its list.
fn when(ms: i64, today: f64) -> String {
    let day = local_serial(ms);
    match (today - day) as i64 {
        ..=0 => {
            let l = LocalTime::at(ms);
            format!(
                "{}:{:02} {}",
                (l.hour + 11) % 12 + 1,
                l.minute,
                if l.hour < 12 { "AM" } else { "PM" }
            )
        }
        1 => "Yesterday".into(),
        2..=6 => date::pattern(day, "dddd").unwrap_or_default(),
        _ => date::pattern(day, "m/d/yy").unwrap_or_default(),
    }
}

// The toolbar

fn toolbar(app: &App, t: &Theme, lights: f32) -> El {
    let style = app.style();
    let computed = app.calc.values().get(&app.sel().active);
    let align = style.align.or(computed.map(|c| match c.value {
        Value::Num(_) => HAlign::Right,
        Value::Bool(_) | Value::Err(_) => HAlign::Center,
        _ => HAlign::Left,
    }));
    let mut left = row().grow(1.0).min_w(0.0).items_center().gap(8.0);
    if !app.sidebar {
        left = left.child(
            icon_button(t, "show-sidebar", "Show Sidebar", &icons::SIDEBAR, false)
                .on_press(command("sidebar")),
        );
    }
    // The title hugs the name, as Contacts does, so the empty toolbar beside it drags the window.
    // A field fit to its text leaves no room for the caret after the last letter and scrolls
    // the name aside to make some, so a hidden copy of the name, or of the placeholder when
    // it's empty, one caret wider, sets the width instead.
    let shown_title = if app.title.text.is_empty() { "Untitled" } else { app.title.text.as_str() };
    let title_width = text(shown_title)
        .font(font(15.0, 600.0))
        .truncate()
        .color(Color::TRANSPARENT)
        .pl(6.0)
        .pr(6.0 + 2.0)
        .h(0.0)
        .a11y_hidden();
    left = left.child(col().min_w(0.0).max_w(320.0).child(title_width).child(
        text_input(&app.title, font(15.0, 600.0))
            .key("title")
            .label("Table name")
            .placeholder("Untitled", t.faint)
            .single_line()
            .color(t.text)
            .caret(t.accent, t.accent.alpha(0.25))
            .align_y(Align::Center)
            .no_focus_ring()
            .h(28.0)
            .px(6.0)
            .radius(6.0)
            .hover(t.hover)
            .w_full()
            .on_edit(|s: &mut App| &mut s.title)
            .on_submit(|s: &mut App, tx| {
                s.rename(tx);
                tx.blur();
            })
            .on_focus_change(|s: &mut App, on, tx| {
                if !on {
                    s.rename(tx);
                }
            }),
    ));

    #[cfg(not(target_arch = "wasm32"))]
    {
        let status = app.notice.clone().or_else(|| {
            let file = app.doc().file.as_ref()?;
            let edited = if file.edited { " — Edited" } else { "" };
            Some(format!("{}{edited}", file.name()))
        });
        if let Some(status) = status {
            left = left.child(text(status).font(font(12.0, 500.0)).color(t.muted));
        }
    }

    let format_name = match app.shown_format() {
        Format::Auto => "Automatic",
        Format::Number => "Number",
        Format::Currency => "Currency",
        Format::Percent => "Percent",
        Format::Date => "Date",
        Format::Text => "Plain Text",
    };
    let format = button(t, "format", "Number Format")
        .pl(10.0)
        .pr(5.0)
        .gap(2.0)
        .child(text(format_name).font(font(13.0, 500.0)).color(t.muted))
        .child(icon(&icons::CHEVRON, 14.0).color(t.muted))
        .on_press(|s: &mut App, tx: &mut Tx| open_menu(tx, actions::format_menu(s), "format"));
    let align_button = |key: &'static str, label: &str, glyph, a| {
        icon_button(t, key, label, glyph, align == Some(a)).on_press(command(key))
    };
    let swatch_button = |key: &'static str, label: &str, glyph, p: Popover, tint: Color| {
        button(t, key, label)
            .child(
                col()
                    .items_center()
                    .gap(1.0)
                    .child(icon(glyph, 15.0).color(t.muted))
                    .child(el().size(14.0, 3.0).radius(1.5).fill(tint)),
            )
            .on_press(move |s: &mut App| {
                s.popover = (s.popover != Some(p)).then_some(p);
                (s.more_colors, s.over_color) = (false, None);
            })
    };
    let gap = || el().w(10.0);
    row()
        .key("toolbar")
        .role("toolbar")
        .label("Formatting")
        .w_full()
        .h(BAR_H)
        .items_center()
        .pl(if lights > 0.0 { lights + 8.0 } else { 12.0 })
        .pr(12.0)
        .window_drag()
        .child(left)
        .child(
            // These follow the selection, so they change with it rather than after it.
            row()
                .instant_changes()
                .motion(Spring::NONE)
                .items_center()
                .gap(2.0)
                .child(format)
                .child(gap())
                .child(
                    icon_button(t, "bold", "Bold", &icons::BOLD, style.bold)
                        .on_press(command("bold")),
                )
                .child(
                    icon_button(t, "italic", "Italic", &icons::ITALIC, style.italic)
                        .on_press(command("italic")),
                )
                .child(swatch_button(
                    "text-color",
                    "Text Color",
                    &icons::LETTER,
                    Popover::TextColor,
                    style.color.map_or(t.text, |c| t.ink(c)),
                ))
                .child(swatch_button(
                    "fill-color",
                    "Fill Color",
                    &icons::BUCKET,
                    Popover::Fill,
                    style
                        .fill
                        .map_or(t.press, |c| t.fill(c).mix(t.ink(c), 0.35)),
                ))
                .child(gap())
                .child(align_button(
                    "left",
                    "Align Left",
                    &icons::LEFT,
                    HAlign::Left,
                ))
                .child(align_button(
                    "center",
                    "Align Center",
                    &icons::CENTER,
                    HAlign::Center,
                ))
                .child(align_button(
                    "right",
                    "Align Right",
                    &icons::RIGHT,
                    HAlign::Right,
                ))
                .child(gap())
                .child(
                    icon_button(t, "total", "Insert Total", &icons::SUM, false).on_press(
                        |_: &mut App, tx: &mut Tx| open_menu(tx, actions::total_menu(), "total"),
                    ),
                )
                .child(
                    icon_button(t, "more", "More", &icons::MORE, false).on_press(
                        |s: &mut App, tx: &mut Tx| open_menu(tx, actions::more_menu(s), "more"),
                    ),
                ),
        )
}

fn formula_bar(app: &App, t: &Theme, hair: f32) -> El {
    let sel = app.sel();
    let r = sel.rect();
    let sheet = app.sheet();
    let name = if r.is_single() {
        sel.active.to_string()
    } else if r.rows() == sheet.rows() && r.cols() == sheet.cols() {
        "All".into()
    } else if r.rows() == sheet.rows() {
        format!(
            "{}:{}",
            crate::engine::col_name(r.min.col),
            crate::engine::col_name(r.max.col)
        )
    } else if r.cols() == sheet.cols() {
        format!("{}:{}", r.min.row + 1, r.max.row + 1)
    } else {
        r.to_string()
    };
    let style = font(13.0, 400.0);
    let editing_here = app.editing.as_ref().is_some_and(|e| e.place == Place::Bar);
    let input = if editing_here {
        text_input(&app.input, style)
            .key(Place::Bar.key())
            .label("Formula")
            .single_line()
            .color(t.text)
            .caret(t.accent, t.accent.alpha(0.25))
            .align_y(Align::Center)
            .no_focus_ring()
            .on_edit(|s: &mut App| &mut s.input)
            .on_input_key(App::edit_key)
    } else {
        let shown = if app.editing.is_some() {
            app.input.text.clone()
        } else {
            sheet.input(sel.active).to_string()
        };
        text(shown)
            .key("bar")
            .label("Formula")
            .color(t.text)
            .font(style)
            .align_y(Align::Center)
            .truncate_fade()
            .cursor(rune::Cursor::Text)
            .on_press(|s: &mut App, tx: &mut Tx| {
                if let Some(e) = &mut s.editing {
                    e.place = Place::Bar;
                    e.fresh = false;
                    tx.focus(Place::Bar.key(), false);
                } else {
                    s.begin_edit(Place::Bar, None, tx);
                }
            })
    };
    let error = match app.calc.values().get(&sel.active).map(|c| &c.value) {
        Some(Value::Err(e)) if app.editing.is_none() => Some(e.explain()),
        _ => None,
    };
    let mut bar = row()
        .w_full()
        .h(32.0)
        .items_center()
        .child(
            text(name)
                .key("cell-name")
                .font(font(12.0, 500.0))
                .color(t.muted)
                .align(Align::Center)
                .align_y(Align::Center)
                .w(76.0)
                .truncate(),
        )
        .child(el().w(hair).h(16.0).fill(t.edge))
        .child(input.grow(1.0).min_w(0.0).h_full().px(10.0));
    if let Some(e) = error {
        bar = bar.child(
            text(e)
                .key("error")
                .font(font(12.0, 400.0))
                .color(t.danger)
                .pr(14.0),
        );
    }
    col()
        .w_full()
        .child(el().w_full().h(hair).fill(t.edge))
        .child(bar)
        .child(el().w_full().h(hair).fill(t.edge))
        .instant_changes()
}

// Floating over the window

fn panel(t: &Theme) -> El {
    el().fill(t.panel)
        .radius(10.0)
        .border(
            if t.dark { 1.0 } else { 0.5 },
            if t.dark {
                t.edge
            } else {
                Color::srgba(0x0000_001F)
            },
        )
        .shadow(8.0, 28.0, t.shadow)
}

/// What the selected numbers come to.
fn summary(app: &App, t: &Theme) -> Option<El> {
    let r = app.sel().rect();
    if r.is_single() || app.editing.is_some() {
        return None;
    }
    let s = app.calc.summary(r);
    if s.filled < 2 {
        return None;
    }
    let shown = |n: f64| value::display(&Value::Num(n), s.format, None);
    let mut parts = Vec::new();
    if s.numbers > 1 && s.format != Format::Date {
        parts.push(("Sum", shown(s.sum)));
        let mean = s.sum / s.numbers as f64;
        let mean = if s.format == Format::Auto {
            value::general(value::round_half_up(mean, 2), 12)
        } else {
            shown(mean)
        };
        parts.push(("Average", mean));
    }
    parts.push(("Count", s.filled.to_string()));
    let pairs = parts.into_iter().map(|(name, v)| {
        row()
            .gap(5.0)
            .child(text(name).font(font(12.0, 400.0)).color(t.muted))
            .child(text(v).font(font(12.0, 600.0)).color(t.text))
    });
    Some(
        panel(t)
            .key("summary")
            .role("status")
            .label("Selection totals")
            .anchored(grid::SCROLLER, Side::Bottom, Align::End, -46.0)
            .mr(18.0)
            .h(32.0)
            .px(14.0)
            .gap(16.0)
            .items_center()
            .radius(16.0)
            .inert()
            .children(pairs),
    )
}

/// Function names that finish the word being typed, or the arguments of the one being filled in.
fn assist(app: &App, t: &Theme) -> Option<El> {
    let place = app.editing.as_ref()?.place;
    let anchor = if place == Place::Cell {
        "editor"
    } else {
        Place::Bar.key()
    };
    let options = app.completions();
    if options.is_empty() {
        let f = app.signature()?;
        return Some(
            panel(t)
                .key("signature")
                .anchored(anchor, Side::Bottom, Align::Start, 6.0)
                .inert()
                .px(10.0)
                .py(7.0)
                .radius(8.0)
                .instant_changes()
                .child(text(f.name).font(font(12.0, 600.0)).color(t.text))
                .child(
                    text(format!("({})", f.args))
                        .font(font(12.0, 400.0))
                        .color(t.muted),
                ),
        );
    }
    let pick = app.editing.as_ref()?.pick.min(options.len() - 1);
    let rows = options.into_iter().enumerate().map(|(i, f)| {
        let on = i == pick;
        let (ink, sub) = if on {
            (t.on_accent, t.on_accent.alpha(0.8))
        } else {
            (t.text, t.muted)
        };
        let e = row()
            .key(format!("fn-{}", f.name))
            .role("option")
            .label(f.name)
            .w_full()
            .h(26.0)
            .px(8.0)
            .gap(12.0)
            .items_center()
            .radius(6.0)
            .child(text(f.name).font(font(12.0, 600.0)).color(ink))
            .child(
                text(f.help)
                    .font(font(12.0, 400.0))
                    .color(sub)
                    .truncate()
                    .align(Align::End)
                    .grow(1.0),
            )
            .on_press(move |s: &mut App, tx: &mut Tx| s.complete(f, tx));
        if on {
            e.fill(t.accent)
        } else {
            e.hover(t.hover)
        }
    });
    Some(
        panel(t)
            .key("completions")
            .role("listbox")
            .label("Functions")
            .anchored(anchor, Side::Bottom, Align::Start, 6.0)
            .instant_changes()
            .child(col().w(340.0).padding(5.0).children(rows)),
    )
}

/// The apps that can be given Tables' tools, each with a button to do it.
#[cfg(unix)]
fn agents(app: &App, t: &Theme, hair: f32) -> El {
    let line = |s: String, color: Color| text(s).font(font(12.0, 400.0)).color(color).wrap();
    let mut list = col()
        .w(320.0)
        .padding(14.0)
        .gap(12.0)
        .child(
            col()
                .gap(3.0)
                .child(
                    text("Work on tables with AI")
                        .font(font(13.0, 600.0))
                        .color(t.text),
                )
                .child(line(
                    "Connected apps can create, read, and edit your tables.".into(),
                    t.muted,
                )),
        )
        .child(el().w_full().h(hair).fill(t.edge));
    if app.connect.agents.is_empty() {
        list = list.child(line(
            "Install the Claude or ChatGPT desktop app to connect it here.".into(),
            t.muted,
        ));
    }
    for agent in &app.connect.agents {
        let (kind, name) = (agent.kind, agent.kind.name());
        let on = agent.is_connected();
        let (status, ink) = match &agent.state {
            Err(why) => (why.clone(), t.danger),
            Ok(_) if agent.changed => (format!("Restart {name} to finish"), t.text),
            Ok(true) => ("Connected".into(), t.accent),
            Ok(false) => (kind.about().into(), t.muted),
        };
        let face = el().size(32.0, 32.0);
        let face = match &agent.icon {
            Some(image) => face.pixels(image.pixels()),
            None => face,
        };
        let verb = if on { "Disconnect" } else { "Connect" };
        let act = el()
            .key(format!("connect-{name}"))
            .role("button")
            .label(format!("{verb} {name}"))
            .focusable(true)
            .h(26.0)
            .px(11.0)
            .center()
            .radius(13.0)
            .fill(if on { t.field } else { t.accent })
            .press_scale(0.96)
            .child(
                text(verb)
                    .font(font(12.0, 500.0))
                    .color(if on { t.text } else { t.on_accent }),
            )
            .on_press(move |s: &mut App| s.connect.set(kind, !on));
        list = list.child(
            row()
                .w_full()
                .gap(10.0)
                .items_center()
                .child(face)
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(1.0)
                        .child(text(name).font(font(13.0, 500.0)).color(t.text))
                        .child(line(status, ink)),
                )
                .child(act),
        );
    }
    panel(t)
        .key("agents-panel")
        .role("dialog")
        .label("Connect Claude or ChatGPT")
        .anchored("agents", Side::Top, Align::Start, 6.0)
        .on_escape(|s: &mut App, _| s.popover = None)
        .child(list)
}

/// The active cell's colour of the kind a popover changes.
fn chosen(app: &App, p: Popover) -> Option<Tint> {
    let style = app.style();
    if p == Popover::Fill {
        style.fill
    } else {
        style.color
    }
}

fn palette(app: &App, t: &Theme, p: Popover) -> El {
    let fill = p == Popover::Fill;
    let now = chosen(app, p);
    let dot = |tint: Option<Tint>| {
        let (name, face, ink) = match tint {
            None => {
                let name = if fill { "No Fill" } else { "Default" };
                (name.to_string(), t.bg, t.text)
            }
            Some(c) => (c.name(), if fill { t.fill(c) } else { t.bg }, t.ink(c)),
        };
        let mark = match (now == tint, fill) {
            (true, true) => icon(&icons::CHECK, 14.0).color(ink),
            (false, true) if tint.is_none() => icon(&icons::CLOSE, 14.0).color(t.faint),
            (_, true) => el(),
            (_, false) => text("A").font(font(14.0, 600.0)).color(ink),
        };
        let ring = if now == tint {
            t.accent
        } else {
            ink.alpha(0.18)
        };
        el().key(format!("tint-{name}"))
            .role("button")
            .label(name.clone())
            .help(name)
            .checked(now == tint)
            .focusable(true)
            .size(28.0, 28.0)
            .center()
            .radius(14.0)
            .fill(face)
            .border(if now == tint { 2.0 } else { 1.0 }, ring)
            .press_scale(0.92)
            .child(mark)
            .on_press(move |s: &mut App, tx: &mut Tx| s.tint(fill, tint, tx))
    };
    let all: Vec<Option<Tint>> = std::iter::once(None).chain(Tint::ALL.map(Some)).collect();
    let rows = all
        .chunks(5)
        .map(|r| row().gap(8.0).children(r.iter().map(|c| dot(*c))));
    let more = row()
        .key("more-colors")
        .role("button")
        .label("More Colors")
        .focusable(true)
        .w_full()
        .h(26.0)
        .pl(8.0)
        .pr(5.0)
        .items_center()
        .radius(6.0)
        .hover(t.hover)
        .child(text("More").font(font(13.0, 400.0)).color(t.text).grow(1.0))
        .child(icon(&icons::CHEVRON, 14.0).color(t.muted))
        .on_hover_change(|s: &mut App, over, _| s.more_colors |= over)
        .on_press(|s: &mut App| s.more_colors = true);
    let more = if app.more_colors {
        more.fill(t.hover)
    } else {
        more
    };
    panel(t)
        .key("palette")
        .label(if fill { "Fill Color" } else { "Text Color" })
        .anchored(
            if fill { "fill-color" } else { "text-color" },
            Side::Bottom,
            Align::Center,
            8.0,
        )
        .on_escape(|s: &mut App, _| s.popover = None)
        .child(col().padding(12.0).gap(8.0).children(rows).child(more))
}

/// Every Tailwind colour: a column for each hue, light to dark, named as the pointer moves.
fn tailwind(app: &App, t: &Theme, p: Popover) -> El {
    const SIZE: f32 = 16.0;
    let now = chosen(app, p);
    let square = |tint: Tint| {
        let on = now == Some(tint) || app.over_color == Some(tint);
        let e = el()
            .key(format!("tint-{}", tint.name()))
            .role("button")
            .label(tint.name())
            .checked(now == Some(tint))
            .size(SIZE, SIZE)
            .fill(t.fill(tint))
            .on_hover_change(move |s: &mut App, over, _| {
                if over {
                    s.over_color = Some(tint);
                } else if s.over_color == Some(tint) {
                    s.over_color = None;
                }
            })
            .on_press(move |s: &mut App, tx: &mut Tx| s.tint(p == Popover::Fill, Some(tint), tx));
        if on {
            e.border(2.0, t.text_on(Some(tint)))
        } else {
            e
        }
    };
    let shades: Vec<Tint> = Tint::shades().collect();
    let rows = shades
        .chunks(HUES.len())
        .map(|r| row().children(r.iter().map(|c| square(*c))));
    let named = app.over_color.or(now.filter(|c| c.fixed().is_some()));
    let name = named.map_or_else(|| "Tailwind Colors".into(), Tint::name);
    let plain = |tint| square(tint).radius(4.0).border(1.0, t.faint);
    panel(t)
        .key("tailwind")
        .label("Tailwind Colors")
        .anchored("palette", Side::Bottom, Align::Center, 6.0)
        .on_escape(|s: &mut App, _| s.popover = None)
        .instant_changes()
        .child(
            col()
                .padding(12.0)
                .gap(8.0)
                .child(
                    row()
                        .w_full()
                        .h(SIZE)
                        .gap(6.0)
                        .items_center()
                        .child(
                            text(name)
                                .key("color-name")
                                .font(font(12.0, 500.0))
                                .color(if named.is_some() { t.text } else { t.muted })
                                .grow(1.0),
                        )
                        .child(plain(Tint::White))
                        .child(plain(Tint::Black)),
                )
                .child(col().children(rows)),
        )
}

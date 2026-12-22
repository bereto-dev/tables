//! The app as a person uses it: real keys and pointer events against a window with no screen.

use rune::prefs::Prefs;
use rune::{Env, GesturePhase, Key, KeyEvent, Mods, Runtime, WheelEvent};

use crate::app::App;
use crate::engine::Pos;
use crate::store::{self, Doc};

struct Window {
    rt: Runtime<App>,
}

fn pos(name: &str) -> Pos {
    let split = name.find(|c: char| c.is_ascii_digit()).unwrap();
    let col = name[..split]
        .bytes()
        .fold(0, |n, b| n * 26 + u32::from(b - b'A') + 1)
        - 1;
    Pos::new(col, name[split..].parse::<u32>().unwrap() - 1)
}

impl Window {
    fn open() -> Self {
        let app = crate::build(|| App::with(Prefs::memory()));
        let mut rt = app.headless_runtime((1180.0, 760.0), Env::new(false, 2.0));
        rt.use_clipboard(&rune::clipboard::memory());
        let mut w = Self { rt };
        w.frames(3);
        w
    }

    /// A window on a new, empty table.
    fn blank() -> Self {
        let mut w = Self::open();
        w.click("new");
        w
    }

    fn frames(&mut self, n: usize) {
        for _ in 0..n {
            self.rt.frame(1.0 / 60.0);
        }
    }

    fn click(&mut self, key: &str) {
        self.rt.click(key);
        self.frames(2);
    }

    /// The middle of a cell in the window, whether or not it holds anything.
    fn at(&self, name: &str) -> (f32, f32) {
        let p = pos(name);
        let app = &self.rt.state;
        let [vx, vy, ..] = app.viewport;
        let [sx, sy] = app.scroll.get();
        let left: f32 = (0..p.col).map(|c| app.sheet().width(c)).sum();
        let x = vx + crate::grid::GUTTER + left + app.sheet().width(p.col) / 2.0 - sx;
        (
            x,
            vy + crate::grid::HEAD_H + (p.row as f32 + 0.5) * crate::grid::ROW_H - sy,
        )
    }

    fn click_cell(&mut self, name: &str) {
        self.drag(self.at(name), self.at(name));
    }

    fn drag(&mut self, from: (f32, f32), to: (f32, f32)) {
        self.rt.pointer_move(from.0, from.1);
        self.rt.pointer_down(from.0, from.1);
        self.frames(1);
        if from != to {
            for i in 1..=4 {
                let t = i as f32 / 4.0;
                self.rt
                    .pointer_move(from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t);
                self.frames(1);
            }
        }
        self.rt.pointer_up(to.0, to.1);
        // Long enough that the next press isn't a double click.
        self.frames(40);
    }

    /// A trackpad scroll over an element: fingers land, move by each step, and lift, then the
    /// system coasts. Browsers send only the movement.
    fn trackpad(&mut self, key: &str, steps: &[(f32, f32)], phases: bool) {
        let (x, y) = self.rt.find(key).unwrap();
        self.rt.pointer_move(x, y);
        let send = |w: &mut Self, dx, dy, phase, momentum| {
            let mut ev = WheelEvent::new(dx, dy);
            ev = ev.phase(phase).momentum(momentum).precise(true);
            (ev.x, ev.y) = (x, y);
            w.rt.wheel_event(ev);
            w.frames(1);
        };
        if phases {
            send(self, 0.0, 0.0, GesturePhase::Began, false);
        }
        for (dx, dy) in steps {
            send(self, *dx, *dy, GesturePhase::Moved, false);
        }
        if phases {
            send(self, 0.0, 0.0, GesturePhase::Ended, false);
            let (dx, dy) = *steps.last().unwrap();
            send(self, 0.0, 0.0, GesturePhase::Began, true);
            send(self, dx, dy, GesturePhase::Moved, true);
            send(self, 0.0, 0.0, GesturePhase::Ended, true);
        }
        self.frames(40);
    }

    fn press(&mut self, key: Key, mods: Mods) {
        let mut event = KeyEvent::from(key);
        event.mods = mods;
        self.rt.key(event);
        self.frames(1);
    }

    fn cmd(&mut self, c: char) {
        self.press(Key::Command(c), Mods::CMD);
    }

    /// Types text a character at a time; `\n` is Return and `\t` is Tab.
    fn keys(&mut self, text: &str) {
        for c in text.chars() {
            match c {
                '\n' => self.press(Key::Enter, Mods::NONE),
                '\t' => self.press(Key::Tab, Mods::NONE),
                _ => self.press(Key::Text(c.to_string()), Mods::NONE),
            }
        }
    }

    /// A call from a local agent.
    #[cfg(unix)]
    fn agent(&mut self, tool: &str, args: serde_json::Value) -> Result<serde_json::Value, String> {
        let mut reply = Err("not run".into());
        self.rt
            .update(|app, tx| reply = crate::agent::call(app, tool, args, tx));
        self.frames(1);
        reply
    }

    fn input(&self, name: &str) -> &str {
        self.rt.state.sheet().input(pos(name))
    }

    fn shown(&self, name: &str) -> String {
        self.rt.state.calc.display(self.rt.state.sheet(), pos(name))
    }

    fn selected(&self) -> String {
        self.rt.state.sel().rect().to_string()
    }
}

#[test]
fn a_table_fills_in_from_the_keyboard_alone() {
    let mut w = Window::blank();
    w.keys("Item\tCost\nTea\t$4.50\nCake\t$6\nTotal\t=sum(b2:b3\n");
    assert_eq!(w.input("B4"), "=SUM(B2:B3)");
    assert_eq!(w.shown("B4"), "$10.50");
    // Return went back to the column the row began in.
    assert_eq!(w.selected(), "A5");
}

#[test]
fn return_completes_the_usual_function_first() {
    for (typed, name) in [("=su", "SUM"), ("=co", "COUNT"), ("=sub", "SUBSTITUTE")] {
        let mut w = Window::blank();
        w.keys(typed);
        w.keys("\n");
        assert_eq!(w.rt.state.input.text, format!("={name}("));
    }
}

#[test]
fn pressing_cells_while_writing_a_formula_names_them() {
    let mut w = Window::blank();
    w.keys("2\n3\n4\n=sum(");
    w.drag(w.at("A1"), w.at("A3"));
    w.keys(")*");
    w.click_cell("A2");
    // Another press replaces the reference just written.
    w.click_cell("A3");
    w.keys("\n");
    assert_eq!(
        (w.input("A4"), w.shown("A4").as_str()),
        ("=SUM(A1:A3)*A3", "36")
    );
    // With no formula waiting for a cell, a press finishes the entry and selects.
    w.keys("5");
    w.click_cell("C2");
    assert_eq!((w.input("A5"), w.selected().as_str()), ("5", "C2"));
}

#[test]
fn escape_and_undo_give_back_what_was_there() {
    let mut w = Window::blank();
    w.keys("one\n");
    w.click_cell("A1");
    w.keys("two");
    w.press(Key::Escape, Mods::NONE);
    assert!(w.rt.find("table-budget").is_some());
    assert_eq!(w.input("A1"), "one");
    w.keys("two\n");
    w.cmd('z');
    assert_eq!(w.input("A1"), "one");
    w.press(
        Key::Command('z'),
        Mods {
            shift: true,
            ..Mods::CMD
        },
    );
    assert_eq!(w.input("A1"), "two");
}

#[test]
fn a_copied_formula_follows_its_new_place_and_a_cut_one_does_not() {
    let mut w = Window::blank();
    w.keys("1\t10\t=A1+$B$1\n2\n");
    w.click_cell("C1");
    w.cmd('c');
    w.click_cell("C2");
    w.cmd('v');
    w.frames(2);
    assert_eq!((w.input("C2"), w.shown("C2").as_str()), ("=A2+$B$1", "12"));
    w.cmd('x');
    w.click_cell("E5");
    w.cmd('v');
    w.frames(2);
    assert_eq!((w.input("C2"), w.input("E5")), ("", "=A2+$B$1"));
}

#[test]
fn rows_from_another_app_paste_as_cells() {
    let mut w = Window::blank();
    w.click_cell("B2");
    w.rt.paste("Name\tPaid\r\nSam\t$12\r\n");
    w.frames(2);
    assert_eq!(
        (
            w.input("B2"),
            w.input("C2"),
            w.input("B3"),
            w.shown("C3").as_str()
        ),
        ("Name", "Paid", "Sam", "$12.00")
    );
    assert_eq!(w.selected(), "B2:C3");
}

#[test]
fn dragging_the_fill_handle_continues_a_series() {
    let mut w = Window::blank();
    w.keys("10\n20\n");
    w.drag(w.at("A1"), w.at("A2"));
    let handle = w.rt.find("fill-handle").unwrap();
    w.drag(handle, w.at("A5"));
    assert_eq!(
        (w.shown("A3"), w.shown("A5"), w.shown("A6")),
        ("30".into(), "50".into(), String::new())
    );
    assert_eq!(w.selected(), "A1:A5");
    w.cmd('z');
    assert_eq!((w.input("A2"), w.input("A3")), ("20", ""));
}

#[test]
fn the_fill_handle_on_a_kept_header_row_drags_from_below_the_header() {
    let mut w = Window::blank();
    w.keys("Monday\n");
    w.rt.update(|app, tx| {
        app.command("header", tx);
    });
    w.frames(2);
    w.click_cell("A1");
    // The lower part of the dot, which hangs below the header over row 2.
    let (x, y) = w.rt.find("fill-handle").unwrap();
    w.drag((x, y + 4.0), w.at("A3"));
    assert_eq!(
        (w.shown("A2"), w.shown("A3")),
        ("Tuesday".into(), "Wednesday".into())
    );
}

#[test]
fn a_column_drags_wider_and_undoes_in_one_step() {
    let mut w = Window::blank();
    let before = w.rt.state.sheet().width(0);
    let (x, y) = w.rt.find("resize-0").unwrap();
    w.drag((x, y), (x + 60.0, y));
    assert_eq!(w.rt.state.sheet().width(0), before + 60.0);
    w.cmd('z');
    assert_eq!(w.rt.state.sheet().width(0), before);
}

#[test]
fn a_menu_command_and_a_colour_apply_to_the_whole_selection() {
    let mut w = Window::blank();
    w.keys("0.5\n0.25\n");
    w.drag(w.at("A1"), w.at("A2"));
    w.click("format");
    if rune::popup_menu_supported() {
        w.rt.resolve_popup(Some("percent")).unwrap();
    } else {
        w.click("menu-item-percent");
    }
    w.frames(2);
    assert_eq!((w.shown("A1"), w.shown("A2")), ("50%".into(), "25%".into()));
    w.click("fill-color");
    w.click("tint-Green");
    let fill = |n| w.rt.state.sheet().style(pos(n)).fill;
    assert_eq!(
        (fill("A1"), fill("A2"), fill("A3")),
        (
            Some(crate::engine::Tint::Green),
            Some(crate::engine::Tint::Green),
            None
        )
    );
}

#[test]
fn hovering_more_offers_tailwind_colours_that_save_by_name() {
    let mut w = Window::blank();
    w.keys("Sky\n");
    w.click_cell("A1");
    w.click("fill-color");
    assert!(w.rt.find("tint-Sky 400").is_none());
    let (x, y) = w.rt.find("more-colors").unwrap();
    w.rt.pointer_move(x, y);
    w.frames(2);
    w.click("tint-Sky 400");
    assert_eq!(w.rt.state.popover, None);
    let fill = w.rt.state.sheet().style(pos("A1")).fill.unwrap();
    assert_eq!(fill.fixed(), Some(0x00BCFF));

    let saved = store::Saved::of(w.rt.state.doc()).json();
    assert!(saved.contains(r#""fill":"Sky 400""#), "{saved}");
    let back = store::Saved::parse(&saved).unwrap().sheet();
    assert_eq!(back.style(pos("A1")).fill, Some(fill));
}

#[test]
fn selected_columns_sort_by_any_one_of_them() {
    let mut w = Window::blank();
    let rows = "Item\tCost\tTwice\tNote\n\
                Tent\t45\t=B2*2\tn1\n\
                Stove\t300\t=B3*2\tn2\n\
                Lamp\t120\t=B4*2\tn3\n\
                Total\t=SUM(B2:B4)\t\t";
    w.rt.update(|app, tx| {
        app.paste(rows, tx);
        app.command("header", tx);
    });
    let column = |w: &Window, c: &str| {
        (1..=5)
            .map(|r| w.shown(&format!("{c}{r}")))
            .collect::<Vec<_>>()
    };
    let sort = |w: &mut Window, id: &str| {
        w.click("more");
        w.rt.resolve_popup(Some(id)).unwrap();
        w.frames(2);
    };
    // Whole columns, starting the drag in A.
    let (a, c) = (w.rt.find("col-0").unwrap(), w.rt.find("col-2").unwrap());
    w.drag(a, c);
    sort(&mut w, "sort-down:1");
    assert_eq!(column(&w, "A"), ["Item", "Stove", "Lamp", "Tent", "Total"]);
    assert_eq!(column(&w, "B"), ["Cost", "300", "120", "45", "465"]);
    assert_eq!(column(&w, "C")[1..4], ["600", "240", "90"]);
    // What isn't selected stays.
    assert_eq!(column(&w, "D")[1..4], ["n1", "n2", "n3"]);

    w.drag(w.at("A2"), w.at("C4"));
    sort(&mut w, "sort-up:1");
    assert_eq!(column(&w, "A")[1..4], ["Tent", "Lamp", "Stove"]);
    w.cmd('z');
    assert_eq!(column(&w, "A")[1..4], ["Stove", "Lamp", "Tent"]);
}

#[test]
fn a_far_cell_is_scrolled_to_and_drawn() {
    let mut w = Window::blank();
    for _ in 0..3 {
        w.press(Key::Down, Mods::CMD);
    }
    w.keys("end");
    w.press(Key::Tab, Mods::NONE);
    w.frames(3);
    let name = Pos::new(0, w.rt.state.sel().active.row).to_string();
    assert_eq!(w.input(&name), "end");
    let (_, y) = w.rt.find(&name).expect("the cell is on screen");
    assert!((100.0..760.0).contains(&y), "drawn at {y}");
    // The wheel brings the top back.
    let (x, y) = (700.0, 400.0);
    w.rt.pointer_move(x, y);
    for _ in 0..40 {
        w.rt.wheel(x, y, 2000.0);
        w.frames(1);
    }
    w.frames(60);
    w.click_cell("B2");
    assert_eq!(w.selected(), "B2");
}

#[test]
fn switching_tables_keeps_an_unfinished_entry_and_its_undo() {
    let mut w = Window::blank();
    w.keys("draft");
    w.click("table-budget");
    assert_eq!(w.rt.state.doc().title, "Monthly Budget");
    let id = w.rt.state.docs[0].id.clone();
    w.click(&format!("table-{id}"));
    assert_eq!(w.input("A1"), "draft");
    w.cmd('z');
    assert_eq!(w.input("A1"), "");
}

#[test]
fn renaming_updates_the_list_and_search_finds_it_by_its_cells() {
    let mut w = Window::blank();
    w.keys("quokka\n");
    w.click("title");
    w.keys("Zoo\n");
    assert_eq!(w.rt.state.docs[0].title, "Zoo");
    w.click("search");
    w.keys("quok");
    let found: Vec<&str> = w.rt.state.listed().map(|d| d.title.as_str()).collect();
    assert_eq!(found, ["Zoo"]);
}

#[test]
fn the_list_previews_what_formulas_in_the_first_column_show() {
    let mut w = Window::blank();
    w.keys("=C1\t\tBench press\n");
    let id = w.rt.state.docs[0].id.clone();
    let label = |w: &Window| {
        w.rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(&format!("table-{id}")))
            .and_then(|e| e.label)
            .unwrap()
    };
    assert_eq!(label(&w), "Untitled, Bench press");
    // Off screen, the table has no results of its own until it's opened.
    w.click("table-budget");
    assert_eq!(label(&w), "Untitled, Bench press");
}

#[test]
fn a_saved_table_opens_as_it_was() {
    let mut prefs = Prefs::memory();
    let mut w = Window::open();
    w.click_cell("C3");
    w.keys("$500\n");
    let doc = w.rt.state.doc();
    store::save(&mut prefs, doc);
    store::save_ids(&mut prefs, std::slice::from_ref(doc));
    let back: Vec<Doc> = store::load(&prefs).unwrap();
    assert_eq!((back.len(), back[0].title.as_str()), (1, "Monthly Budget"));
    assert!(back[0].sheet == doc.sheet);
}

#[test]
fn a_long_swipe_deletes_and_undo_puts_the_table_back() {
    for phases in [true, false] {
        let mut w = Window::open();
        let ids =
            |w: &Window| -> Vec<String> { w.rt.state.docs.iter().map(|d| d.id.clone()).collect() };
        let before = ids(&w);
        // Past the buttons, but not far enough to delete, which Notes takes about 3/4 of the row.
        w.trackpad("row-of-trip", &[(-40.0, 2.0); 4], phases);
        assert!(w.rt.state.swipe.is_open("trip") && ids(&w) == before);
        assert!(w.rt.take_haptics().is_empty());
        // Further, and the open table goes, with the next one opening in its place. A trackpad
        // taps once as the swipe gets far enough.
        w.trackpad("row-of-budget", &[(-60.0, 0.0); 4], phases);
        assert_eq!(w.rt.take_haptics().len(), 1);
        assert_eq!(ids(&w), ["trip", "mortgage", "books"]);
        assert_eq!(w.rt.state.doc().id, "trip");
        assert!(!w.rt.state.swipe.is_open("trip"));
        w.cmd('z');
        assert_eq!(ids(&w), before);
        assert_eq!(w.rt.state.doc().title, "Monthly Budget");
        // A press on an uncovered Delete still deletes too.
        w.trackpad("row-of-books", &[(-30.0, 0.0); 4], phases);
        w.click("Delete-books");
        assert_eq!(ids(&w), ["budget", "trip", "mortgage"]);
    }
}

#[test]
fn recently_deleted_keeps_tables_to_recover_or_delete_for_good() {
    let mut w = Window::open();
    for id in ["trip", "books"] {
        w.trackpad(&format!("row-of-{id}"), &[(-30.0, 0.0); 4], true);
        w.click(&format!("Delete-{id}"));
    }
    // An edit after deleting is what Undo takes back first.
    w.click_cell("A1");
    w.keys("x\n");
    w.cmd('z');
    assert!(w.rt.state.docs.iter().all(|d| d.id != "trip"));

    w.click("recently-deleted");
    let listed =
        |w: &Window| -> Vec<String> { w.rt.state.listed().map(|d| d.id.clone()).collect() };
    assert_eq!(listed(&w), ["books", "trip"]);
    assert!(w.rt.find("table-budget").is_none());
    // Here a long swipe only uncovers, since deleting is for good.
    w.trackpad("row-of-trip", &[(-60.0, 0.0); 4], true);
    assert!(w.rt.state.swipe.is_open("trip") && listed(&w).len() == 2);
    w.click("Recover-trip");
    assert_eq!(listed(&w), ["books"]);
    w.press(Key::Escape, Mods::NONE);
    assert!(w.rt.find("table-budget").is_some());
    let ids: Vec<&str> = w.rt.state.docs.iter().map(|d| d.id.as_str()).collect();
    assert_eq!(ids, ["budget", "trip", "mortgage"]);

    w.click("recently-deleted");
    w.trackpad("row-of-books", &[(-30.0, 0.0); 4], true);
    w.click("Delete-books");
    assert!(w.rt.state.deleted.is_empty() && !w.rt.state.showing_deleted);
    assert!(w.rt.find("recently-deleted").is_none());
    assert!(w.rt.state.prefs.get::<String>("table.books").is_none());
}

#[test]
fn a_deleted_table_is_kept_for_thirty_days() {
    let mut prefs = Prefs::memory();
    let now = 100 * store::KEEP_MS;
    let day = 86_400_000;
    let mut deleted = Vec::new();
    for (id, days) in [("old", 30), ("recent", 29)] {
        let doc = Doc::new(id.into(), id.into(), 0, Default::default());
        store::save(&mut prefs, &doc);
        deleted.push(store::Deleted {
            doc,
            at: now - days * day,
        });
    }
    store::save_deleted(&mut prefs, &deleted);
    let kept = store::load_deleted(&mut prefs, now);
    let kept: Vec<&str> = kept.iter().map(|d| d.doc.id.as_str()).collect();
    assert_eq!(kept, ["recent"]);
    assert!(prefs.get::<String>("table.old").is_none());
    assert_eq!(store::load_deleted(&mut prefs, now).len(), 1);
}

#[test]
fn a_small_swipe_a_scroll_or_a_press_leaves_the_list_closed() {
    let mut w = Window::open();
    w.trackpad("row-of-trip", &[(-3.0, 0.0); 5], true);
    assert!(!w.rt.state.swipe.is_open("trip"));
    w.trackpad("row-of-trip", &[(-20.0, -40.0); 5], true);
    assert!(!w.rt.state.swipe.is_open("trip"));
    w.trackpad("row-of-trip", &[(-30.0, 0.0); 4], true);
    // Pressing the uncovered row covers it again without opening the table.
    w.click("table-trip");
    assert!(!w.rt.state.swipe.is_open("trip"));
    assert_eq!(w.rt.state.doc().title, "Monthly Budget");
    // Swiping back closes it too.
    w.trackpad("row-of-trip", &[(-30.0, 0.0); 4], true);
    w.trackpad("row-of-trip", &[(30.0, 0.0); 4], true);
    assert!(!w.rt.state.swipe.is_open("trip"));
}

#[cfg(unix)]
mod agent {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_table_it_makes_waits_in_the_list_until_opened() {
        let mut w = Window::blank();
        w.keys("mine");
        let made = w
            .agent(
                "create_table",
                json!({"title": "Trip", "header": true, "rows": [
                    ["Item", "Each", "Count", "Total"],
                    ["Hotel", "$120", 3, "=b2*c2"],
                    ["Food", "$45.50", 4, "=b3*c3"],
                    ["Sum", null, null, "=sum(d2:d3"],
                ]}),
            )
            .unwrap();
        assert_eq!(made["results"]["D4"], "$542.00");
        // The person's half-typed cell is as they left it.
        assert_eq!(w.rt.state.input.text, "mine");
        assert_eq!(w.rt.state.docs[0].title, "Trip");
        assert_eq!(w.input("D4"), "");
        let id = &made["id"];
        assert!(w.agent("open_table", json!({"table": id})).is_err());

        w.press(Key::Enter, Mods::default());
        w.agent("open_table", json!({"table": id})).unwrap();
        assert_eq!(w.input("D4"), "=SUM(D2:D3)");
        let read = w
            .agent("read_table", json!({"table": id, "range": "B2:D2"}))
            .unwrap();
        assert_eq!(read["rows"], json!([["$120.00", "3", "$360.00"]]));
        assert_eq!(read["inputs"], json!({"B2": "$120", "D2": "=B2*C2"}));
    }

    #[test]
    fn its_edits_show_at_once_and_undo_one_call_at_a_time() {
        let mut w = Window::blank();
        let id = w.rt.state.doc().id.clone();
        w.agent("update_table", json!({"table": id, "title": "Live"}))
            .unwrap();
        w.agent(
            "write_cells",
            json!({"table": id, "start": "B2", "rows": [[1, true], [null, "=B2/0"]]}),
        )
        .unwrap();
        assert_eq!((w.shown("B2"), w.shown("C2")), ("1".into(), "TRUE".into()));
        assert_eq!(w.shown("C3"), "#DIV/0!");
        w.agent(
            "format_cells",
            json!({"table": id, "range": "B2:C2, D4", "fill": "Green", "bold": true}),
        )
        .unwrap();
        w.agent(
            "format_cells",
            json!({"table": id, "range": "B2", "fill": null}),
        )
        .unwrap();
        let style = |w: &Window, name| w.rt.state.sheet().style(pos(name));
        assert_eq!((style(&w, "B2").fill, style(&w, "B2").bold), (None, true));
        assert!(style(&w, "C2").fill.is_some());
        assert!(style(&w, "D4").bold && !style(&w, "C3").bold);

        w.cmd('z');
        w.cmd('z');
        assert!(!style(&w, "B2").bold && !style(&w, "D4").bold);
        w.cmd('z');
        assert_eq!(w.input("B2"), "");
        // A later save keeps the new name, which the title field must not put back.
        w.click("new");
        assert_eq!(w.rt.state.docs[1].title, "Live");
    }

    #[test]
    fn it_cannot_move_rows_under_a_cell_being_typed() {
        let mut w = Window::blank();
        let id = w.rt.state.doc().id.clone();
        w.agent(
            "update_table",
            json!({"table": id, "title": "Busy", "widths": {"B": 200}}),
        )
        .unwrap();
        assert_eq!(w.rt.state.sheet().width(1), 200.0);
        w.agent(
            "write_cells",
            json!({"table": id, "start": "A1", "rows": [[3], [1], [2], ["=SUM(A1:A3)"]]}),
        )
        .unwrap();
        w.click_cell("C1");
        w.keys("x");
        let insert = json!({"table": id, "at": "1", "count": 2});
        assert!(
            w.agent("insert_rows_or_columns", insert.clone())
                .unwrap_err()
                .contains("typing")
        );
        w.press(Key::Enter, Mods::default());
        assert_eq!(w.input("C1"), "x");

        w.agent("sort_rows", json!({"table": id, "column": "A"}))
            .unwrap();
        assert_eq!((w.input("A1"), w.input("A3")), ("1", "3"));
        assert_eq!(w.input("C3"), "x");
        w.agent("insert_rows_or_columns", insert).unwrap();
        assert_eq!(w.input("A6"), "=SUM(A3:A5)");
        w.agent("delete_rows_or_columns", json!({"table": id, "at": "B"}))
            .unwrap();
        assert_eq!(w.input("B5"), "x");
    }

    #[test]
    fn a_bad_call_says_what_is_wrong_and_changes_nothing() {
        let mut w = Window::blank();
        let id = w.rt.state.doc().id.clone();
        let before = w.rt.state.docs.len();
        for (tool, args, says) in [
            ("read_table", json!({"table": "Nope"}), "list_tables"),
            ("read_table", json!({"table": id, "range": "A1:"}), "range"),
            (
                "write_cells",
                json!({"table": id, "start": "ZZ99999", "rows": [["a"], ["b"], ["c"]]}),
                "past the last cell",
            ),
            (
                "format_cells",
                json!({"table": id, "range": "A2:ZZ100000", "bold": true}),
                "too many",
            ),
            (
                "format_cells",
                json!({"table": id, "range": "A1:J1000, A2001:J3000, A4001:J5000", "bold": true}),
                "too many",
            ),
            (
                "format_cells",
                json!({"table": id, "range": "A1, A3:", "bold": true}),
                "\"A3:\" isn’t a range",
            ),
            (
                "format_cells",
                json!({"table": id, "range": "A1", "colour": "Red"}),
                "colour",
            ),
            (
                "delete_rows_or_columns",
                json!({"table": id, "at": "0"}),
                "no row 0",
            ),
        ] {
            let error = w.agent(tool, args).unwrap_err();
            assert!(error.contains(says), "{tool}: {error}");
        }
        assert_eq!(w.rt.state.docs.len(), before);
        assert!(w.rt.state.sheet().cells().is_empty());
        assert!(w.rt.state.doc().undo.is_empty());
    }

    #[test]
    fn edits_to_a_table_off_screen_are_saved() {
        let dir = std::env::temp_dir().join(format!("tables-agent-{}", std::process::id()));
        let path = dir.join("prefs.json");
        let mut app = App::with(Prefs::at(&path));
        let (open, other) = (app.docs[0].id.clone(), app.docs[2].id.clone());
        let mut tx = rune::Tx::default();
        for (table, text) in [(&other, "theirs"), (&open, "ours")] {
            let args = json!({"table": table, "start": "H90", "rows": [[text]]});
            crate::agent::call(&mut app, "write_cells", args, &mut tx).unwrap();
        }
        assert_eq!(app.doc().id, open);
        app.save();
        let docs = store::load(&Prefs::at(&path)).unwrap();
        let input = |id: &str| {
            let doc = docs.iter().find(|d| d.id == id).unwrap();
            doc.sheet.input(pos("H90")).to_string()
        };
        assert_eq!(
            (input(&other), input(&open)),
            ("theirs".into(), "ours".into())
        );
        std::fs::remove_dir_all(&dir).ok();
    }
}

#[cfg(unix)]
#[test]
fn a_press_connects_an_installed_app_and_another_disconnects_it() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let home = std::env::temp_dir().join(format!("tables-connect-{}", std::process::id()));
    std::fs::remove_dir_all(&home).ok();
    let plist = |app: &str, id: &str| {
        let dir = home.join("Applications").join(app).join("Contents");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("Info.plist"), format!("<string>{id}</string>")).unwrap();
    };
    plist("Claude.app", "com.anthropic.claudefordesktop");
    plist("ChatGPT.app", "com.openai.chat");

    // A linked settings file that only its owner can read.
    let (settings, kept) = (
        home.join("Library/Application Support/Claude/claude_desktop_config.json"),
        home.join("dotfiles.json"),
    );
    std::fs::create_dir_all(settings.parent().unwrap()).unwrap();
    std::fs::write(&kept, "{}").unwrap();
    std::fs::set_permissions(&kept, PermissionsExt::from_mode(0o600)).unwrap();
    symlink(&kept, &settings).unwrap();

    let mut w = Window::open();
    let apps = vec![home.join("Applications")];
    let connect = crate::connect::Connect::new(home.clone(), apps, "/Apps/Tables".into());
    w.rt.update(|app, _| app.connect = connect);
    w.rt.update(|app, tx| {
        app.command("agents", tx);
    });
    w.frames(3);
    assert!(
        w.rt.find("connect-ChatGPT").is_none(),
        "the older app has no servers"
    );

    w.click("connect-Claude");
    let saved: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&kept).unwrap()).unwrap();
    assert_eq!(
        saved["mcpServers"]["tables"],
        serde_json::json!({"command": "/Apps/Tables", "args": ["mcp"]})
    );
    assert!(settings.is_symlink());
    let mode = std::fs::metadata(&kept).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);

    w.frames(40);
    w.click("connect-Claude");
    assert!(!std::fs::read_to_string(&kept).unwrap().contains("Tables"));
    std::fs::remove_dir_all(&home).ok();
}

/// A file in a folder of its own, removed when the test ends.
struct TempFile(std::path::PathBuf);

impl TempFile {
    fn new(name: &str, text: &str) -> Self {
        let test = std::thread::current().name().unwrap().replace(':', "-");
        let dir = std::env::temp_dir().join(format!("tables-{}-{test}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(name), text).unwrap();
        Self(dir.join(name))
    }

    fn text(&self) -> String {
        std::fs::read_to_string(&self.0).unwrap()
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        std::fs::remove_dir_all(self.0.parent().unwrap()).ok();
    }
}

impl Window {
    fn open_file(&mut self, file: &TempFile) {
        self.rt.update(|app, tx| app.open_csv(&file.0, tx));
        self.frames(2);
    }
}

#[test]
fn a_csv_is_saved_back_in_the_shape_it_was_read_in() {
    let text = "\u{feff}Code;Day;Price\r\n007;2026-01-05;1,5\r\n";
    let file = TempFile::new("prices.csv", text);
    let mut w = Window::open();
    w.open_file(&file);
    assert_eq!(w.rt.state.doc().title, "prices");
    assert_eq!(w.input("A2"), "007");
    // Saving an untouched file changes nothing.
    w.cmd('s');
    assert_eq!(file.text(), text);
    w.click_cell("A3");
    w.keys("008\t\t=1+2\n");
    w.cmd('s');
    assert_eq!(file.text(), format!("{text}008;;3\r\n"));
    assert!(!w.rt.state.doc().file.as_ref().unwrap().edited);
}

#[test]
fn saving_keeps_the_entry_still_being_typed() {
    let file = TempFile::new("a.csv", "x\n");
    let mut w = Window::open();
    w.open_file(&file);
    w.click_cell("A2");
    w.keys("y");
    w.cmd('s');
    assert_eq!(file.text(), "x\ny\n");
}

#[test]
fn another_apps_change_is_not_written_over() {
    let file = TempFile::new("a.csv", "x\n");
    let mut w = Window::open();
    w.open_file(&file);
    w.click_cell("A2");
    w.keys("mine\n");
    std::fs::write(&file.0, "theirs\n").unwrap();
    w.cmd('s');
    assert_eq!(file.text(), "theirs\n");
    assert!(w.rt.state.notice.is_some());
    // Opening it again takes their version, and Undo gives back mine.
    let tables = w.rt.state.docs.len();
    w.open_file(&file);
    assert_eq!((w.rt.state.docs.len(), w.input("A1")), (tables, "theirs"));
    w.cmd('z');
    assert_eq!((w.input("A1"), w.input("A2")), ("x", "mine"));
}

#[test]
fn a_file_that_is_not_utf_8_is_only_copied() {
    let file = TempFile::new("a.csv", "");
    std::fs::write(&file.0, b"caf\xe9\n").unwrap();
    let mut w = Window::open();
    w.open_file(&file);
    assert!(w.rt.state.doc().file.is_none());
    assert!(w.rt.state.notice.is_some());
}

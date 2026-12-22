//! What the window shows, and the table-level things a person does: open, make, rename, undo.

use std::cell::Cell as StdCell;
use std::rc::Rc;

use rune::prefs::Prefs;
use rune::time::{SystemTime, UNIX_EPOCH};
use rune::{LocalTime, PopupMenuRequest, TextEdit, Tx};

use crate::edit::Editing;
use crate::engine::{Calc, Cell, Pos, Rect, Sheet, Tint, date};
use crate::grid::{self, Band};
use crate::samples;
use crate::store::{self, Deleted, Doc, Selection};
use crate::swipe::Swipe;

pub const APP_ID: &str = "app.tables";
/// Seconds of quiet after an edit before it's written.
const SAVE_AFTER: f64 = 0.4;
const UNDO_LIMIT: usize = 200;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Popover {
    TextColor,
    Fill,
    /// The apps whose agents can work in the tables.
    #[cfg(unix)]
    Agents,
}

/// Cells on the clipboard, kept so a paste inside the app carries formulas and styles.
#[derive(Clone)]
pub struct Clip {
    /// The text also given to the system clipboard. Another app's copy replaces it there, and
    /// then this no longer applies.
    pub text: String,
    pub doc: String,
    pub rect: Rect,
    pub cells: Vec<Cell>,
    pub cut: bool,
}

/// What a held pointer is doing in the grid.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hold {
    Select,
    Columns,
    Rows,
    /// Writing a reference into the formula being edited.
    Point(Pos),
    Fill(Rect),
    Resize {
        col: u32,
        from: f32,
    },
}

pub struct App {
    pub docs: Vec<Doc>,
    /// Index into `docs` of the table on screen.
    pub open: usize,
    pub calc: Calc,
    pub editing: Option<Editing>,
    /// The text being edited in a cell or the formula bar.
    pub input: TextEdit,
    pub title: TextEdit,
    pub search: TextEdit,
    pub sidebar: bool,
    pub popover: Option<Popover>,
    /// Whether the colour popover also shows Tailwind's colours.
    pub more_colors: bool,
    /// The one of those under the pointer.
    pub over_color: Option<Tint>,
    /// A context menu on platforms without native ones.
    pub menu: Option<PopupMenuRequest>,
    pub swipe: Swipe,
    /// Deleted tables, newest first.
    pub deleted: Vec<Deleted>,
    /// The list shows the deleted tables instead.
    pub showing_deleted: bool,
    /// Tables deleted since the last edit, which Undo brings back, last one first.
    undeletes: Vec<String>,
    pub clip: Option<Clip>,
    pub hold: Option<Hold>,
    /// Return goes back to the column a run of Tabs began in.
    pub tab_from: Option<u32>,
    /// The grid's scroll offset, updated as it scrolls without redrawing the view.
    pub scroll: Rc<StdCell<[f32; 2]>>,
    /// The grid viewport's rect in the window.
    pub viewport: [f32; 4],
    /// The rows and columns currently drawn.
    pub band: Band,
    pub prefs: Prefs,
    /// Something to say about a file, shown in the toolbar.
    pub notice: Option<String>,
    #[cfg(not(target_arch = "wasm32"))]
    pub link: crate::sync::Link,
    #[cfg(unix)]
    pub connect: crate::connect::Connect,
    #[cfg(unix)]
    pub updates: crate::update::Updates,
    /// When unsaved edits are due to be written, on the window's clock.
    save_at: Option<f64>,
    /// The ids of the tables those edits are in.
    unsaved: Vec<String>,
}

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// The local date and time as a spreadsheet serial.
pub fn now_serial() -> f64 {
    let ms = now_ms();
    let offset = i64::from(LocalTime::at(ms).offset) * 1000;
    (ms + offset) as f64 / 86_400_000.0 + date::UNIX_EPOCH
}

impl App {
    pub fn launch() -> Self {
        Self::with(Prefs::open(APP_ID))
    }

    pub fn with(mut prefs: Prefs) -> Self {
        let saved = store::load(&prefs);
        let deleted = store::load_deleted(&mut prefs, now_ms());
        let fresh = saved.is_none();
        let mut docs = saved.unwrap_or_else(|| samples::all(now_ms()));
        if docs.is_empty() {
            docs.push(Doc::new(
                "first".into(),
                String::new(),
                now_ms(),
                Sheet::default(),
            ));
        }
        docs.sort_by_key(|d| std::cmp::Reverse(d.modified));
        let mut app = Self {
            docs,
            open: 0,
            calc: Calc::default(),
            editing: None,
            input: TextEdit::new(""),
            title: TextEdit::new(""),
            search: TextEdit::new(""),
            sidebar: true,
            popover: None,
            more_colors: false,
            over_color: None,
            menu: None,
            swipe: Swipe::default(),
            deleted,
            showing_deleted: false,
            undeletes: Vec::new(),
            clip: None,
            hold: None,
            tab_from: None,
            scroll: Rc::default(),
            viewport: [0.0, 0.0, 900.0, 700.0],
            band: Band::default(),
            prefs,
            notice: None,
            #[cfg(not(target_arch = "wasm32"))]
            link: Default::default(),
            #[cfg(unix)]
            connect: Default::default(),
            #[cfg(unix)]
            updates: Default::default(),
            save_at: None,
            unsaved: Vec::new(),
        };
        if fresh {
            for doc in &app.docs {
                store::save(&mut app.prefs, doc);
            }
            store::save_ids(&mut app.prefs, &app.docs);
        }
        #[cfg(not(target_arch = "wasm32"))]
        app.load_link();
        app.show(0);
        app
    }

    pub fn doc(&self) -> &Doc {
        &self.docs[self.open]
    }

    pub fn doc_mut(&mut self) -> &mut Doc {
        &mut self.docs[self.open]
    }

    pub fn sheet(&self) -> &Sheet {
        &self.doc().sheet
    }

    pub fn sel(&self) -> Selection {
        self.doc().sel
    }

    fn show(&mut self, i: usize) {
        self.open = i;
        self.title = TextEdit::new(self.doc().title.clone());
        self.editing = None;
        self.popover = None;
        self.hold = None;
        self.tab_from = None;
        self.notice = None;
        self.scroll.set([0.0, 0.0]);
        self.recalc();
        self.band = grid::band(self);
    }

    pub fn recalc(&mut self) {
        let sheet = self.doc().sheet.clone();
        self.calc.run(&sheet, now_serial());
    }

    /// Runs one undoable change to the open table.
    pub fn change(&mut self, tx: &mut Tx, f: impl FnOnce(&mut Sheet)) {
        self.change_at(self.open, tx, f);
    }

    /// Runs one undoable change to the table at `i`, which then heads the list.
    pub fn change_at(&mut self, i: usize, tx: &mut Tx, f: impl FnOnce(&mut Sheet)) {
        let doc = &mut self.docs[i];
        let before = (doc.sheet.clone(), doc.sel);
        f(&mut doc.sheet);
        if doc.sheet == before.0 {
            return;
        }
        doc.select(doc.sel);
        doc.undo.push(before);
        if doc.undo.len() > UNDO_LIMIT {
            doc.undo.remove(0);
        }
        doc.redo.clear();
        self.touched_at(i, tx);
    }

    fn touched(&mut self, tx: &mut Tx) {
        self.touched_at(self.open, tx);
    }

    /// Marks a table edited now, which moves it to the top of the list.
    pub fn touched_at(&mut self, i: usize, tx: &mut Tx) {
        self.undeletes.clear();
        let mut doc = self.docs.remove(i);
        doc.modified = now_ms();
        self.notice = None;
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(file) = &mut doc.file {
            file.edited = true;
        }
        if !self.unsaved.contains(&doc.id) {
            self.unsaved.push(doc.id.clone());
        }
        self.docs.insert(0, doc);
        if i == self.open {
            self.open = 0;
            self.recalc();
            self.band = grid::band(self);
        } else if i > self.open {
            self.open += 1;
        }
        let due = tx.clock() + SAVE_AFTER;
        self.save_at = Some(due);
        tx.wake_at(due);
    }

    pub fn undo(&mut self, tx: &mut Tx, redo: bool) {
        if !redo && let Some(id) = self.undeletes.pop() {
            self.showing_deleted = false;
            self.restore(&id, tx);
            return;
        }
        let doc = self.doc_mut();
        let (from, to) = if redo {
            (&mut doc.redo, &mut doc.undo)
        } else {
            (&mut doc.undo, &mut doc.redo)
        };
        let Some((sheet, sel)) = from.pop() else {
            return;
        };
        to.push((
            std::mem::replace(&mut doc.sheet, sheet),
            std::mem::replace(&mut doc.sel, sel),
        ));
        self.touched(tx);
        grid::reveal(self, self.sel().active, tx);
    }

    /// Writes unsaved edits once they are due. Runs every frame.
    pub fn poll(&mut self, clock: f64, tx: &mut Tx) -> bool {
        match self.save_at {
            Some(due) if clock >= due => self.save(),
            Some(due) => tx.wake_at(due),
            None => {}
        }
        self.poll_swipe(clock, tx)
    }

    pub fn save(&mut self) {
        if self.save_at.take().is_some() {
            for id in std::mem::take(&mut self.unsaved) {
                if let Some(doc) = self.docs.iter().find(|d| d.id == id) {
                    store::save(&mut self.prefs, doc);
                }
            }
            store::save_ids(&mut self.prefs, &self.docs);
            #[cfg(not(target_arch = "wasm32"))]
            self.tables_saved();
        }
    }

    /// Leaves whatever is being edited, keeping it.
    pub fn settle(&mut self, tx: &mut Tx) {
        self.commit(tx);
        self.rename(tx);
        self.save();
    }

    pub fn select_doc(&mut self, id: &str, tx: &mut Tx) {
        self.swipe.close();
        if self.doc().id == id {
            return;
        }
        self.settle(tx);
        if let Some(i) = self.docs.iter().position(|d| d.id == id) {
            self.show(i);
            tx.scroll_to_instant(grid::SCROLLER, 0.0, 0.0);
            tx.blur();
            tx.instant();
        }
    }

    pub fn new_doc(&mut self, title: &str, sheet: Sheet, tx: &mut Tx) {
        self.swipe.close();
        self.settle(tx);
        self.search.clear();
        self.showing_deleted = false;
        self.add_doc(title, sheet);
        self.show(0);
        self.touched(tx);
        tx.scroll_to_instant(grid::SCROLLER, 0.0, 0.0);
        tx.blur();
        tx.instant();
    }

    /// Puts a new table at the top of the list, leaving the open one on screen.
    pub fn add_doc(&mut self, title: &str, sheet: Sheet) {
        let now = now_ms();
        let mut id = now;
        while self.docs.iter().any(|d| d.id == id.to_string()) {
            id += 1;
        }
        self.docs
            .insert(0, Doc::new(id.to_string(), title.into(), now, sheet));
        self.open += 1;
    }

    pub fn duplicate_doc(&mut self, id: &str, tx: &mut Tx) {
        self.settle(tx);
        if let Some(d) = self.docs.iter().find(|d| d.id == id) {
            let (title, sheet) = (format!("{} copy", d.title), d.sheet.clone());
            self.new_doc(&title, sheet, tx);
        }
    }

    pub fn delete_doc(&mut self, id: &str, tx: &mut Tx) {
        self.swipe.close();
        self.settle(tx);
        if let Some(i) = self.docs.iter().position(|d| d.id == id) {
            self.remove_doc(i, tx);
            self.undeletes.push(id.into());
            #[cfg(not(target_arch = "wasm32"))]
            self.tables_saved();
        }
    }

    /// Moves the table at `i` to the deleted ones.
    pub fn remove_doc(&mut self, i: usize, tx: &mut Tx) {
        let was_open = i == self.open;
        let doc = self.docs.remove(i);
        self.deleted.insert(0, Deleted { doc, at: now_ms() });
        store::save_deleted(&mut self.prefs, &self.deleted);
        if self.docs.is_empty() {
            self.docs.push(Doc::new(
                now_ms().to_string(),
                String::new(),
                now_ms(),
                Sheet::default(),
            ));
            store::save(&mut self.prefs, &self.docs[0]);
        }
        store::save_ids(&mut self.prefs, &self.docs);
        if was_open {
            self.show(i.min(self.docs.len() - 1));
            tx.scroll_to_instant(grid::SCROLLER, 0.0, 0.0);
        } else if i < self.open {
            self.open -= 1;
        }
    }

    /// Puts a deleted table back in the list where its date places it, and opens it.
    pub fn restore(&mut self, id: &str, tx: &mut Tx) {
        let Some(k) = self.deleted.iter().position(|d| d.doc.id == id) else {
            return;
        };
        self.swipe.close();
        self.settle(tx);
        self.undeletes.retain(|u| u != id);
        let doc = self.deleted.remove(k).doc;
        store::save_deleted(&mut self.prefs, &self.deleted);
        if self.deleted.is_empty() {
            self.showing_deleted = false;
        }
        let i = (self.docs.iter())
            .position(|d| d.modified < doc.modified)
            .unwrap_or(self.docs.len());
        self.docs.insert(i, doc);
        store::save_ids(&mut self.prefs, &self.docs);
        #[cfg(not(target_arch = "wasm32"))]
        self.tables_saved();
        self.show(i);
        tx.scroll_to_instant(grid::SCROLLER, 0.0, 0.0);
        tx.blur();
        tx.instant();
    }

    /// Deletes a deleted table for good.
    pub fn purge(&mut self, id: &str, _: &mut Tx) {
        self.swipe.close();
        self.undeletes.retain(|u| u != id);
        self.deleted.retain(|d| d.doc.id != id);
        store::remove(&mut self.prefs, id);
        store::save_deleted(&mut self.prefs, &self.deleted);
        if self.deleted.is_empty() {
            self.showing_deleted = false;
        }
    }

    /// Whether a table has edits still to be written.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn is_unsaved(&self, id: &str) -> bool {
        self.unsaved.iter().any(|u| u == id)
    }

    /// Whether the title field holds a name still being typed.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn is_renaming(&self) -> bool {
        self.title.text.trim() != self.doc().title
    }

    /// Replaces a table with a version from elsewhere, or adds it.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn take(&mut self, id: &str, saved: store::Saved) {
        let (title, modified) = (saved.title.clone(), saved.modified);
        let sheet = saved.sheet();
        let Some(i) = self.docs.iter().position(|d| d.id == id) else {
            // An edit elsewhere outlives deleting it here.
            if self.deleted.iter().any(|d| d.doc.id == id) {
                self.deleted.retain(|d| d.doc.id != id);
                self.undeletes.retain(|u| u != id);
                store::save_deleted(&mut self.prefs, &self.deleted);
            }
            let doc = Doc::new(id.into(), title, modified, sheet);
            store::save(&mut self.prefs, &doc);
            self.docs.push(doc);
            return;
        };
        if i == self.open && !self.is_renaming() {
            self.title = TextEdit::new(title.clone());
        }
        let doc = &mut self.docs[i];
        (doc.title, doc.modified) = (title, modified);
        doc.undo
            .push((std::mem::replace(&mut doc.sheet, sheet), doc.sel));
        doc.redo.clear();
        doc.select(doc.sel);
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(file) = &mut doc.file {
            file.edited = true;
        }
        store::save(&mut self.prefs, doc);
        if i == self.open {
            self.recalc();
            self.band = grid::band(self);
        }
    }

    /// Takes the title field's text as the open table's name.
    pub fn rename(&mut self, tx: &mut Tx) {
        let title = self.title.text.trim().to_string();
        if title != self.doc().title {
            self.doc_mut().title = title;
            self.touched(tx);
        }
    }

    /// Names the table at `i`, unless the title field holds a name still being typed.
    pub fn rename_at(&mut self, i: usize, title: &str, tx: &mut Tx) -> Result<(), String> {
        if i == self.open {
            if self.title.text.trim() != self.docs[i].title {
                return Err("The person is renaming this table. Try again shortly.".into());
            }
            self.title = TextEdit::new(title);
        }
        if self.docs[i].title != title {
            self.docs[i].title = title.into();
            self.touched_at(i, tx);
        }
        Ok(())
    }

    /// The tables that match the search, in list order.
    pub fn listed(&self) -> impl Iterator<Item = &Doc> {
        let q = self.search.text.trim().to_lowercase();
        let docs: Box<dyn Iterator<Item = &Doc>> = if self.showing_deleted {
            Box::new(self.deleted.iter().map(|d| &d.doc))
        } else {
            Box::new(self.docs.iter())
        };
        docs.filter(move |d| {
            q.is_empty()
                || d.title.to_lowercase().contains(&q)
                || d.sheet
                    .cells()
                    .values()
                    .any(|c| c.input.to_lowercase().contains(&q))
        })
    }
}

//! CSV files opened in place: the table stays tied to its file, and Save writes back to it in the
//! shape it was read in.

use std::path::{Path, PathBuf};

use rune::{FileDialogOptions, LiveRegion, Tx};
use serde::{Deserialize, Serialize};

use crate::app::App;
use crate::engine::refs::{MAX_COLS, MAX_ROWS};
use crate::engine::{Pos, Sheet, delimited};
use crate::grid;

/// The file a table was opened from or last saved to.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CsvFile {
    pub path: PathBuf,
    sep: char,
    bom: bool,
    crlf: bool,
    final_newline: bool,
    /// A hash of the file's bytes as last read or written, to notice other apps' changes.
    hash: u64,
    /// The table has changed since.
    pub edited: bool,
}

impl CsvFile {
    pub fn name(&self) -> String {
        (self.path.file_name()).map_or_else(String::new, |n| n.to_string_lossy().into_owned())
    }
}

/// FNV-1a, which gives the same answer from one version of the app to the next.
fn hash(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// The separator the first line uses most, outside quotes. Excel writes `;` where the comma is the
/// decimal mark.
fn separator(path: &Path, text: &str) -> char {
    if (path.extension()).is_some_and(|e| e.eq_ignore_ascii_case("tsv")) {
        return '\t';
    }
    let mut counts = [(',', 0), (';', 0), ('\t', 0)];
    let mut quoted = false;
    for c in text.chars() {
        match c {
            '"' => quoted = !quoted,
            '\r' | '\n' if !quoted => break,
            c if !quoted => {
                if let Some((_, n)) = counts.iter_mut().find(|(sep, _)| *sep == c) {
                    *n += 1;
                }
            }
            _ => {}
        }
    }
    // Reversed, so that a tie goes to the comma.
    let best = counts.into_iter().rev().max_by_key(|(_, n)| *n);
    best.filter(|(_, n)| *n > 0).map_or(',', |(sep, _)| sep)
}

struct Read {
    sheet: Sheet,
    /// `None` when saving back would lose something, so the table is only a copy.
    file: Option<CsvFile>,
    warning: Option<&'static str>,
}

fn read(path: &Path, bytes: &[u8]) -> Read {
    let utf8 = std::str::from_utf8(bytes).is_ok();
    let text = String::from_utf8_lossy(bytes);
    let sep = separator(path, text.strip_prefix('\u{feff}').unwrap_or(&text));
    let rows = delimited::read(&text, sep);
    let fits = rows.len() <= MAX_ROWS as usize && rows.iter().all(|r| r.len() <= MAX_COLS as usize);
    let mut sheet = Sheet::default();
    for (r, row) in rows.iter().take(MAX_ROWS as usize).enumerate() {
        for (c, input) in row.iter().enumerate().filter(|(_, i)| !i.is_empty()) {
            sheet.enter(Pos::new(c as u32, r as u32), input);
        }
    }
    sheet.header = true;
    let warning = if !utf8 {
        Some("Not UTF-8 text, so this is a copy. The file is left as it is.")
    } else if !fits {
        Some("Too big to show in full, so this is a copy. The file is left as it is.")
    } else {
        None
    };
    let file = warning.is_none().then(|| CsvFile {
        path: path.into(),
        sep,
        bom: bytes.starts_with("\u{feff}".as_bytes()),
        crlf: text.contains("\r\n"),
        final_newline: text.ends_with(['\r', '\n']),
        hash: hash(bytes),
        edited: false,
    });
    Read {
        sheet,
        file,
        warning,
    }
}

/// Writes beside the file and then swaps it in, so a failure leaves the old one whole.
fn replace(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut name = std::ffi::OsString::from(".");
    name.push(path.file_name().unwrap_or_default());
    name.push(".saving");
    let temp = path.with_file_name(name);
    let written = std::fs::write(&temp, bytes).and_then(|()| {
        if let Ok(meta) = std::fs::metadata(path) {
            std::fs::set_permissions(&temp, meta.permissions())?;
        }
        std::fs::rename(&temp, path)
    });
    if written.is_err() {
        std::fs::remove_file(&temp).ok();
    }
    written
}

impl App {
    /// Says something in the toolbar until the next edit or table.
    fn notify(&mut self, message: impl Into<String>, tx: &mut Tx) {
        let message = message.into();
        tx.announce(message.clone(), LiveRegion::Assertive);
        self.notice = Some(message);
    }

    pub fn pick_csv(&mut self, tx: &mut Tx) {
        let options = FileDialogOptions {
            title: "Open CSV".into(),
            filters: vec![(
                "Tables".into(),
                vec!["csv".into(), "tsv".into(), "txt".into()],
            )],
            ..Default::default()
        };
        tx.open_file(options, |s: &mut Self, picked, tx| {
            if let Ok(Some(path)) = picked {
                s.open_csv(&path, tx);
            }
        });
    }

    /// Opens a file, or goes to the table already tied to it.
    pub fn open_csv(&mut self, path: &Path, tx: &mut Tx) {
        self.settle(tx);
        let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.into());
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(e) => return self.notify(format!("Couldn’t open: {e}"), tx),
        };
        let tied = (self.docs.iter()).find(|d| d.file.as_ref().is_some_and(|f| f.path == path));
        if let Some(doc) = tied {
            let id = doc.id.clone();
            let changed = (doc.file.as_ref()).is_some_and(|f| f.hash != hash(&bytes));
            self.select_doc(&id, tx);
            if changed {
                self.reload(&path, &bytes, tx);
            }
            return;
        }
        let read = read(&path, &bytes);
        let title =
            (path.file_stem()).map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        self.new_doc(&title, read.sheet, tx);
        self.doc_mut().file = read.file;
        self.keep_file();
        if let Some(warning) = read.warning {
            self.notify(warning, tx);
        }
    }

    /// Takes another app's version of the open table's file, as one step Undo can take back.
    fn reload(&mut self, path: &Path, bytes: &[u8], tx: &mut Tx) {
        let read = read(path, bytes);
        let Some(file) = read.file else {
            return self.notify(read.warning.unwrap_or_default(), tx);
        };
        let unsaved = self.doc().file.as_ref().is_some_and(|f| f.edited);
        self.change(tx, |s| *s = read.sheet);
        self.doc_mut().file = Some(file);
        self.keep_file();
        if unsaved {
            self.notify("Reloaded the file. Undo brings back your version.", tx);
        }
    }

    /// Writes the open table's file record along with the table.
    fn keep_file(&mut self) {
        crate::store::save(&mut self.prefs, &self.docs[self.open]);
        crate::store::save_ids(&mut self.prefs, &self.docs);
    }

    /// Writes the open table back to its file, asking where if it has none.
    pub fn save_csv(&mut self, tx: &mut Tx) {
        self.settle(tx);
        let Some(file) = self.doc().file.clone() else {
            return self.save_csv_as(tx);
        };
        let same = match std::fs::read(&file.path) {
            Ok(bytes) => hash(&bytes) == file.hash,
            // Saving puts back a file that was moved or deleted.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
            Err(e) => return self.notify(format!("Couldn’t save: {e}"), tx),
        };
        if !same && file.path.exists() {
            return self.notify(
                "Another app changed this file. Open it again, or use Save As.",
                tx,
            );
        }
        // An untouched file keeps every byte it had.
        if same && !file.edited {
            return;
        }
        self.write_csv(file, tx);
    }

    pub fn save_csv_as(&mut self, tx: &mut Tx) {
        self.settle(tx);
        let doc = self.doc();
        let name = doc.file.as_ref().map_or_else(
            || {
                let title = if doc.title.is_empty() {
                    "Untitled"
                } else {
                    &doc.title
                };
                format!("{}.csv", title.replace(['/', ':'], "-"))
            },
            CsvFile::name,
        );
        let id = doc.id.clone();
        let options = FileDialogOptions {
            title: "Save As".into(),
            file_name: Some(name),
            ..Default::default()
        };
        tx.save_file(options, move |s: &mut Self, picked, tx| {
            if let Ok(Some(path)) = picked {
                s.save_to(&id, &path, tx);
            }
        });
    }

    /// Ties the table `id` to the file at `path`, and writes it there.
    pub fn save_to(&mut self, id: &str, path: &Path, tx: &mut Tx) {
        self.select_doc(id, tx);
        if self.doc().id != id {
            return;
        }
        self.settle(tx);
        let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.into());
        let old = self.doc().file.clone();
        let tsv = (path.extension()).is_some_and(|e| e.eq_ignore_ascii_case("tsv"));
        let sep = match &old {
            _ if tsv => '\t',
            Some(f) if f.sep != '\t' => f.sep,
            _ => ',',
        };
        let file = CsvFile {
            path,
            sep,
            bom: old.as_ref().is_some_and(|f| f.bom),
            crlf: old.as_ref().is_some_and(|f| f.crlf),
            final_newline: old.as_ref().is_none_or(|f| f.final_newline),
            hash: 0,
            edited: true,
        };
        self.write_csv(file, tx);
    }

    /// What was typed, so that `007` and dates stay as they were; formulas give their results.
    fn file_text(&self, file: &CsvFile) -> String {
        let sheet = self.sheet();
        let filled = || (sheet.cells().iter()).filter(|(_, c)| !c.input.is_empty());
        let cols = filled().map(|(p, _)| p.col + 1).max().unwrap_or(0);
        let rows = filled().map(|(p, _)| p.row + 1).max().unwrap_or(0);
        let cell = |p: Pos| {
            let input = sheet.input(p);
            if input.starts_with('=') {
                self.calc.display(sheet, p)
            } else {
                input.to_string()
            }
        };
        let row = |r| (0..cols).map(|c| cell(Pos::new(c, r))).collect();
        let mut text = delimited::write((0..rows).map(row), file.sep);
        if file.final_newline && rows > 0 {
            text.push('\n');
        }
        if file.crlf {
            // Line breaks inside quoted cells become CRLF too, as Excel writes them.
            text = text.replace("\r\n", "\n").replace('\n', "\r\n");
        }
        if file.bom {
            text.insert(0, '\u{feff}');
        }
        text
    }

    fn write_csv(&mut self, mut file: CsvFile, tx: &mut Tx) {
        let text = self.file_text(&file);
        if let Err(e) = replace(&file.path, text.as_bytes()) {
            return self.notify(format!("Couldn’t save: {e}"), tx);
        }
        file.hash = hash(text.as_bytes());
        file.edited = false;
        self.doc_mut().file = Some(file);
        self.keep_file();
        self.notice = None;
        self.band = grid::band(self);
        tx.announce("Saved", LiveRegion::Polite);
    }
}

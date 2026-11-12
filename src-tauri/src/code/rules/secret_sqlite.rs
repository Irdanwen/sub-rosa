//! The cells of a served SQLite database (`credentials.db` of gcloud), read
//! from memory, read-only (lot C3.5, eighth and ninth passes, D7-5, D8-2).
//! Each column of each row of each table is a field, named by its column.
//!
//! A database is a program as much as data: its schema may compute what a
//! read returns. So:
//! - views are never read (their SQL would run);
//! - a schema that declares a generated column or a virtual table is
//!   refused before any row is read (`None`: the caller falls back to the
//!   printable strings, bounded): a generated column runs its expression on
//!   every read, and a virtual table runs its module's code. Both are asked
//!   of SQLite itself, as it parsed the schema, never read from the
//!   schema's text, which a comment or a line break may disguise
//!   (`AS/**/(`, D9-6): see [`computes`];
//! - `trusted_schema` is off: SQLite then refuses to run, from the schema
//!   (views, triggers, defaults, `CHECK` constraints, indexes on
//!   expressions), any function not marked innocuous and any virtual
//!   table. It does NOT stop the innocuous functions (`printf`, `zeroblob`,
//!   which the eighth audit used to make a 100 MB cell from 8 KB): hence the
//!   refusal above and the limits below;
//! - no value may exceed 64 KiB and no statement 64 KiB
//!   (`SQLITE_LIMIT_LENGTH`, `SQLITE_LIMIT_SQL_LENGTH`), set before any
//!   query; the page cache is 1 MiB; at most 50,000 cells and 8 MiB of text
//!   are read, and a step budget stops a long query.
//!
//! The SQLite is the one the app already links (`libsqlite3-sys`, bundled by
//! sqlx); the database is opened with `sqlite3_deserialize`, so no copy of a
//! secret file is ever written to disk.

use std::ffi::{c_char, c_int, c_void, CStr, CString};

use libsqlite3_sys as ffi;

/// No value longer than this (a cell, a string a function returns).
const MAX_VALUE: c_int = 64 * 1024;
/// At most this many cells are read.
const MAX_CELLS: usize = 50_000;
/// At most this many bytes of text are read.
const MAX_TEXT: usize = 8 * 1024 * 1024;
/// At most this many virtual machine steps (in thousands, by the progress
/// handler's period).
const MAX_STEPS_THOUSANDS: u32 = 50_000;

/// One cell: its column's name, its text.
pub type Cell = (String, String);

/// What a reading of a database gave (D10-3): a reading that ended early
/// is never taken for a whole one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reading {
    /// Every row of every table read, each query to its end
    /// (`SQLITE_DONE`).
    Complete(Vec<Cell>),
    /// The cells read before the reading ended early: the cap of cells or
    /// of text, an error (a corrupt page, a value over the limit), the
    /// step budget.
    Partial(Vec<Cell>),
    /// Not read: not a database, a schema that computes, a schema SQLite
    /// cannot answer about.
    Failed,
}

/// How one query ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ended {
    /// `SQLITE_DONE`: every row.
    Done,
    /// The caller asked to stop (a cap).
    Stopped,
    /// It could not run, or a step failed (an error, an interruption).
    Failed,
}

/// The reading of the database in `bytes` ([`Reading`]).
#[must_use]
pub fn read(bytes: &[u8]) -> Reading {
    if bytes.len() < 100 || !bytes.starts_with(b"SQLite format 3\0") {
        return Reading::Failed;
    }
    let Some(db) = Database::open(bytes) else {
        return Reading::Failed;
    };
    // A generated column or a virtual table, or a schema SQLite cannot
    // answer about: refused (see the module).
    if computes(&db) != Some(false) {
        return Reading::Failed;
    }
    let Some(tables) = db.strings("SELECT name FROM sqlite_master WHERE type = 'table'") else {
        return Reading::Failed;
    };
    let mut out = Vec::new();
    let mut text = 0usize;
    let mut whole = true;
    for table in tables {
        let query = format!("SELECT * FROM \"{}\"", table.replace('"', "\"\""));
        match db.each_cell(&query, |column, value| {
            text += value.len();
            out.push((column.to_string(), value.to_string()));
            out.len() < MAX_CELLS && text < MAX_TEXT
        }) {
            Ended::Done => {}
            Ended::Stopped => {
                whole = false;
                break;
            }
            // The next table may still read (a corrupt page is one
            // table's).
            Ended::Failed => whole = false,
        }
    }
    if whole {
        Reading::Complete(out)
    } else {
        Reading::Partial(out)
    }
}

/// The cells of the database in `bytes`, read whole or in part ([`read`]);
/// `None` when it was not read.
#[must_use]
pub fn cells(bytes: &[u8]) -> Option<Vec<Cell>> {
    match read(bytes) {
        Reading::Complete(cells) | Reading::Partial(cells) => Some(cells),
        Reading::Failed => None,
    }
}

/// A virtual table, as SQLite knows it: a table whose kind is not a
/// table's nor a view's (`virtual`, or the `shadow` tables a virtual one
/// keeps), a table without a page of its own (a virtual table's `rootpage`
/// is 0), or SQL that SQLite wrote as `CREATE VIRTUAL`.
const VIRTUAL_TABLES: &str = "SELECT \
     (SELECT count(*) FROM pragma_table_list WHERE type NOT IN ('table', 'view')) \
     + (SELECT count(*) FROM sqlite_schema WHERE type = 'table' \
        AND (rootpage IS NULL OR rootpage < 1 OR sql LIKE 'CREATE VIRTUAL%'))";

/// A generated column, as SQLite knows it: `pragma_table_xinfo` says
/// `hidden` 2 (computed on every read) or 3 (computed when written).
const GENERATED_COLUMNS: &str = "SELECT count(*) FROM sqlite_schema AS s \
     JOIN pragma_table_xinfo(s.name) AS c \
     WHERE s.type = 'table' AND c.hidden IN (2, 3)";

/// Whether the schema computes what a read returns: a virtual table or a
/// generated column, asked of SQLite itself (D9-6: the text of the schema
/// is never read, so `AS/**/(`, a mixed case or a line break changes
/// nothing); `None` when SQLite could not answer, which the caller refuses
/// too. The virtual tables are asked first: `pragma_table_xinfo` would
/// open one.
fn computes(db: &Database) -> Option<bool> {
    let any = |sql: &str| -> Option<bool> { Some(db.strings(sql)?.first()?.trim() != "0") };
    Some(any(VIRTUAL_TABLES)? || any(GENERATED_COLUMNS)?)
}

/// A handle, and the step count its progress handler keeps (boxed, so its
/// address holds; freed after the handle is closed, fields drop after
/// `drop`).
struct Database {
    db: *mut ffi::sqlite3,
    _steps: Box<u32>,
}

impl Drop for Database {
    fn drop(&mut self) {
        // SAFETY: the handle came from `sqlite3_open_v2` and is closed once.
        unsafe {
            ffi::sqlite3_close(self.db);
        }
    }
}

extern "C" fn budget(steps: *mut c_void) -> c_int {
    // SAFETY: `steps` points at the boxed `u32` of the `Database` whose
    // handle calls this; the box outlives the handle (see `Database`).
    let steps = unsafe { &mut *steps.cast::<u32>() };
    *steps += 1;
    c_int::from(*steps > MAX_STEPS_THOUSANDS)
}

impl Database {
    fn open(bytes: &[u8]) -> Option<Self> {
        let mut db: *mut ffi::sqlite3 = std::ptr::null_mut();
        let name = CString::new(":memory:").ok()?;
        // SAFETY: plain FFI calls on a handle this function owns; the
        // buffer handed to `sqlite3_deserialize` is allocated by SQLite
        // (`sqlite3_malloc64`) and freed by it (`FREEONCLOSE`).
        unsafe {
            let flags = ffi::SQLITE_OPEN_READWRITE | ffi::SQLITE_OPEN_CREATE;
            if ffi::sqlite3_open_v2(name.as_ptr(), &mut db, flags, std::ptr::null())
                != ffi::SQLITE_OK
            {
                ffi::sqlite3_close(db);
                return None;
            }
            let mut steps = Box::new(0u32);
            let counter = (&mut *steps as *mut u32).cast::<c_void>();
            let database = Database { db, _steps: steps };
            let size = i64::try_from(bytes.len()).ok()?;
            let buffer = ffi::sqlite3_malloc64(bytes.len() as u64).cast::<u8>();
            if buffer.is_null() {
                return None;
            }
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), buffer, bytes.len());
            let main = CString::new("main").ok()?;
            let code = ffi::sqlite3_deserialize(
                db,
                main.as_ptr(),
                buffer,
                size,
                size,
                ffi::SQLITE_DESERIALIZE_FREEONCLOSE | ffi::SQLITE_DESERIALIZE_READONLY,
            );
            if code != ffi::SQLITE_OK {
                return None;
            }
            ffi::sqlite3_progress_handler(db, 1000, Some(budget), counter);
            ffi::sqlite3_limit(db, ffi::SQLITE_LIMIT_LENGTH, MAX_VALUE);
            ffi::sqlite3_limit(db, ffi::SQLITE_LIMIT_SQL_LENGTH, MAX_VALUE);
            database.run("PRAGMA trusted_schema = OFF");
            database.run("PRAGMA cache_size = -1024");
            Some(database)
        }
    }

    fn run(&self, sql: &str) {
        let _ = self.each_cell(sql, |_, _| true);
    }

    /// The text of every cell `sql` gives; `None` unless it ran to its end.
    fn strings(&self, sql: &str) -> Option<Vec<String>> {
        let mut out = Vec::new();
        let ended = self.each_cell(sql, |_, value| {
            out.push(value.to_string());
            true
        });
        (ended == Ended::Done).then_some(out)
    }

    /// Runs `sql`, giving `each` every cell as text, and says how it ended
    /// ([`Ended`]): only `SQLITE_DONE` is a reading to the end (D10-3).
    fn each_cell(&self, sql: &str, mut each: impl FnMut(&str, &str) -> bool) -> Ended {
        let Ok(sql) = CString::new(sql) else {
            return Ended::Failed;
        };
        let mut statement: *mut ffi::sqlite3_stmt = std::ptr::null_mut();
        // SAFETY: the statement is prepared on this handle and finalized
        // before return; column pointers are read before the next step.
        unsafe {
            if ffi::sqlite3_prepare_v2(
                self.db,
                sql.as_ptr(),
                -1,
                &mut statement,
                std::ptr::null_mut(),
            ) != ffi::SQLITE_OK
            {
                ffi::sqlite3_finalize(statement);
                return Ended::Failed;
            }
            let columns = ffi::sqlite3_column_count(statement);
            let ended = loop {
                match ffi::sqlite3_step(statement) {
                    ffi::SQLITE_ROW => {}
                    ffi::SQLITE_DONE => break Ended::Done,
                    _ => break Ended::Failed,
                }
                let mut going = true;
                for column in 0..columns {
                    let name = text(ffi::sqlite3_column_name(statement, column));
                    let value = ffi::sqlite3_column_text(statement, column);
                    let length = ffi::sqlite3_column_bytes(statement, column);
                    if value.is_null() || length <= 0 {
                        continue;
                    }
                    let bytes = std::slice::from_raw_parts(value, length as usize);
                    let value = String::from_utf8_lossy(bytes);
                    if !each(&name, &value) {
                        going = false;
                        break;
                    }
                }
                if !going {
                    break Ended::Stopped;
                }
            };
            ffi::sqlite3_finalize(statement);
            ended
        }
    }
}

/// A C string from SQLite, as text.
fn text(pointer: *const c_char) -> String {
    if pointer.is_null() {
        return String::new();
    }
    // SAFETY: SQLite returns NUL-terminated strings valid until the next
    // step; the text is copied at once.
    unsafe { CStr::from_ptr(pointer) }
        .to_string_lossy()
        .into_owned()
}

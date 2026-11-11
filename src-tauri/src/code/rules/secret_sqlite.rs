//! The cells of a served SQLite database (`credentials.db` of gcloud), read
//! from memory, read-only (lot C3.5, eighth pass, D7-5). Each column of each
//! row of each table is a field, named by its column. Views are never read
//! (their SQL would run), the schema is not trusted, and the work is bounded
//! (a step budget through the progress handler, a cap on rows and bytes).
//!
//! The SQLite is the one the app already links (`libsqlite3-sys`, bundled by
//! sqlx); the database is opened with `sqlite3_deserialize`, so no copy of a
//! secret file is ever written to disk.

use std::ffi::{c_char, c_int, c_void, CStr, CString};

use libsqlite3_sys as ffi;

/// At most this many cells are read.
const MAX_CELLS: usize = 50_000;
/// At most this many bytes of text are read.
const MAX_TEXT: usize = 8 * 1024 * 1024;
/// At most this many virtual machine steps (in thousands, by the progress
/// handler's period).
const MAX_STEPS_THOUSANDS: u32 = 50_000;

/// One cell: its column's name, its text.
pub type Cell = (String, String);

/// The cells of the database in `bytes`; `None` when it does not open as
/// one.
#[must_use]
pub fn cells(bytes: &[u8]) -> Option<Vec<Cell>> {
    if bytes.len() < 100 || !bytes.starts_with(b"SQLite format 3\0") {
        return None;
    }
    let db = Database::open(bytes)?;
    let tables = db.strings("SELECT name FROM sqlite_master WHERE type = 'table'")?;
    let mut out = Vec::new();
    let mut text = 0usize;
    for table in tables {
        let query = format!("SELECT * FROM \"{}\"", table.replace('"', "\"\""));
        if !db.each_cell(&query, |column, value| {
            text += value.len();
            out.push((column.to_string(), value.to_string()));
            out.len() < MAX_CELLS && text < MAX_TEXT
        }) {
            break;
        }
    }
    Some(out)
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
            database.run("PRAGMA trusted_schema = OFF");
            Some(database)
        }
    }

    fn run(&self, sql: &str) {
        let _ = self.each_cell(sql, |_, _| true);
    }

    fn strings(&self, sql: &str) -> Option<Vec<String>> {
        let mut out = Vec::new();
        let finished = self.each_cell(sql, |_, value| {
            out.push(value.to_string());
            true
        });
        finished.then_some(out)
    }

    /// Runs `sql`, giving `each` every cell as text; `false` when it could
    /// not run or `each` asked to stop.
    fn each_cell(&self, sql: &str, mut each: impl FnMut(&str, &str) -> bool) -> bool {
        let Ok(sql) = CString::new(sql) else {
            return false;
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
                return false;
            }
            let columns = ffi::sqlite3_column_count(statement);
            let mut going = true;
            while going && ffi::sqlite3_step(statement) == ffi::SQLITE_ROW {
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
            }
            ffi::sqlite3_finalize(statement);
            going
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

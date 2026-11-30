//! How a database file of the app is opened (lot X1, second pass, B5).

use std::path::Path;

use sqlx_sqlite::SqliteConnectOptions;

/// The options that open the database at `path`, by its file name, never a
/// URL made from it: a URL reads `?` as its query, `#` as its fragment and
/// `%XX` as an escape, so a folder whose path holds one (Windows' canonical
/// `\\?\C:\...`, a person's folder named `a#b` or `100%25`) opened another
/// file, or none.
#[must_use]
pub fn options(path: &Path) -> SqliteConnectOptions {
    SqliteConnectOptions::new().filename(path)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
#[path = "open_tests.rs"]
mod tests;

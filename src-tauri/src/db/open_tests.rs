//! The app's database opens the file its path names, whatever the path
//! holds (lot X1, second pass, B5).

use super::options;

/// The folder names a URL reads otherwise than a file name: `%41` (an
/// escape, `A`), `#` (a fragment), and on Unix `?` (a query; Windows
/// refuses it in a name).
fn trap_names() -> Vec<&'static str> {
    let mut names = vec!["data%41dir", "data#dir"];
    if cfg!(unix) {
        names.push("data?dir");
    }
    names
}

#[tokio::test]
async fn a_database_under_a_folder_a_url_would_misread_opens_its_own_file() {
    let base = tempfile::tempdir().unwrap();
    let base = std::fs::canonicalize(base.path()).unwrap();
    for name in trap_names() {
        let folder = base.join(name);
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("june.db");
        let pool = sqlx_sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(options(&path).create_if_missing(true))
            .await
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        sqlx::query::query("CREATE TABLE here (x INTEGER)")
            .execute(&pool)
            .await
            .unwrap();
        pool.close().await;
        assert!(path.is_file(), "{name}: the database is not at its path");
    }
    // What a URL would have opened instead: none of it exists.
    let misread = [base.join("dataAdir").join("june.db"), base.join("data")];
    for path in misread {
        assert!(
            !path.exists(),
            "a misread path was opened: {}",
            path.display()
        );
    }
}

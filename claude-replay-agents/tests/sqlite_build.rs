//! #s1499: how the SQLite this workspace links was built. Every crate shares one copy of it, so one
//! test speaks for all of them, and for a program that links these crates beside its own.
use rusqlite::Connection;

/// libsqlite3-sys up to 0.38 built SQLite with `SQLITE_ENABLE_MEMORY_MANAGEMENT`. That puts every
/// connection of a process on one page cache behind one lock, so two threads reading two different
/// databases wait for each other. rusqlite 0.41 was the first to leave it out. SQLite names the
/// options it was built with, without their `SQLITE_` prefix.
#[test]
fn sqlite_is_built_without_one_page_cache_for_all_connections() {
    let db = Connection::open_in_memory().unwrap();
    let options: Vec<String> = db
        .prepare("PRAGMA compile_options")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    assert!(
        options.iter().any(|o| o == "THREADSAFE=1"),
        "SQLite did not list the options it was built with: {options:?}"
    );
    assert!(
        !options.iter().any(|o| o == "ENABLE_MEMORY_MANAGEMENT"),
        "all connections of a process share one page cache and its lock again: {options:?}"
    );
}

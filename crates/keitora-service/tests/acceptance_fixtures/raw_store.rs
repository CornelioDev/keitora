// SPDX-License-Identifier: MIT OR Apache-2.0

//! Direct access to a stopped service's `keitora.db`, for acceptance tests
//! that must reach states the service never writes itself: a row written
//! by an earlier build, or a value tampered with.
//!
//! An integration test of this package includes it with
//!
//! ```text
//! #[path = "acceptance_fixtures/raw_store.rs"]
//! mod raw_store;
//! ```
//!
//! right after `#![cfg(test)]`. It is under `tests/acceptance_fixtures/`,
//! so it is an acceptance test (`**/tests/acceptance*`): only the QA
//! engineer changes it, in a `test(` commit of its own. It knows nothing of
//! the schema: it searches every column of every table, as T-2.7's own
//! copy of these helpers does.

use std::path::Path;

use keitora_service::store::DB_FILE_NAME;
use rusqlite::{Connection, OpenFlags};

/// An SQL identifier, quoted.
fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// Every `(table, column)` of the tables in the database.
fn columns(connection: &Connection) -> Vec<(String, String)> {
    let mut tables_query = connection
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite%'")
        .expect("couldn't list the tables");
    let tables: Vec<String> = tables_query
        .query_map([], |row| row.get(0))
        .expect("couldn't list the tables")
        .collect::<Result<_, _>>()
        .expect("couldn't read a table name");
    let mut found = Vec::new();
    for table in tables {
        let mut columns_query = connection
            .prepare("SELECT name FROM pragma_table_info(?1)")
            .expect("couldn't list the columns");
        let names: Vec<String> = columns_query
            .query_map([table.as_str()], |row| row.get(0))
            .expect("couldn't list the columns")
            .collect::<Result<_, _>>()
            .expect("couldn't read a column name");
        for name in names {
            found.push((table.clone(), name));
        }
    }
    found
}

/// Replaces `from` with `to` inside every stored value of the database in
/// `dir` that contains it, in every column of every table, keeping each
/// value's type, and returns how many rows changed. The service must not
/// be running on `dir`.
pub(crate) fn replace_stored_text(dir: &Path, from: &str, to: &str) -> usize {
    let connection =
        Connection::open_with_flags(dir.join(DB_FILE_NAME), OpenFlags::SQLITE_OPEN_READ_WRITE)
            .expect("couldn't open the database file directly");
    connection
        .execute_batch("PRAGMA ignore_check_constraints = ON;")
        .expect("couldn't turn off CHECK constraints");
    let mut changed: usize = 0;
    for (table, column) in columns(&connection) {
        let table = quoted(&table);
        let column = quoted(&column);
        let sql = format!(
            "UPDATE {table} SET {column} = CASE typeof({column}) \
               WHEN 'blob' THEN CAST(replace(CAST({column} AS TEXT), ?1, ?2) AS BLOB) \
               ELSE replace({column}, ?1, ?2) END \
             WHERE instr(CAST({column} AS BLOB), CAST(?1 AS BLOB)) > 0"
        );
        let rows = connection
            .execute(&sql, [from, to])
            .expect("couldn't change the database");
        changed = changed.checked_add(rows).expect("too many rows");
    }
    changed
}

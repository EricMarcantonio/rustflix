//! Row-reading helpers shared by the repositories.
//!
//! Every "fetch at most one row" query in this crate has the same shape: prepare, query, map the
//! first row if there is one. `rusqlite`'s `query_row` cannot express it directly because it
//! reports "no rows" as an error, which would force each caller to inspect the error kind to
//! tell "absent" from "broken". This module keeps that distinction in one place.

use rusqlite::Connection;

use crate::error::StorageError;

/// Runs `sql` with `params` and maps its first row, returning `None` when nothing matched.
pub(crate) fn query_optional<T>(
    conn: &Connection,
    sql: &str,
    params: impl rusqlite::Params,
    map: impl FnOnce(&rusqlite::Row<'_>) -> rusqlite::Result<T>,
) -> Result<Option<T>, StorageError> {
    let mut stmt = conn.prepare(sql)?;
    let mut rows = stmt.query(params)?;
    match rows.next()? {
        Some(row) => Ok(Some(map(row)?)),
        None => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Database;

    #[test]
    fn a_missing_row_is_none_and_an_error_is_still_an_error() {
        let db = Database::open_in_memory().unwrap();
        let conn = db.connection().unwrap();
        let missing = query_optional(&conn, "SELECT 1 WHERE 0", [], |row| row.get::<_, i64>(0));
        assert!(matches!(missing, Ok(None)));

        let present = query_optional(&conn, "SELECT 7", [], |row| row.get::<_, i64>(0)).unwrap();
        assert_eq!(present, Some(7));

        let broken = query_optional(&conn, "SELECT * FROM no_such_table", [], |row| {
            row.get::<_, i64>(0)
        });
        assert!(matches!(broken, Err(StorageError::Sqlite(_))));
    }
}

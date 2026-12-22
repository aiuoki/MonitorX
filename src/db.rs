//! SQLite helpers shared by both databases.
use rusqlite::types::ValueRef;
use rusqlite::{Connection, Params, Row, Transaction};
use serde_json::{Map, Value, json};
use std::path::Path;

pub type Res<T> = Result<T, String>;

pub fn open(path: &Path, schema: &str) -> rusqlite::Result<Connection> {
    let c = Connection::open(path)?;
    c.busy_timeout(std::time::Duration::from_secs(5))?;
    c.execute_batch("PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL; PRAGMA cache_size = -1024;")?;
    c.execute_batch(schema)?;
    Ok(c)
}

/// A row as a JSON object keyed by column name.
pub fn to_map(row: &Row) -> rusqlite::Result<Map<String, Value>> {
    let st: &rusqlite::Statement = row.as_ref();
    let mut m = Map::new();
    for i in 0..st.column_count() {
        let v = match row.get_ref(i)? {
            ValueRef::Null | ValueRef::Blob(_) => Value::Null,
            ValueRef::Integer(n) => json!(n),
            ValueRef::Real(f) => json!(f),
            ValueRef::Text(t) => json!(String::from_utf8_lossy(t)),
        };
        m.insert(st.column_name(i)?.to_string(), v);
    }
    Ok(m)
}

pub fn rows(c: &Connection, sql: &str, p: impl Params) -> rusqlite::Result<Vec<Map<String, Value>>> {
    let mut st = c.prepare_cached(sql)?;
    let out = st.query_map(p, |r| to_map(r))?.collect();
    out
}

pub fn f(m: &Map<String, Value>, k: &str) -> f64 {
    m.get(k).and_then(Value::as_f64).unwrap_or(0.0)
}

/// The search text as a literal LIKE pattern (used with ESCAPE '\').
pub fn like(q: &str) -> String {
    let mut p = String::from("%");
    for c in q.chars() {
        if matches!(c, '\\' | '%' | '_') {
            p.push('\\');
        }
        p.push(c);
    }
    p + "%"
}

/// Writes a compact, consistent copy of the whole database (a standalone file).
pub fn export(c: &Connection, to: &Path) -> Res<()> {
    c.execute("VACUUM INTO ?", [to.to_string_lossy()]).map(|_| ()).map_err(|e| e.to_string())
}

/// Merges the listed tables of an exported file. Rows already here are kept, so importing twice
/// adds nothing. Each table has a condition for its new rows; `first` runs before them, in the same
/// transaction, and is told which tables the file has. Returns how many rows each table gained.
pub fn import(c: &mut Connection, from: &Path, tables: &[(&str, &str, &str)], first: impl FnOnce(&Transaction, &dyn Fn(&str) -> bool) -> rusqlite::Result<Map<String, Value>>) -> Res<Map<String, Value>> {
    const NOT_OURS: &str = "not a history file from this app";
    c.execute("ATTACH DATABASE ? AS imp", [from.to_string_lossy()]).map_err(|_| NOT_OURS.to_string())?;
    let result = (|| {
        let found = rows(c, "SELECT name FROM imp.sqlite_master WHERE type = 'table'", []).map_err(|_| NOT_OURS.to_string())?;
        let has = |t: &str| found.iter().any(|r| r["name"] == t);
        if !tables.iter().all(|(t, ..)| has(t)) {
            return Err(NOT_OURS.to_string());
        }
        let tx = c.transaction().map_err(|e| e.to_string())?;
        let mut added = first(&tx, &has).map_err(|e| e.to_string())?;
        for (t, cols, new) in tables {
            let sql = format!("INSERT OR IGNORE INTO main.{t}({cols}) SELECT {cols} FROM imp.{t} WHERE {new}");
            added.insert((*t).to_string(), json!(tx.execute(&sql, []).map_err(|e| e.to_string())?));
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(added)
    })();
    c.flush_prepared_statement_cache();
    let _ = c.execute_batch("DETACH DATABASE imp");
    result
}

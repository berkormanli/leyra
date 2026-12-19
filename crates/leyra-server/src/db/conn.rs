//! The connection every service uses: SQLite through rusqlite or, with the `postgres` feature and a
//! Postgres URL, the Bun version's Postgres database ([`super::pg`]). It has the surface of the
//! rusqlite calls the services make (`execute`, `query_row`, `prepare` + `query_map`, row `get`),
//! keeps rusqlite's parameter and value types, and reports errors as `rusqlite::Error`, so the
//! services are the same code on either database.

use std::sync::Arc;

use rusqlite::types::{FromSql, FromSqlError, ToSql, Value, ValueRef};
use rusqlite::{Error, Result};

pub enum Connection {
    Lite(rusqlite::Connection),
    #[cfg(feature = "postgres")]
    Pg(super::pg::PgConn),
}

/// One result row, read like a `rusqlite::Row`.
pub struct Row {
    names: Arc<[String]>,
    values: Vec<Value>,
}

pub trait RowIndex {
    fn index(&self, names: &[String]) -> Result<usize>;
}

impl RowIndex for usize {
    fn index(&self, names: &[String]) -> Result<usize> {
        if *self < names.len() { Ok(*self) } else { Err(Error::InvalidColumnIndex(*self)) }
    }
}

impl RowIndex for &str {
    fn index(&self, names: &[String]) -> Result<usize> {
        names.iter().position(|n| n.eq_ignore_ascii_case(self)).ok_or_else(|| Error::InvalidColumnName(self.to_string()))
    }
}

impl Row {
    pub(crate) fn new(names: Arc<[String]>, values: Vec<Value>) -> Row {
        Row { names, values }
    }

    pub fn get<I: RowIndex, T: FromSql>(&self, idx: I) -> Result<T> {
        let i = idx.index(&self.names)?;
        let value = &self.values[i];
        T::column_result(ValueRef::from(value)).map_err(|err| match err {
            FromSqlError::InvalidType => Error::InvalidColumnType(i, self.names[i].clone(), value.data_type()),
            FromSqlError::OutOfRange(n) => Error::IntegralValueOutOfRange(i, n),
            FromSqlError::Other(e) => Error::FromSqlConversionFailure(i, value.data_type(), e),
            other => Error::FromSqlConversionFailure(i, value.data_type(), Box::new(other)),
        })
    }
}

/// Statement parameters: what `params![..]`, `[a, b]`, `[]` and [`params_from_iter`] give.
pub trait Params {
    fn with_params<R>(self, f: impl FnOnce(&[&dyn ToSql]) -> R) -> R;
}

impl Params for &[&dyn ToSql] {
    fn with_params<R>(self, f: impl FnOnce(&[&dyn ToSql]) -> R) -> R {
        f(self)
    }
}

impl Params for [&(dyn ToSql + Send + Sync); 0] {
    fn with_params<R>(self, f: impl FnOnce(&[&dyn ToSql]) -> R) -> R {
        f(&[])
    }
}

macro_rules! array_params {
    ($($n:literal)*) => {$(
        impl<T: ToSql> Params for [T; $n] {
            fn with_params<R>(self, f: impl FnOnce(&[&dyn ToSql]) -> R) -> R {
                f(&self.iter().map(|p| p as &dyn ToSql).collect::<Vec<_>>())
            }
        }
        impl<T: ToSql> Params for &[T; $n] {
            fn with_params<R>(self, f: impl FnOnce(&[&dyn ToSql]) -> R) -> R {
                f(&self.iter().map(|p| p as &dyn ToSql).collect::<Vec<_>>())
            }
        }
    )*};
}
array_params!(1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16);

pub struct ParamsFromIter<I>(I);

/// Parameters from an iterator (as `rusqlite::params_from_iter`).
pub fn params_from_iter<I>(iter: I) -> ParamsFromIter<I>
where
    I: IntoIterator,
    I::Item: ToSql,
{
    ParamsFromIter(iter)
}

impl<I> Params for ParamsFromIter<I>
where
    I: IntoIterator,
    I::Item: ToSql,
{
    fn with_params<R>(self, f: impl FnOnce(&[&dyn ToSql]) -> R) -> R {
        let items: Vec<I::Item> = self.0.into_iter().collect();
        f(&items.iter().map(|p| p as &dyn ToSql).collect::<Vec<_>>())
    }
}

/// The values of `params`, as SQLite binds them (read back from `SELECT ?1, ?2, ...`, so every
/// `ToSql` type converts exactly as it would in SQLite).
#[cfg(feature = "postgres")]
fn values_of(params: &[&dyn ToSql]) -> Result<Vec<Value>> {
    thread_local! {
        static ECHO: rusqlite::Connection = rusqlite::Connection::open_in_memory().expect("in-memory sqlite");
    }
    if params.is_empty() {
        return Ok(vec![]);
    }
    ECHO.with(|c| {
        let sql = format!("SELECT {}", (1..=params.len()).map(|i| format!("?{i}")).collect::<Vec<_>>().join(", "));
        let mut stmt = c.prepare_cached(&sql)?;
        stmt.query_row(params, |r| (0..params.len()).map(|i| Value::try_from(r.get_ref(i)?).map_err(|e| Error::FromSqlConversionFailure(i, rusqlite::types::Type::Text, Box::new(e)))).collect())
    })
}

impl Connection {
    pub fn execute<P: Params>(&self, sql: &str, params: P) -> Result<usize> {
        params.with_params(|p| match self {
            Connection::Lite(c) => c.prepare_cached(sql)?.execute(p),
            #[cfg(feature = "postgres")]
            Connection::Pg(c) => c.execute(sql, values_of(p)?),
        })
    }

    pub fn execute_batch(&self, sql: &str) -> Result<()> {
        match self {
            Connection::Lite(c) => c.execute_batch(sql),
            #[cfg(feature = "postgres")]
            Connection::Pg(c) => c.batch(sql),
        }
    }

    pub fn query_row<T, P: Params, F: FnOnce(&Row) -> Result<T>>(&self, sql: &str, params: P, f: F) -> Result<T> {
        let row = params.with_params(|p| self.rows(sql, p, Some(1)))?.into_iter().next().ok_or(Error::QueryReturnedNoRows)?;
        f(&row)
    }

    pub fn prepare(&self, sql: &str) -> Result<Statement<'_>> {
        Ok(Statement { conn: self, sql: sql.to_string() })
    }

    pub fn prepare_cached(&self, sql: &str) -> Result<Statement<'_>> {
        self.prepare(sql)
    }

    pub fn is_postgres(&self) -> bool {
        !matches!(self, Connection::Lite(_))
    }

    /// The rows of `sql` (at most `limit`).
    fn rows(&self, sql: &str, params: &[&dyn ToSql], limit: Option<usize>) -> Result<Vec<Row>> {
        match self {
            Connection::Lite(c) => {
                let mut stmt = c.prepare_cached(sql)?;
                let names: Arc<[String]> = stmt.column_names().map(|s| s.to_string()).collect();
                let n = names.len();
                let mut rows = stmt.query(params)?;
                let mut out = Vec::new();
                while let Some(r) = rows.next()? {
                    let values = (0..n)
                        .map(|i| Value::try_from(r.get_ref(i)?).map_err(|e| Error::FromSqlConversionFailure(i, rusqlite::types::Type::Text, Box::new(e))))
                        .collect::<Result<Vec<_>>>()?;
                    out.push(Row::new(names.clone(), values));
                    if limit.is_some_and(|l| out.len() >= l) {
                        break;
                    }
                }
                Ok(out)
            }
            #[cfg(feature = "postgres")]
            Connection::Pg(c) => {
                let mut rows = c.query(sql, values_of(params)?)?;
                if let Some(l) = limit {
                    rows.truncate(l);
                }
                Ok(rows)
            }
        }
    }
}

/// A statement to run (prepared, and cached, when it runs).
pub struct Statement<'c> {
    conn: &'c Connection,
    sql: String,
}

impl Statement<'_> {
    pub fn query_map<T, P: Params, F: FnMut(&Row) -> Result<T>>(&mut self, params: P, mut f: F) -> Result<std::vec::IntoIter<Result<T>>> {
        let rows = params.with_params(|p| self.conn.rows(&self.sql, p, None))?;
        Ok(rows.iter().map(&mut f).collect::<Vec<_>>().into_iter())
    }

    pub fn query_row<T, P: Params, F: FnOnce(&Row) -> Result<T>>(&mut self, params: P, f: F) -> Result<T> {
        self.conn.query_row(&self.sql, params, f)
    }

    pub fn execute<P: Params>(&mut self, params: P) -> Result<usize> {
        self.conn.execute(&self.sql, params)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::params;

    #[test]
    fn reads_like_rusqlite() {
        let c = Connection::Lite(rusqlite::Connection::open_in_memory().unwrap());
        c.execute_batch("CREATE TABLE t (id TEXT PRIMARY KEY, n INTEGER, on_ INTEGER, data BLOB, j TEXT)").unwrap();
        c.execute("INSERT INTO t VALUES (?1, ?2, ?3, ?4, ?5)", params!["a", 5, true, vec![1u8, 2], "{\"x\":1}"]).unwrap();
        c.execute("INSERT INTO t (id, n) VALUES (?, ?)", ["b", "7"]).unwrap();
        let (id, n, on, data, j): (String, i64, bool, Vec<u8>, serde_json::Value) =
            c.query_row("SELECT id, n, on_, data, j FROM t WHERE id = ?1", ["a"], |r| Ok((r.get(0)?, r.get("n")?, r.get("ON_")?, r.get(3)?, r.get(4)?))).unwrap();
        assert_eq!((id.as_str(), n, on, data, j), ("a", 5, true, vec![1, 2], serde_json::json!({ "x": 1 })));
        let ids: Vec<String> = c.prepare("SELECT id FROM t ORDER BY id").unwrap().query_map([], |r| r.get(0)).unwrap().collect::<Result<_>>().unwrap();
        assert_eq!(ids, ["a", "b"]);
        let wanted = ["b".to_string()];
        let ids: Vec<String> = c.prepare("SELECT id FROM t WHERE id IN (?)").unwrap().query_map(params_from_iter(wanted.iter()), |r| r.get(0)).unwrap().collect::<Result<_>>().unwrap();
        assert_eq!(ids, ["b"]);
        assert!(matches!(c.query_row("SELECT id FROM t WHERE id = 'z'", [], |r| r.get::<_, String>(0)), Err(Error::QueryReturnedNoRows)));
        assert!(matches!(c.query_row("SELECT id FROM t", [], |r| r.get::<_, String>("nope")), Err(Error::InvalidColumnName(_))));
        assert!(matches!(c.query_row("SELECT id FROM t", [], |r| r.get::<_, i64>(0)), Err(Error::InvalidColumnType(..))));
    }
}

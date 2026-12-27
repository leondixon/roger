use crate::catalog::Table;
use crate::{Result, SyncError};
use rusqlite::types::{Value as Sql, ValueRef};
use rusqlite::{params_from_iter, Connection, OptionalExtension};
use serde_json::{Map, Number, Value};

pub(crate) type Row = Map<String, Value>;

fn to_json(table: &Table, column: &str, value: ValueRef<'_>) -> Result<Value> {
    Ok(match value {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(number) => Value::from(number),
        ValueRef::Real(number) => Number::from_f64(number).map_or(Value::Null, Value::Number),
        ValueRef::Text(text) => Value::String(
            std::str::from_utf8(text)
                .map_err(|_| unsupported(table, column))?
                .to_string(),
        ),
        ValueRef::Blob(_) => return Err(unsupported(table, column)),
    })
}

fn to_sql(table: &Table, column: &str, value: &Value) -> Result<Sql> {
    Ok(match value {
        Value::Null => Sql::Null,
        Value::Bool(flag) => Sql::Integer(i64::from(*flag)),
        Value::Number(number) => match number.as_i64() {
            Some(whole) => Sql::Integer(whole),
            None => Sql::Real(number.as_f64().ok_or_else(|| unsupported(table, column))?),
        },
        Value::String(text) => Sql::Text(text.clone()),
        Value::Array(_) | Value::Object(_) => return Err(unsupported(table, column)),
    })
}

fn unsupported(table: &Table, column: &str) -> SyncError {
    SyncError::Unsupported {
        table: table.name.to_string(),
        column: column.to_string(),
    }
}

pub(crate) fn read(conn: &Connection, table: &Table, id: &str) -> Result<Option<Row>> {
    let columns = table.synced_columns(conn)?;
    let mut stmt = conn.prepare_cached(&format!(
        "SELECT {} FROM {} WHERE {} = ?1",
        columns.join(","),
        table.name,
        table.id_sql("")
    ))?;
    let mut rows = stmt.query([id])?;
    let Some(found) = rows.next()? else {
        return Ok(None);
    };
    let mut row = Row::new();
    for (index, column) in columns.iter().enumerate() {
        row.insert(
            column.clone(),
            to_json(table, column, found.get_ref(index)?)?,
        );
    }
    Ok(Some(row))
}

pub(crate) fn exists(conn: &Connection, table: &Table, id: &str) -> Result<bool> {
    Ok(conn
        .prepare_cached(&format!(
            "SELECT 1 FROM {} WHERE {} = ?1",
            table.name,
            table.id_sql("")
        ))?
        .query_row([id], |_| Ok(()))
        .optional()?
        .is_some())
}

/// why: names from the other machine become SQL, so only this table's own columns get through.
pub(crate) fn write(conn: &Connection, table: &Table, row: &Row) -> Result<()> {
    let known = table.synced_columns(conn)?;
    if let Some(column) = row.keys().find(|column| !known.contains(column)) {
        return Err(SyncError::UnknownColumn {
            table: table.name.to_string(),
            column: column.clone(),
        });
    }
    let columns: Vec<&str> = row.keys().map(String::as_str).collect();
    let values = row
        .iter()
        .map(|(column, value)| to_sql(table, column, value))
        .collect::<Result<Vec<_>>>()?;
    let marks = (1..=columns.len())
        .map(|n| format!("?{n}"))
        .chain(table.local.iter().map(|(_, start)| (*start).to_string()))
        .collect::<Vec<_>>()
        .join(",");
    let all = columns
        .iter()
        .copied()
        .chain(table.local.iter().map(|(column, _)| *column))
        .collect::<Vec<_>>()
        .join(",");
    let updates = columns
        .iter()
        .filter(|column| !table.key.contains(column))
        .map(|column| format!("{column}=excluded.{column}"))
        .collect::<Vec<_>>()
        .join(",");
    let action = if updates.is_empty() {
        "NOTHING".to_string()
    } else {
        format!("UPDATE SET {updates}")
    };
    conn.prepare_cached(&format!(
        "INSERT INTO {}({all}) VALUES({marks}) ON CONFLICT({}) DO {action}",
        table.name,
        table.key.join(",")
    ))?
    .execute(params_from_iter(values))?;
    Ok(())
}

pub(crate) fn delete(conn: &Connection, table: &Table, id: &str) -> Result<()> {
    conn.prepare_cached(&format!(
        "DELETE FROM {} WHERE {} = ?1",
        table.name,
        table.id_sql("")
    ))?
    .execute([id])?;
    Ok(())
}

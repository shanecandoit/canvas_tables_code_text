//! CSV and JSON table ingestion, shared by dropped files and other callers.

use std::collections::BTreeSet;
use std::path::Path;

use crate::app::TableData;
use crate::content::table_payload_from_strings;
use serde_json::Value;

pub fn read_table(path: &Path) -> Result<TableData, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let text = std::str::from_utf8(&bytes).map_err(|e| format!("file is not UTF-8: {e}"))?;
    match path
        .extension()
        .and_then(|s| s.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("csv" | "tsv") => parse_csv(text),
        Some("json") => parse_json(text),
        _ => Err("only CSV, TSV, and JSON files can be imported".into()),
    }
}

pub fn parse_csv(text: &str) -> Result<TableData, String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut best = None;
    for delimiter in *b",\t;|" {
        let mut reader = csv::ReaderBuilder::new()
            .delimiter(delimiter)
            .from_reader(text.as_bytes());
        let parsed = (|| -> Result<TableData, String> {
            let columns = reader
                .headers()
                .map_err(|e| e.to_string())?
                .iter()
                .map(str::to_owned)
                .collect::<Vec<_>>();
            if columns.is_empty() {
                return Err("CSV needs a header row".into());
            }
            let rows = reader
                .records()
                .map(|r| {
                    r.map(|r| r.iter().map(str::to_owned).collect())
                        .map_err(|e| e.to_string())
                })
                .collect::<Result<Vec<_>, _>>()?;
            let table = TableData { columns, rows };
            table_payload_from_strings(&table)?;
            Ok(table)
        })();
        let mut headers = csv::ReaderBuilder::new()
            .delimiter(delimiter)
            .from_reader(text.as_bytes());
        let width = headers.headers().map(|h| h.len()).unwrap_or(0);
        if best
            .as_ref()
            .is_none_or(|(previous, _): &(usize, Result<TableData, String>)| width > *previous)
        {
            best = Some((width, parsed));
        }
    }
    best.ok_or_else(|| "CSV has invalid headers or inconsistent rows".to_owned())?
        .1
}

pub fn parse_json(text: &str) -> Result<TableData, String> {
    let value: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let table = match value {
        Value::Array(rows) => {
            let mut columns = BTreeSet::new();
            for row in &rows {
                let object = row.as_object().ok_or("JSON rows must be objects")?;
                columns.extend(object.keys().cloned());
            }
            let columns: Vec<String> = columns.into_iter().collect();
            let rows = rows
                .iter()
                .map(|row| {
                    columns
                        .iter()
                        .map(|name| cell(row.get(name).unwrap_or(&Value::Null)))
                        .collect()
                })
                .collect::<Result<Vec<_>, _>>()?;
            TableData { columns, rows }
        }
        Value::Object(map) => {
            let columns: Vec<String> = map.keys().cloned().collect();
            let arrays = map
                .values()
                .map(|value| value.as_array().ok_or("JSON columns must be arrays"))
                .collect::<Result<Vec<_>, _>>()?;
            let len = arrays.first().map_or(0, |array| array.len());
            if arrays.iter().any(|array| array.len() != len) {
                return Err("JSON columns must have equal lengths".into());
            }
            let rows = (0..len)
                .map(|index| arrays.iter().map(|array| cell(&array[index])).collect())
                .collect::<Result<Vec<_>, _>>()?;
            TableData { columns, rows }
        }
        _ => {
            return Err(
                "JSON must be an array of row objects or an object of column arrays".into(),
            );
        }
    };
    table_payload_from_strings(&table)?;
    Ok(table)
}

fn cell(value: &Value) -> Result<String, String> {
    match value {
        Value::Null => Ok(String::new()),
        Value::String(s) => Ok(s.clone()),
        Value::Bool(_) | Value::Number(_) => Ok(value.to_string()),
        _ => Err("table cells must be strings, numbers, booleans, or null".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canonical::content_hash;

    #[test]
    fn csv_and_both_json_shapes_produce_identical_hashes() {
        let csv = parse_csv("name;qty\nA;2\nB;3\n").unwrap();
        let rows = parse_json(r#"[{"qty":2,"name":"A"},{"name":"B","qty":3}]"#).unwrap();
        let columns = parse_json(r#"{"qty":[2,3],"name":["A","B"]}"#).unwrap();
        let hash = |table| content_hash(&table_payload_from_strings(table).unwrap()).unwrap();
        assert_eq!(hash(&csv), hash(&rows));
        assert_eq!(hash(&rows), hash(&columns));
    }

    #[test]
    fn rejects_ragged_or_nested_data() {
        assert!(parse_json(r#"{"a":[1],"b":[]}"#).is_err());
        assert!(parse_json(r#"[{"a":[1]}]"#).is_err());
        assert!(parse_csv("a,b\n1,2,3\n").is_err());
    }
}

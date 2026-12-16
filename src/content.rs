//! Conversions between editable block content (the strings Lua and egui
//! hold) and the canonical payloads that are hashed and stored in
//! `.objects/`.
//!
//! Tables are typed on commit. Each cell is read as the most specific value
//! it spells (`""` is null, then bool, int, float, otherwise text), and each
//! column takes one type for all its cells:
//!
//! * only nulls: `null`
//! * ints, possibly with nulls: `int`
//! * ints and floats: `float`, and the ints become floats
//! * only bools: `bool`
//! * anything else mixed: `string`, keeping each cell's original text
//!
//! Numbers with leading zeros (`007`) stay text so codes and IDs keep
//! their spelling. Formatting a typed table back to strings and committing
//! it again gives the same hash.

use std::collections::BTreeSet;

use crate::app::{BlockContent, TableData};
use crate::cas::{BlockPayload, TableCell, TableColumn, TableType};

/// The Starlark entry point every Code block defines.
pub const CODE_ENTRY: &str = "transform";

/// Build the canonical payload for editable content.
pub fn payload_from_content(content: &BlockContent) -> Result<BlockPayload, String> {
    match content {
        BlockContent::Text(body) => Ok(BlockPayload::Text { body: body.clone() }),
        BlockContent::Code(source) => Ok(BlockPayload::Code {
            entry: CODE_ENTRY.to_owned(),
            source: source.clone(),
        }),
        BlockContent::Table(table) => table_payload_from_strings(table),
    }
}

/// Show a committed payload as editable content.
pub fn content_from_payload(payload: &BlockPayload) -> BlockContent {
    match payload {
        BlockPayload::Text { body } => BlockContent::Text(body.clone()),
        BlockPayload::Code { source, .. } => BlockContent::Code(source.clone()),
        BlockPayload::Table { columns, rows } => BlockContent::Table(TableData {
            columns: columns.iter().map(|column| column.name.clone()).collect(),
            rows: rows
                .iter()
                .map(|row| row.iter().map(format_cell).collect())
                .collect(),
        }),
    }
}

/// Type a grid of strings typed by a user.
pub fn table_payload_from_strings(table: &TableData) -> Result<BlockPayload, String> {
    validate_column_names(&table.columns)?;
    let width = table.columns.len();
    let mut raw_rows = Vec::with_capacity(table.rows.len());
    for (index, row) in table.rows.iter().enumerate() {
        if row.len() > width {
            return Err(format!(
                "row {} has {} cells but the table has {width} columns",
                index + 1,
                row.len()
            ));
        }
        let mut cells = row.clone();
        cells.resize(width, String::new());
        raw_rows.push(cells);
    }

    let parsed: Vec<Vec<TableCell>> = raw_rows
        .iter()
        .map(|row| row.iter().map(|cell| parse_cell(cell)).collect())
        .collect();
    let mut columns = Vec::with_capacity(width);
    let mut rows = parsed.clone();
    for (index, name) in table.columns.iter().enumerate() {
        let col_type = unify_type(parsed.iter().map(|row| &row[index]));
        for (row_index, row) in rows.iter_mut().enumerate() {
            row[index] = match col_type {
                // Text columns keep exactly what the user typed.
                TableType::String => match &parsed[row_index][index] {
                    TableCell::Null => TableCell::Null,
                    _ => TableCell::String(raw_rows[row_index][index].clone()),
                },
                _ => coerce(parsed[row_index][index].clone(), &col_type),
            };
        }
        columns.push(TableColumn {
            name: name.clone(),
            col_type,
        });
    }
    Ok(BlockPayload::Table { columns, rows })
}

/// Type a table whose cells already have values, such as a Starlark result.
pub fn table_payload_from_cells(
    names: Vec<String>,
    mut rows: Vec<Vec<TableCell>>,
) -> Result<BlockPayload, String> {
    validate_column_names(&names)?;
    if rows.iter().any(|row| row.len() != names.len()) {
        return Err("each table row must have the same number of cells as columns".into());
    }
    let mut columns = Vec::with_capacity(names.len());
    for (index, name) in names.into_iter().enumerate() {
        let col_type = unify_type(rows.iter().map(|row| &row[index]));
        for row in &mut rows {
            let cell = std::mem::replace(&mut row[index], TableCell::Null);
            row[index] = coerce(cell, &col_type);
        }
        columns.push(TableColumn { name, col_type });
    }
    Ok(BlockPayload::Table { columns, rows })
}

fn validate_column_names(names: &[String]) -> Result<(), String> {
    let mut seen = BTreeSet::new();
    for name in names {
        if name.trim().is_empty() {
            return Err("column names cannot be empty".into());
        }
        if !seen.insert(name.as_str()) {
            return Err(format!("column name '{name}' is used twice"));
        }
    }
    Ok(())
}

/// Read one typed-in cell as the most specific value it spells.
pub fn parse_cell(raw: &str) -> TableCell {
    let text = raw.trim();
    if text.is_empty() {
        return TableCell::Null;
    }
    match text {
        "true" => return TableCell::Bool(true),
        "false" => return TableCell::Bool(false),
        _ => {}
    }
    if has_leading_zero(text) {
        return TableCell::String(raw.to_owned());
    }
    if let Ok(integer) = text.parse::<i64>() {
        return TableCell::Int(integer);
    }
    if looks_like_decimal(text)
        && let Ok(float) = text.parse::<f64>()
        && float.is_finite()
    {
        return TableCell::Float(float);
    }
    TableCell::String(raw.to_owned())
}

/// `007` or `-01.5` are codes, not numbers. `0`, `0.5` and `-0.5` are numbers.
fn has_leading_zero(text: &str) -> bool {
    let digits = text.strip_prefix(['-', '+']).unwrap_or(text);
    let mut chars = digits.chars();
    chars.next() == Some('0') && chars.next().is_some_and(|next| next.is_ascii_digit())
}

/// Rust also parses `inf`, `NaN` and `infinity`; table cells only take
/// digits, one optional sign, point and exponent.
fn looks_like_decimal(text: &str) -> bool {
    text.chars()
        .all(|ch| ch.is_ascii_digit() || matches!(ch, '.' | '-' | '+' | 'e' | 'E'))
        && text.chars().any(|ch| ch.is_ascii_digit())
}

fn unify_type<'a>(cells: impl Iterator<Item = &'a TableCell>) -> TableType {
    let (mut ints, mut floats, mut bools, mut strings) = (false, false, false, false);
    for cell in cells {
        match cell {
            TableCell::Null => {}
            TableCell::Int(_) => ints = true,
            TableCell::Float(_) => floats = true,
            TableCell::Bool(_) => bools = true,
            TableCell::String(_) => strings = true,
        }
    }
    match (ints, floats, bools, strings) {
        (false, false, false, false) => TableType::Null,
        (true, false, false, false) => TableType::Int,
        (_, true, false, false) => TableType::Float,
        (false, false, true, false) => TableType::Bool,
        _ => TableType::String,
    }
}

fn coerce(cell: TableCell, col_type: &TableType) -> TableCell {
    match (cell, col_type) {
        (TableCell::Null, _) => TableCell::Null,
        (TableCell::Int(value), TableType::Float) => TableCell::Float(value as f64),
        (cell @ TableCell::String(_), TableType::String) => cell,
        (cell, TableType::String) => TableCell::String(format_cell(&cell)),
        (cell, _) => cell,
    }
}

/// Show a cell the way a user would type it back in.
pub fn format_cell(cell: &TableCell) -> String {
    match cell {
        TableCell::Null => String::new(),
        TableCell::Bool(value) => value.to_string(),
        TableCell::Int(value) => value.to_string(),
        // Debug keeps a decimal point on whole floats ("30.0"), so the
        // column stays a float column when it is committed again.
        TableCell::Float(value) => format!("{value:?}"),
        TableCell::String(value) => value.clone(),
    }
}

/// Whether a column holds numbers, which tables align to the right.
pub fn is_numeric_text(text: &str) -> bool {
    matches!(parse_cell(text), TableCell::Int(_) | TableCell::Float(_))
}

/// Derived display metadata, computed once per snapshot rather than per frame.
pub(crate) fn numeric_columns(table: &TableData) -> Vec<bool> {
    (0..table.columns.len())
        .map(|index| {
            let mut any = false;
            for cell in table.rows.iter().filter_map(|row| row.get(index)) {
                if cell.trim().is_empty() {
                    continue;
                }
                if !is_numeric_text(cell) {
                    return false;
                }
                any = true;
            }
            any
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canonical::content_hash;

    fn grid(columns: &[&str], rows: &[&[&str]]) -> TableData {
        TableData {
            columns: columns.iter().map(|name| (*name).to_owned()).collect(),
            rows: rows
                .iter()
                .map(|row| row.iter().map(|cell| (*cell).to_owned()).collect())
                .collect(),
        }
    }

    fn column_types(payload: &BlockPayload) -> Vec<TableType> {
        let BlockPayload::Table { columns, .. } = payload else {
            panic!("expected a table");
        };
        columns
            .iter()
            .map(|column| column.col_type.clone())
            .collect()
    }

    #[test]
    fn columns_take_the_most_specific_shared_type() {
        let payload = table_payload_from_strings(&grid(
            &["sku", "qty", "price", "paid", "note", "empty"],
            &[
                &["A-100", "4", "12.50", "true", "", ""],
                &["B-205", "2", "30", "false", "rush", ""],
            ],
        ))
        .unwrap();
        assert_eq!(
            column_types(&payload),
            vec![
                TableType::String,
                TableType::Int,
                TableType::Float,
                TableType::Bool,
                TableType::String,
                TableType::Null,
            ]
        );
        let BlockPayload::Table { rows, .. } = &payload else {
            unreachable!()
        };
        assert_eq!(rows[1][2], TableCell::Float(30.0));
        assert_eq!(rows[0][4], TableCell::Null);
    }

    #[test]
    fn codes_with_leading_zeros_and_mixed_columns_keep_their_text() {
        let payload = table_payload_from_strings(&grid(
            &["zip", "mixed"],
            &[&["02139", "4.50"], &["94105", "n/a"]],
        ))
        .unwrap();
        let BlockPayload::Table { rows, .. } = &payload else {
            unreachable!()
        };
        assert_eq!(rows[0][0], TableCell::String("02139".into()));
        assert_eq!(rows[0][1], TableCell::String("4.50".into()));
        assert_eq!(parse_cell("inf"), TableCell::String("inf".into()));
        assert_eq!(parse_cell("NaN"), TableCell::String("NaN".into()));
    }

    #[test]
    fn committing_the_displayed_table_again_gives_the_same_hash() {
        let first = table_payload_from_strings(&grid(
            &["qty", "price", "flag"],
            &[&["4", "12.50", "true"], &["2", "30.00", ""]],
        ))
        .unwrap();
        let BlockContent::Table(shown) = content_from_payload(&first) else {
            unreachable!()
        };
        assert_eq!(shown.rows[1][1], "30.0");
        let second = table_payload_from_strings(&shown).unwrap();
        assert_eq!(
            content_hash(&first).unwrap(),
            content_hash(&second).unwrap()
        );
    }

    #[test]
    fn computed_ints_in_a_float_column_hash_like_typed_floats() {
        let computed = table_payload_from_cells(
            vec!["total".into()],
            vec![vec![TableCell::Int(50)], vec![TableCell::Float(12.5)]],
        )
        .unwrap();
        let typed = table_payload_from_strings(&grid(&["total"], &[&["50.0"], &["12.5"]])).unwrap();
        assert_eq!(
            content_hash(&computed).unwrap(),
            content_hash(&typed).unwrap()
        );
    }

    #[test]
    fn bad_shapes_and_names_are_rejected() {
        assert!(table_payload_from_strings(&grid(&["a", "a"], &[])).is_err());
        assert!(table_payload_from_strings(&grid(&[" "], &[])).is_err());
        assert!(table_payload_from_strings(&grid(&["a"], &[&["1", "2"]])).is_err());
        // Short rows are padded with nulls.
        assert!(table_payload_from_strings(&grid(&["a", "b"], &[&["1"]])).is_ok());
    }
}

//! Have/Want hash verification and a structured table comparison for mismatches.

use crate::canonical::{Sha256Hash, content_hash};
use crate::cas::{BlockPayload, TableCell, TableColumn, TableType};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CellDifference {
    pub row: usize,
    pub column: String,
    pub expected: Option<String>,
    pub actual: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TableDiff {
    pub missing_columns: Vec<String>,
    pub extra_columns: Vec<String>,
    pub type_mismatches: Vec<ColumnTypeDifference>,
    pub column_order_mismatch: bool,
    pub expected_rows: usize,
    pub actual_rows: usize,
    pub cell_differences: Vec<CellDifference>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColumnTypeDifference {
    pub column: String,
    pub expected: TableType,
    pub actual: TableType,
}

impl TableDiff {
    pub fn is_empty(&self) -> bool {
        self.missing_columns.is_empty()
            && self.extra_columns.is_empty()
            && self.type_mismatches.is_empty()
            && !self.column_order_mismatch
            && self.expected_rows == self.actual_rows
            && self.cell_differences.is_empty()
    }

    pub fn row_count_mismatch(&self) -> bool {
        self.expected_rows != self.actual_rows
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ContractResult {
    Verified {
        hash: Sha256Hash,
    },
    Mismatch {
        expected_hash: Sha256Hash,
        actual_hash: Sha256Hash,
        diff: TableDiff,
    },
}

/// O(1) equality check for already computed Have/Want content hashes.
pub fn verify_hashes(expected: &Sha256Hash, actual: &Sha256Hash) -> bool {
    expected == actual
}

/// Compare immutable table payloads by canonical hash first. On a mismatch,
/// align shared columns by name and report cell-level differences.
pub fn verify_table_contract(
    expected: &BlockPayload,
    actual: &BlockPayload,
) -> Result<ContractResult, String> {
    let expected_hash = content_hash(expected).map_err(|error| error.to_string())?;
    let actual_hash = content_hash(actual).map_err(|error| error.to_string())?;
    if verify_hashes(&expected_hash, &actual_hash) {
        return Ok(ContractResult::Verified {
            hash: expected_hash,
        });
    }
    let (Some((expected_columns, expected_rows)), Some((actual_columns, actual_rows))) =
        (as_table(expected), as_table(actual))
    else {
        return Err("Have/Want verification requires two table payloads".into());
    };
    Ok(ContractResult::Mismatch {
        expected_hash,
        actual_hash,
        diff: diff_tables(expected_columns, expected_rows, actual_columns, actual_rows),
    })
}

pub fn diff_tables(
    expected_columns: &[TableColumn],
    expected_rows: &[Vec<TableCell>],
    actual_columns: &[TableColumn],
    actual_rows: &[Vec<TableCell>],
) -> TableDiff {
    let expected_names: Vec<&str> = expected_columns
        .iter()
        .map(|column| column.name.as_str())
        .collect();
    let actual_names: Vec<&str> = actual_columns
        .iter()
        .map(|column| column.name.as_str())
        .collect();
    let missing_columns = expected_names
        .iter()
        .filter(|name| !actual_names.contains(name))
        .map(|name| (*name).to_owned())
        .collect();
    let extra_columns = actual_names
        .iter()
        .filter(|name| !expected_names.contains(name))
        .map(|name| (*name).to_owned())
        .collect();
    let type_mismatches = expected_columns
        .iter()
        .filter_map(|expected| {
            actual_columns
                .iter()
                .find(|actual| actual.name == expected.name)
                .filter(|actual| actual.col_type != expected.col_type)
                .map(|actual| ColumnTypeDifference {
                    column: expected.name.clone(),
                    expected: expected.col_type.clone(),
                    actual: actual.col_type.clone(),
                })
        })
        .collect();
    let common_columns: Vec<&TableColumn> = expected_columns
        .iter()
        .filter(|column| actual_names.contains(&column.name.as_str()))
        .collect();
    let column_order_mismatch = expected_names
        .iter()
        .filter(|name| actual_names.contains(name))
        .copied()
        .collect::<Vec<_>>()
        != actual_names
            .iter()
            .filter(|name| expected_names.contains(name))
            .copied()
            .collect::<Vec<_>>();

    let mut cell_differences = Vec::new();
    for row_index in 0..expected_rows.len().max(actual_rows.len()) {
        let expected_row = expected_rows.get(row_index);
        let actual_row = actual_rows.get(row_index);
        for column in &common_columns {
            let expected_index = expected_columns
                .iter()
                .position(|candidate| candidate.name == column.name)
                .expect("column came from expected schema");
            let actual_index = actual_columns
                .iter()
                .position(|candidate| candidate.name == column.name)
                .expect("column is shared");
            let expected_value = expected_row
                .and_then(|row| row.get(expected_index))
                .map(cell_string);
            let actual_value = actual_row
                .and_then(|row| row.get(actual_index))
                .map(cell_string);
            if expected_value != actual_value {
                cell_differences.push(CellDifference {
                    row: row_index,
                    column: column.name.clone(),
                    expected: expected_value,
                    actual: actual_value,
                });
            }
        }
    }

    TableDiff {
        missing_columns,
        extra_columns,
        type_mismatches,
        column_order_mismatch,
        expected_rows: expected_rows.len(),
        actual_rows: actual_rows.len(),
        cell_differences,
    }
}

fn as_table(payload: &BlockPayload) -> Option<(&[TableColumn], &[Vec<TableCell>])> {
    match payload {
        BlockPayload::Table { columns, rows } => Some((columns, rows)),
        _ => None,
    }
}

fn cell_string(cell: &TableCell) -> String {
    serde_json::to_string(cell).unwrap_or_else(|_| "<invalid>".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cas::TableType;

    fn column(name: &str, ty: TableType) -> TableColumn {
        TableColumn {
            name: name.into(),
            col_type: ty,
        }
    }

    #[test]
    fn exact_canonical_match_verifies() {
        let table = BlockPayload::Table {
            columns: vec![column("qty", TableType::Int)],
            rows: vec![vec![TableCell::Int(4)]],
        };
        assert!(matches!(
            verify_table_contract(&table, &table).unwrap(),
            ContractResult::Verified { .. }
        ));
        if let ContractResult::Verified { hash } = verify_table_contract(&table, &table).unwrap() {
            assert!(verify_hashes(&hash, &hash));
        }
    }

    #[test]
    fn mismatches_report_schema_rows_and_cells() {
        let expected = BlockPayload::Table {
            columns: vec![
                column("sku", TableType::String),
                column("qty", TableType::Int),
            ],
            rows: vec![vec![TableCell::String("A-1".into()), TableCell::Int(4)]],
        };
        let actual = BlockPayload::Table {
            columns: vec![
                column("sku", TableType::String),
                column("price", TableType::Float),
            ],
            rows: vec![
                vec![TableCell::String("A-1".into()), TableCell::Float(2.5)],
                vec![TableCell::String("B-2".into()), TableCell::Float(3.0)],
            ],
        };
        let ContractResult::Mismatch { diff, .. } =
            verify_table_contract(&expected, &actual).unwrap()
        else {
            panic!("expected mismatch");
        };
        assert_eq!(diff.missing_columns, vec!["qty"]);
        assert_eq!(diff.extra_columns, vec!["price"]);
        assert!(diff.row_count_mismatch());
        assert_eq!(diff.cell_differences.len(), 1);
        assert_eq!(diff.cell_differences[0].row, 1);
    }

    #[test]
    fn schema_type_changes_are_reported() {
        let diff = diff_tables(
            &[column("qty", TableType::Int)],
            &[vec![TableCell::Int(4)]],
            &[column("qty", TableType::Float)],
            &[vec![TableCell::Float(4.0)]],
        );
        assert_eq!(diff.type_mismatches.len(), 1);
        assert!(!diff.is_empty());
    }
}

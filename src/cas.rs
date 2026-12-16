//! Immutable Content-Addressed Storage (CAS).
//!
//! Every committed block revision is written once to
//! `.objects/sha256/<first-2-chars>/<full-sha256>.json` and opened
//! read-only thereafter. The directory layout is:
//!
//! ```text
//! project/
//!   .objects/
//!     sha256/
//!       9f/
//!         9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08.json
//! ```

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::canonical::{Sha256Hash, content_hash};

/// A committed, immutable object in the CAS.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[repr(C)]
pub struct CasObject {
    pub schema_version: u32,
    pub uuid: uuid::Uuid,
    pub sha256: Sha256Hash,
    pub parent_sha256: Option<Sha256Hash>,
    pub kind: BlockKind,
    pub payload: BlockPayload,
    pub created_at: String, // RFC 3339
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
#[repr(C)]
pub enum BlockKind {
    Text,
    Code,
    Table,
}

/// The canonical payload for each block kind (excludes spatial metadata).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "lowercase")]
#[repr(C)]
pub enum BlockPayload {
    Text {
        body: String,
    },
    Code {
        entry: String,
        source: String,
    },
    Table {
        columns: Vec<TableColumn>,
        rows: Vec<Vec<TableCell>>,
    },
}

impl BlockPayload {
    pub fn kind(&self) -> BlockKind {
        match self {
            BlockPayload::Text { .. } => BlockKind::Text,
            BlockPayload::Code { .. } => BlockKind::Code,
            BlockPayload::Table { .. } => BlockKind::Table,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[repr(C)]
pub struct TableColumn {
    pub name: String,
    #[serde(rename = "type")]
    pub col_type: TableType,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
#[repr(C)]
pub enum TableType {
    Null,
    Bool,
    Int,
    Float,
    String,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(untagged)]
pub enum TableCell {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    String(String),
}

/// Read through `serde_json::Value` rather than `#[serde(untagged)]`:
/// `starlark` turns on serde_json's `arbitrary_precision`, which hands
/// floats inside tagged enums to untagged matching as a private map, so
/// every float cell failed to load.
impl<'de> Deserialize<'de> for TableCell {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        use serde::de::Error;
        match serde_json::Value::deserialize(deserializer)? {
            serde_json::Value::Null => Ok(TableCell::Null),
            serde_json::Value::Bool(value) => Ok(TableCell::Bool(value)),
            serde_json::Value::Number(number) => match (number.as_i64(), number.as_f64()) {
                (Some(integer), _) => Ok(TableCell::Int(integer)),
                (None, Some(float)) => Ok(TableCell::Float(float)),
                _ => Err(D::Error::custom(format!("unsupported number {number}"))),
            },
            serde_json::Value::String(value) => Ok(TableCell::String(value)),
            other => Err(D::Error::custom(format!(
                "table cells must be null, bool, number or string, not {other}"
            ))),
        }
    }
}

/// The CAS backend. Thread-safe for reads; writes are serialized.
#[repr(C)]
pub struct Cas {
    root: PathBuf,
    // In-memory LRU cache could be added here later.
}

impl Cas {
    pub fn new<P: AsRef<Path>>(project_root: P) -> std::io::Result<Self> {
        let root = project_root.as_ref().join(".objects").join("sha256");
        fs::create_dir_all(&root)?;
        Ok(Self { root })
    }

    /// Compute the object path for a given hash.
    fn object_path(&self, hash: &Sha256Hash) -> PathBuf {
        let hex = hash.as_hex();
        let (prefix, rest) = hex.split_at(2);
        self.root.join(prefix).join(format!("{rest}.json"))
    }

    /// Check if an object exists.
    pub fn exists(&self, hash: &Sha256Hash) -> bool {
        self.object_path(hash).exists()
    }

    /// Read an object from the CAS.
    pub fn read(&self, hash: &Sha256Hash) -> std::io::Result<CasObject> {
        let path = self.object_path(hash);
        let bytes = fs::read(path)?;
        let obj: CasObject = serde_json::from_slice(&bytes)?;
        // Verify the hash matches (tamper check).
        let recomputed = content_hash(&obj.payload)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        if recomputed != obj.sha256 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "CAS object hash mismatch: content was modified",
            ));
        }
        Ok(obj)
    }

    /// Write a new object to the CAS. Returns the hash.
    /// Fails if the object already exists (immutability guarantee).
    pub fn write(&self, mut obj: CasObject) -> std::io::Result<Sha256Hash> {
        // Compute hash from payload if not already set.
        if obj.sha256.as_hex() == "0".repeat(64) {
            obj.sha256 = content_hash(&obj.payload)
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        }

        let path = self.object_path(&obj.sha256);

        // Atomic write: write to temp, then rename.
        if path.exists() {
            // Object already exists — deduplication. Verify it matches.
            let existing = self.read(&obj.sha256)?;
            if existing.payload != obj.payload {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::AlreadyExists,
                    "hash collision: different payload for same hash",
                ));
            }
            return Ok(obj.sha256);
        }

        // Ensure parent directory exists.
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }

        // A unique temp name lets the object writer and Starlark workers
        // store the same content at once without clobbering each other.
        let temp_path = path.with_extension(format!("{}.tmp", uuid::Uuid::now_v7()));
        let bytes = serde_json::to_vec_pretty(&obj)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        fs::write(&temp_path, bytes)?;
        if let Err(error) = fs::rename(&temp_path, &path) {
            fs::remove_file(&temp_path).ok();
            // Another writer stored this content first: same hash, same payload.
            if path.exists() {
                return Ok(obj.sha256);
            }
            return Err(error);
        }

        // Make read-only as a safeguard (best-effort on Windows).
        let mut perms = fs::metadata(&path)?.permissions();
        perms.set_readonly(true);
        fs::set_permissions(&path, perms).ok();

        Ok(obj.sha256)
    }

    /// Get the full path to an object (for debugging/inspection).
    pub fn path(&self, hash: &Sha256Hash) -> PathBuf {
        self.object_path(hash)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempWorkspace;

    #[test]
    fn tables_with_every_cell_type_survive_a_disk_round_trip() {
        let workspace = TempWorkspace::new();
        let cas = Cas::new(workspace.path()).unwrap();
        let payload = BlockPayload::Table {
            columns: vec![TableColumn {
                name: "mixed".into(),
                col_type: TableType::String,
            }],
            rows: vec![
                vec![TableCell::Null],
                vec![TableCell::Bool(true)],
                vec![TableCell::Int(4)],
                vec![TableCell::Float(50.0)],
                vec![TableCell::Float(12.5)],
                vec![TableCell::String("A-100".into())],
            ],
        };
        let object = CasObject {
            schema_version: 1,
            uuid: uuid::Uuid::now_v7(),
            sha256: content_hash(&payload).unwrap(),
            parent_sha256: None,
            kind: BlockKind::Table,
            payload: payload.clone(),
            created_at: "2026-12-15T00:00:00Z".into(),
        };
        let sha = cas.write(object).unwrap();
        assert_eq!(cas.read(&sha).unwrap().payload, payload);
    }
}

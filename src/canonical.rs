//! RFC 8785 Canonical JSON + SHA-256 content addressing.
//!
//! Canonical JSON (RFC 8785) guarantees that semantically identical data
//! produces byte-for-byte identical output: object keys sorted
//! lexicographically, no insignificant whitespace, standardized number
//! formatting (no `-0.0`, no `NaN`/`Infinity`). The SHA-256 digest of
//! this canonical form is the content address.

use std::collections::BTreeMap;
use std::fmt;

use serde::ser::{SerializeMap, SerializeSeq};
use serde::{Deserialize, Serialize, Serializer};
use serde_json::Value as JsonValue;
use sha2::{Digest, Sha256};

/// A SHA-256 content hash, stored as hex string for transparent serde.
#[derive(Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Sha256Hash(String);

impl Sha256Hash {
    pub fn from_bytes(bytes: &[u8]) -> Self {
        Self(hex::encode(Sha256::digest(bytes)))
    }

    pub fn as_hex(&self) -> &str {
        &self.0
    }

    pub fn short(&self) -> String {
        self.0[..4].to_string()
    }
}

impl fmt::Debug for Sha256Hash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Sha256Hash({})", &self.0[..16])
    }
}

impl fmt::Display for Sha256Hash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl std::str::FromStr for Sha256Hash {
    type Err = hex::FromHexError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        hex::decode(s)?;
        Ok(Self(s.to_lowercase()))
    }
}

/// Serialize any `Serialize` value to RFC 8785 Canonical JSON bytes.
pub fn to_canonical_json<T: Serialize>(value: &T) -> Result<Vec<u8>, serde_json::Error> {
    let canonical = CanonicalValue::from_serde(value)?;
    serde_json::to_vec(&canonical)
}

/// Compute the SHA-256 content hash of a serializable value via Canonical JSON.
pub fn content_hash<T: Serialize>(value: &T) -> Result<Sha256Hash, serde_json::Error> {
    let bytes = to_canonical_json(value)?;
    Ok(Sha256Hash::from_bytes(&bytes))
}

/// Internal representation that enforces RFC 8785 canonical form on serialization.
#[derive(Clone, Debug, PartialEq)]
enum CanonicalValue {
    Null,
    Bool(bool),
    Integer(i64),
    Float(f64),
    String(String),
    Array(Vec<CanonicalValue>),
    Object(BTreeMap<String, CanonicalValue>),
}

impl CanonicalValue {
    fn from_serde<T: Serialize>(value: &T) -> Result<Self, serde_json::Error> {
        let json = serde_json::to_value(value)?;
        Self::from_json_value(&json)
    }

    fn from_json_value(v: &JsonValue) -> Result<Self, serde_json::Error> {
        Ok(match v {
            JsonValue::Null => CanonicalValue::Null,
            JsonValue::Bool(b) => CanonicalValue::Bool(*b),
            JsonValue::Number(n) => {
                if let Some(i) = n.as_i64() {
                    CanonicalValue::Integer(i)
                } else if let Some(f) = n.as_f64() {
                    // RFC 8785: reject NaN, Infinity, -Infinity
                    if !f.is_finite() {
                        return Err(serde_json::Error::io(std::io::Error::new(
                            std::io::ErrorKind::InvalidData,
                            "non-finite number not allowed in canonical JSON",
                        )));
                    }
                    // Normalize -0.0 to 0.0
                    if f == 0.0 {
                        CanonicalValue::Integer(0)
                    } else {
                        CanonicalValue::Float(f)
                    }
                } else {
                    return Err(serde_json::Error::io(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        "invalid number",
                    )));
                }
            }
            JsonValue::String(s) => CanonicalValue::String(s.clone()),
            JsonValue::Array(arr) => CanonicalValue::Array(
                arr.iter()
                    .map(Self::from_json_value)
                    .collect::<Result<_, _>>()?,
            ),
            JsonValue::Object(obj) => {
                let mut map = BTreeMap::new();
                for (k, v) in obj {
                    map.insert(k.clone(), Self::from_json_value(v)?);
                }
                CanonicalValue::Object(map)
            }
        })
    }
}

impl Serialize for CanonicalValue {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            CanonicalValue::Null => serializer.serialize_none(),
            CanonicalValue::Bool(b) => serializer.serialize_bool(*b),
            CanonicalValue::Integer(i) => serializer.serialize_i64(*i),
            CanonicalValue::Float(f) => serializer.serialize_f64(*f),
            CanonicalValue::String(s) => serializer.serialize_str(s),
            CanonicalValue::Array(arr) => {
                let mut seq = serializer.serialize_seq(Some(arr.len()))?;
                for v in arr {
                    seq.serialize_element(v)?;
                }
                seq.end()
            }
            CanonicalValue::Object(obj) => {
                let mut map = serializer.serialize_map(Some(obj.len()))?;
                for (k, v) in obj {
                    map.serialize_entry(k, v)?;
                }
                map.end()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_canonical_json_key_ordering() {
        let a = serde_json::json!({"b": 1, "a": 2});
        let b = serde_json::json!({"a": 2, "b": 1});
        let ha = content_hash(&a).unwrap();
        let hb = content_hash(&b).unwrap();
        assert_eq!(ha, hb, "key order must not affect hash");
    }

    #[test]
    fn test_canonical_json_float_normalization() {
        let pos_zero = serde_json::json!(0.0);
        let neg_zero = serde_json::json!(-0.0);
        let hp = content_hash(&pos_zero).unwrap();
        let hn = content_hash(&neg_zero).unwrap();
        assert_eq!(hp, hn, "-0.0 must canonicalize to 0.0");
    }

    #[test]
    fn test_canonical_json_rejects_nan() {
        // Going through `json!` converts non-finite floats to JSON null before
        // our canonicalizer receives them. Pass the raw float to exercise the
        // serializer's non-finite number rejection.
        assert!(content_hash(&f64::NAN).is_err());
        assert!(content_hash(&f64::INFINITY).is_err());
    }
}

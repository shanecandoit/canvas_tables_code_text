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
use serde_value::Value as SerdeValue;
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
    Unsigned(u64),
    Float(f64),
    String(String),
    Array(Vec<CanonicalValue>),
    Object(Vec<(String, CanonicalValue)>),
}

impl CanonicalValue {
    fn from_serde<T: Serialize>(value: &T) -> Result<Self, serde_json::Error> {
        let value =
            serde_value::to_value(value).map_err(|error| canonical_error(&error.to_string()))?;
        Self::from_serde_value(value)
    }

    fn from_serde_value(value: SerdeValue) -> Result<Self, serde_json::Error> {
        Ok(match value {
            SerdeValue::Unit | SerdeValue::Option(None) => Self::Null,
            SerdeValue::Option(Some(value)) | SerdeValue::Newtype(value) => {
                return Self::from_serde_value(*value);
            }
            SerdeValue::Bool(value) => Self::Bool(value),
            SerdeValue::I8(value) => Self::Integer(i64::from(value)),
            SerdeValue::I16(value) => Self::Integer(i64::from(value)),
            SerdeValue::I32(value) => Self::Integer(i64::from(value)),
            SerdeValue::I64(value) => Self::Integer(value),
            SerdeValue::U8(value) => Self::Unsigned(u64::from(value)),
            SerdeValue::U16(value) => Self::Unsigned(u64::from(value)),
            SerdeValue::U32(value) => Self::Unsigned(u64::from(value)),
            SerdeValue::U64(value) => Self::Unsigned(value),
            SerdeValue::F32(value) => Self::from_float(f64::from(value))?,
            SerdeValue::F64(value) => Self::from_float(value)?,
            SerdeValue::Char(value) => Self::String(value.to_string()),
            SerdeValue::String(value) => Self::String(value),
            SerdeValue::Bytes(bytes) => Self::Array(
                bytes
                    .into_iter()
                    .map(|byte| Self::Unsigned(u64::from(byte)))
                    .collect(),
            ),
            SerdeValue::Seq(values) => Self::Array(
                values
                    .into_iter()
                    .map(Self::from_serde_value)
                    .collect::<Result<_, _>>()?,
            ),
            SerdeValue::Map(values) => {
                // serde_json::Number serializes as a private one-field map
                // when captured by serde-value. Unwrap that representation
                // so numeric JSON values keep their number semantics.
                if let Some(number) = serde_json_number(&values) {
                    return Self::from_number_string(number);
                }
                let mut entries = values
                    .into_iter()
                    .map(|(key, value)| Ok((Self::map_key(key)?, Self::from_serde_value(value)?)))
                    .collect::<Result<Vec<_>, serde_json::Error>>()?;
                entries.sort_by(|left, right| left.0.encode_utf16().cmp(right.0.encode_utf16()));
                Self::Object(entries)
            }
        })
    }

    fn from_float(value: f64) -> Result<Self, serde_json::Error> {
        if !value.is_finite() {
            return Err(canonical_error(
                "non-finite number not allowed in canonical JSON",
            ));
        }
        if value == 0.0 {
            return Ok(Self::Integer(0));
        }
        if value.fract() == 0.0 {
            if (-9_223_372_036_854_775_808.0..9_223_372_036_854_775_808.0).contains(&value) {
                return Ok(Self::Integer(value as i64));
            }
            if (0.0..18_446_744_073_709_551_616.0).contains(&value) {
                return Ok(Self::Unsigned(value as u64));
            }
        }
        Ok(Self::Float(value))
    }

    fn from_number_string(number: &str) -> Result<Self, serde_json::Error> {
        if let Ok(value) = number.parse::<i64>() {
            return Ok(Self::Integer(value));
        }
        if let Ok(value) = number.parse::<u64>() {
            return Ok(Self::Unsigned(value));
        }
        number
            .parse::<f64>()
            .map_err(|_| canonical_error("invalid JSON number"))
            .and_then(Self::from_float)
    }

    fn map_key(value: SerdeValue) -> Result<String, serde_json::Error> {
        Ok(match value {
            SerdeValue::String(value) => value,
            SerdeValue::Char(value) => value.to_string(),
            SerdeValue::Bool(value) => value.to_string(),
            SerdeValue::I8(value) => value.to_string(),
            SerdeValue::I16(value) => value.to_string(),
            SerdeValue::I32(value) => value.to_string(),
            SerdeValue::I64(value) => value.to_string(),
            SerdeValue::U8(value) => value.to_string(),
            SerdeValue::U16(value) => value.to_string(),
            SerdeValue::U32(value) => value.to_string(),
            SerdeValue::U64(value) => value.to_string(),
            SerdeValue::F32(value) if value.is_finite() => value.to_string(),
            SerdeValue::F64(value) if value.is_finite() => value.to_string(),
            _ => return Err(canonical_error("JSON object keys must be finite scalars")),
        })
    }
}

fn serde_json_number(values: &BTreeMap<SerdeValue, SerdeValue>) -> Option<&str> {
    let [(SerdeValue::String(key), SerdeValue::String(value))] =
        values.iter().collect::<Vec<_>>().as_slice()
    else {
        return None;
    };
    (key == "$serde_json::private::Number").then_some(value.as_str())
}

fn canonical_error(message: &str) -> serde_json::Error {
    serde_json::Error::io(std::io::Error::new(
        std::io::ErrorKind::InvalidData,
        message.to_owned(),
    ))
}

impl Serialize for CanonicalValue {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            CanonicalValue::Null => serializer.serialize_none(),
            CanonicalValue::Bool(b) => serializer.serialize_bool(*b),
            CanonicalValue::Integer(i) => serializer.serialize_i64(*i),
            CanonicalValue::Unsigned(u) => serializer.serialize_u64(*u),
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
    fn test_canonical_json_sorts_keys_by_utf16_code_units() {
        let value = serde_json::json!({"\u{e000}": 2, "𐀀": 1});
        let bytes = to_canonical_json(&value).unwrap();
        assert_eq!(
            String::from_utf8(bytes).unwrap(),
            "{\"𐀀\":1,\"\u{e000}\":2}"
        );
    }

    #[test]
    fn test_canonical_json_float_normalization() {
        let pos_zero = serde_json::json!(0.0);
        let neg_zero = serde_json::json!(-0.0);
        let hp = content_hash(&pos_zero).unwrap();
        let hn = content_hash(&neg_zero).unwrap();
        assert_eq!(
            hp,
            hn,
            "-0.0 must canonicalize to 0.0: positive={:?}, negative={:?}",
            to_canonical_json(&pos_zero).unwrap(),
            to_canonical_json(&neg_zero).unwrap()
        );
    }

    #[test]
    fn test_canonical_json_rejects_nan() {
        #[derive(Serialize)]
        struct WithFloat {
            value: f64,
        }
        assert!(content_hash(&WithFloat { value: f64::NAN }).is_err());
        assert!(
            content_hash(&WithFloat {
                value: f64::INFINITY
            })
            .is_err()
        );
    }
}

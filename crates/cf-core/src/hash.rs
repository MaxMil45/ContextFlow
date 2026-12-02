//! Deterministic snapshot hashing.
//!
//! The hash is computed over a canonical JSON encoding: object keys sorted
//! lexicographically at every level, no insignificant whitespace. The same
//! payload therefore always produces the same bytes and the same hash,
//! independent of struct field order or map insertion order.

use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::Result;

/// Encode `value` as canonical JSON.
pub fn canonical_json<T: Serialize>(value: &T) -> Result<String> {
    let mut value = serde_json::to_value(value)?;
    value.sort_all_objects();
    Ok(serde_json::to_string(&value)?)
}

/// Lower-case hex SHA-256 of `bytes`.
pub fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// Canonical hash of any serialisable value.
pub fn content_hash<T: Serialize>(value: &T) -> Result<String> {
    Ok(sha256_hex(canonical_json(value)?.as_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn key_order_does_not_change_hash() {
        let a = json!({"b": 1, "a": {"y": [1, 2], "x": null}});
        let b = json!({"a": {"x": null, "y": [1, 2]}, "b": 1});
        assert_eq!(content_hash(&a).unwrap(), content_hash(&b).unwrap());
    }

    #[test]
    fn array_order_does_change_hash() {
        let a = json!([1, 2]);
        let b = json!([2, 1]);
        assert_ne!(content_hash(&a).unwrap(), content_hash(&b).unwrap());
    }

    #[test]
    fn canonical_form_is_compact_and_sorted() {
        let v = json!({"z": 1, "a": {"c": true, "b": "x"}});
        assert_eq!(
            canonical_json(&v).unwrap(),
            r#"{"a":{"b":"x","c":true},"z":1}"#
        );
    }

    #[test]
    fn known_sha256_vector() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn golden_canonical_hash_is_stable() {
        let v = json!({
            "z": [3, {"b": "two", "a": 1}],
            "a": {"c": true, "b": "x"}
        });
        let json = canonical_json(&v).unwrap();
        assert_eq!(
            json,
            r#"{"a":{"b":"x","c":true},"z":[3,{"a":1,"b":"two"}]}"#
        );
        assert_eq!(
            content_hash(&v).unwrap(),
            sha256_hex(br#"{"a":{"b":"x","c":true},"z":[3,{"a":1,"b":"two"}]}"#)
        );
    }
}

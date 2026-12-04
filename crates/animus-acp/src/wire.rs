//! Duplicate-key-tolerant dual-case JSON wire deserialization helpers for ACP payloads.
//!
//! Real-world `agy 1.5.22 acp` responses emit BOTH `camelCase` and `snake_case` keys
//! inside the same JSON object (for example `{"loadSession":true,"load_session":true}`),
//! which causes `serde`'s `#[serde(alias = "...")]` to fail with `duplicate field`.
//! These helpers parse into a [`serde_json::Map`] first and resolve candidate keys in
//! deterministic priority order without ever rejecting coexisting dual-case keys.

use serde::de::{self, Deserialize, DeserializeOwned, Deserializer};
use serde_json::{Map, Value};

/// Deserializes a JSON object into a [`serde_json::Map`].
pub(crate) fn deserialize_object<'de, D>(deserializer: D) -> Result<Map<String, Value>, D::Error>
where
    D: Deserializer<'de>,
{
    Map::<String, Value>::deserialize(deserializer)
}

/// Extracts and deserializes the first present non-null key from `keys` in priority order.
pub(crate) fn extract_optional<T, E>(
    map: &Map<String, Value>,
    keys: &[&str],
) -> Result<Option<T>, E>
where
    T: DeserializeOwned,
    E: de::Error,
{
    for key in keys {
        if let Some(val) = map.get(*key) {
            if val.is_null() {
                continue;
            }
            let parsed = serde_json::from_value(val.clone()).map_err(E::custom)?;
            return Ok(Some(parsed));
        }
    }
    Ok(None)
}

/// Extracts the first present non-null key from `keys`, falling back to `T::default()`.
pub(crate) fn extract_or_default<T, E>(map: &Map<String, Value>, keys: &[&str]) -> Result<T, E>
where
    T: DeserializeOwned + Default,
    E: de::Error,
{
    Ok(extract_optional(map, keys)?.unwrap_or_default())
}

/// Extracts the first present non-null key from `keys`, or returns `missing_field` for `keys[0]`.
pub(crate) fn extract_required<T, E>(
    map: &Map<String, Value>,
    keys: &[&'static str],
) -> Result<T, E>
where
    T: DeserializeOwned,
    E: de::Error,
{
    match extract_optional(map, keys)? {
        Some(val) => Ok(val),
        None => Err(E::missing_field(keys.first().copied().unwrap_or("field"))),
    }
}

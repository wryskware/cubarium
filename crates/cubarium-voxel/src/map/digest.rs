//! Document digests. Object keys are sorted recursively regardless of serde_json features.
//! Legacy hashes used struct declaration order; project that order onto the stored keys,
//! so newly defaulted fields are never inserted into an older writer's hash.
use serde::{
    Deserialize, Serialize,
    de::{MapAccess, Visitor},
};
use serde_json::{Value, value::RawValue};
use sha2::{Digest, Sha256};

pub fn hash(domain: &[u8], bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(domain);
    h.update(bytes);
    format!("{:x}", h.finalize())
}

pub fn canonical(domain: &[u8], value: &Value) -> String {
    let mut bytes = Vec::new();
    canonical_bytes(value, &mut bytes);
    hash(domain, &bytes)
}

fn canonical_bytes(value: &Value, out: &mut Vec<u8>) {
    match value {
        Value::Object(object) => {
            out.push(b'{');
            let mut fields: Vec<_> = object.iter().collect();
            fields.sort_unstable_by(|(a, _), (b, _)| a.cmp(b));
            for (n, (key, value)) in fields.into_iter().enumerate() {
                if n > 0 {
                    out.push(b',');
                }
                serde_json::to_writer(&mut *out, key).expect("JSON key serialises");
                out.push(b':');
                canonical_bytes(value, out);
            }
            out.push(b'}');
        }
        Value::Array(values) => {
            out.push(b'[');
            for (n, value) in values.iter().enumerate() {
                if n > 0 {
                    out.push(b',');
                }
                canonical_bytes(value, out);
            }
            out.push(b']');
        }
        _ => serde_json::to_writer(out, value).expect("JSON value serialises"),
    }
}

/// The pre-canonical algorithm on the current typed schema, or on the schema the
/// document actually contains. The caller parses/validates the typed inputs first.
pub fn legacy_matches<T: Serialize>(domain: &[u8], typed: &T, raw: &Value, want: &str) -> bool {
    let bytes = serde_json::to_vec(typed).expect("digest inputs serialise");
    if hash(domain, &bytes) == want {
        return true;
    }
    let template: &RawValue = serde_json::from_slice(&bytes).expect("typed JSON parses");
    hash(domain, project(template, raw).as_bytes()) == want
}

// RawValue preserves the struct serializer's field order without enabling
// preserve_order (which would change Value serialization throughout the workspace).
struct Fields<'a>(Vec<(String, &'a RawValue)>);
impl<'de> Deserialize<'de> for Fields<'de> {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct FieldsVisitor;
        impl<'de> Visitor<'de> for FieldsVisitor {
            type Value = Fields<'de>;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a JSON object")
            }
            fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
                let mut fields = Vec::new();
                while let Some(pair) = map.next_entry()? {
                    fields.push(pair);
                }
                Ok(Fields(fields))
            }
        }
        d.deserialize_map(FieldsVisitor)
    }
}

fn project(template: &RawValue, raw: &Value) -> String {
    match raw {
        Value::Object(object) if template.get().starts_with('{') => {
            let Fields(fields) = serde_json::from_str(template.get()).expect("typed object parses");
            let mut rest: std::collections::BTreeMap<_, _> = object.iter().collect();
            let mut output = Vec::new();
            for (key, value) in fields {
                if let Some(raw) = rest.remove(&key) {
                    output.push(format!(
                        "{}:{}",
                        serde_json::to_string(&key).unwrap(),
                        project(value, raw)
                    ));
                }
            }
            // Never ignore a document key absent from the current typed schema.
            for (key, value) in rest {
                output.push(format!("{}:{}", serde_json::to_string(key).unwrap(), value));
            }
            format!("{{{}}}", output.join(","))
        }
        Value::Array(array) if template.get().starts_with('[') => {
            let fields: Vec<&RawValue> =
                serde_json::from_str(template.get()).expect("typed array parses");
            let values: Vec<_> = array
                .iter()
                .enumerate()
                .map(|(n, raw)| {
                    fields
                        .get(n)
                        .map_or_else(|| raw.to_string(), |template| project(template, raw))
                })
                .collect();
            format!("[{}]", values.join(","))
        }
        _ => raw.to_string(),
    }
}

pub const POPULATION_DOMAIN: &[u8] = b"cubarium-map-population-v1\0";

/// Entry order has never been a population input. Preserve every stored field while
/// sorting the five known entry lists; all other arrays keep their document order.
pub fn sorted_population(value: &Value) -> Value {
    let mut value = value.clone();
    for name in ["dens", "animals", "plants", "cover", "extras"] {
        if let Some(entries) = value.get_mut(name).and_then(Value::as_array_mut) {
            entries.sort_by_key(|entry| entry.get("id").and_then(Value::as_u64));
        }
    }
    value
}

pub fn population(value: &Value) -> String {
    canonical(POPULATION_DOMAIN, &sorted_population(value))
}

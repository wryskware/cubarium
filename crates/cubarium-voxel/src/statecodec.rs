//! **The entity-state codec** (SAVE-FORMAT, Wrysk 2026-10-22): the plant and animal layers'
//! state and the colony layer's save extension, written so a routine change to a saved struct
//! no longer breaks every save.
//!
//! The bytes are **MessagePack with every struct a map keyed by field name and every enum
//! variant written by name** (`rmp-serde`'s `to_vec_named`). A per-key array (one entry per
//! founder, food, plant species, …) is saved as a map keyed by the key's name through
//! [`Keyed`], so a new species or food is not a new layout either. Bulk numeric grids (a
//! value per cell) stay compact: positional bytes inside the named envelope ([`compact`]: the
//! plant layer's per-cell `ground` and `sky` and its ground-cover field's cells and seeds); a
//! change to a compact value's element type is a layout change, so a bump. The world layer
//! (voxels, water) is on it too since WORLD-SAVE ([`crate::snapshot`]), its per-cell arrays raw
//! binary entries.
//!
//! ## What a change to a saved struct needs (the tolerance rules)
//!
//! - **A field added**: give it `#[serde(default)]` (or `#[serde(default = "…")]`): an older
//!   save loads it at that default. (An `Option` field reads as `None` without one; any other
//!   field without a default makes older saves refuse, which is a bump.)
//! - **A field removed**: nothing. An older save's value for it is ignored. Never put
//!   `deny_unknown_fields` on saved state.
//! - **A field renamed**: `#[serde(alias = "old_name")]` on the new name.
//! - **An enum variant added** (or variants reordered): nothing; variants are saved by name.
//!   A variant renamed takes `#[serde(alias = "Old")]` like a field.
//! - **A key added to a per-key array** (a founder, a food, a species): nothing; a save
//!   without it loads that entry at its default, and a key this build no longer has is
//!   ignored.
//! - **A field retyped, or a field or variant whose *meaning* changes**: this is the one case
//!   these rules do not cover. It needs the layer's schema bumped and, from 0.1, a converter.
//!
//! ## The policy (2026-10-22, while Cubarium is 0.0.x)
//!
//! Bump a layer's schema **only when meaning changes** (or a change the rules above cannot
//! read). Before 0.1 a bump that does not convert older saves says so in its commit message
//! (`no conversion: <layer> schema N refuses N-1 saves`), so nothing is refused silently.
//! From 0.1 a converter from the previous schema is required. Saves from before this codec
//! (positional postcard) are refused by name ([`Head::Positional`]); they are not migrated.
//!
//! The config documents inside a save ([`crate::savedoc`], CBOR) were already named and keep
//! their own rules.

use std::marker::PhantomData;

use serde::de::{DeserializeOwned, DeserializeSeed, IgnoredAny, MapAccess, Visitor};
use serde::ser::SerializeMap;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// `v` as named MessagePack.
pub fn encode<T: Serialize + ?Sized>(v: &T) -> Vec<u8> {
    let mut out = Vec::new();
    rmp_serde::encode::write_named(&mut out, v).expect("saved state always serializes");
    out
}

/// One named MessagePack value at the front of `bytes`, and what follows it.
pub fn decode_prefix<'a, T: DeserializeOwned>(bytes: &'a [u8]) -> Result<(T, &'a [u8]), rmp_serde::decode::Error> {
    // The reader takes exactly the bytes of the value it reads (no lookahead), so what is left
    // of the slice is what follows it.
    let mut rest = bytes;
    let v = T::deserialize(&mut rmp_serde::Deserializer::new(&mut rest))?;
    Ok((v, rest))
}

/// Exactly one named MessagePack value.
pub fn decode<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, rmp_serde::decode::Error> {
    rmp_serde::from_slice(bytes)
}

/// What the front of a saved layer says it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Head {
    /// A named envelope (a map whose first entry is `schema`) of this schema.
    Named(u32),
    /// A save from before this codec: positional postcard, whose first value is its schema tag
    /// (a varint). Refused by name, never migrated.
    Positional(u32),
}

/// The schema at the front of a saved layer: a named envelope's `schema` entry (written first),
/// or a positional save's leading tag. `None` when the bytes are neither.
pub fn head(bytes: &[u8]) -> Option<Head> {
    let first = *bytes.first()?;
    // A positional save starts with its tag's varint; every tag a layer ever wrote is below
    // 128, one byte, which MessagePack reads as a positive fixint and never as a map.
    if first < 0x80 {
        return Some(Head::Positional(u32::from(first)));
    }
    let mut rd = bytes;
    rmp::decode::read_map_len(&mut rd).ok()?;
    let mut key = [0u8; 6];
    let name = rmp::decode::read_str(&mut rd, &mut key).ok()?;
    if name != "schema" {
        return None;
    }
    rmp::decode::read_int::<u32, _>(&mut rd).ok().map(Head::Named)
}

/// `bytes` (a named envelope) with its `schema` entry set to `schema`: for tests that check a
/// layer refuses another version. `None` when `bytes` is not a named envelope.
pub fn retag(bytes: &[u8], schema: u32) -> Option<Vec<u8>> {
    head(bytes).filter(|h| matches!(h, Head::Named(_)))?;
    let mut rd = bytes;
    let len = rmp::decode::read_map_len(&mut rd).ok()?;
    let mut key = [0u8; 6];
    rmp::decode::read_str(&mut rd, &mut key).ok()?;
    rmp::decode::read_int::<u64, _>(&mut rd).ok()?;
    let mut out = Vec::with_capacity(bytes.len());
    rmp::encode::write_map_len(&mut out, len).ok()?;
    rmp::encode::write_str(&mut out, "schema").ok()?;
    rmp::encode::write_uint(&mut out, u64::from(schema)).ok()?;
    out.extend_from_slice(rd);
    Some(out)
}

/// The words for a save from before this codec, for a layer's refusal.
pub fn positional_refusal(layer: &str, tag: u32) -> String {
    format!(
        "this {layer} save (positional schema {tag}) is from before saves were written by field name \
         (SAVE-FORMAT, 2026-10-22) and is not converted; start a fresh world"
    )
}

// --- Per-key arrays as maps by name ---------------------------------------------------------

/// A key a per-key array is indexed by (a founder, a food, a plant species, …): its entry
/// count and each index's name in a save. A name, once saved, stays (rename with care: an
/// older save's entry under the old name would load at its default).
pub trait Key {
    const COUNT: usize;
    fn key(i: usize) -> &'static str;
}

/// How one saved value is written and read: as it is ([`Plain`]) or as a map by key name
/// ([`Keyed`]).
pub trait Codec<V> {
    fn ser<S: Serializer>(v: &V, s: S) -> Result<S::Ok, S::Error>;
    fn de<'de, D: Deserializer<'de>>(d: D) -> Result<V, D::Error>;
    /// The value of an entry a save lacks.
    fn fresh() -> V;
}

/// A value saved as its own `Serialize` writes it.
pub struct Plain;

impl<V: Serialize + DeserializeOwned + Default> Codec<V> for Plain {
    fn ser<S: Serializer>(v: &V, s: S) -> Result<S::Ok, S::Error> {
        v.serialize(s)
    }
    fn de<'de, D: Deserializer<'de>>(d: D) -> Result<V, D::Error> {
        V::deserialize(d)
    }
    fn fresh() -> V {
        V::default()
    }
}

/// A `[V; K::COUNT]` saved as a map from each key's name to its entry (each entry by `C`): an
/// entry the save lacks takes `C::fresh()`, a name this build does not know is ignored.
pub struct Keyed<K, C>(PhantomData<(K, C)>);

struct By<'a, C, V>(&'a V, PhantomData<C>);

impl<C: Codec<V>, V> Serialize for By<'_, C, V> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        C::ser(self.0, s)
    }
}

struct SeedOf<C, V>(PhantomData<(C, V)>);

impl<'de, C: Codec<V>, V> DeserializeSeed<'de> for SeedOf<C, V> {
    type Value = V;
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<V, D::Error> {
        C::de(d)
    }
}

/// A key's name read as its index (`None`: a name this build does not know).
struct IndexOf<K>(PhantomData<K>);

impl<'de, K: Key> DeserializeSeed<'de> for IndexOf<K> {
    type Value = Option<usize>;
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<Option<usize>, D::Error> {
        d.deserialize_str(self)
    }
}

impl<K: Key> Visitor<'_> for IndexOf<K> {
    type Value = Option<usize>;
    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("a key name")
    }
    fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<Option<usize>, E> {
        Ok((0..K::COUNT).find(|&i| K::key(i) == v))
    }
}

struct KeyedVisitor<K, C, V, const N: usize>(PhantomData<(K, C, V)>);

impl<'de, K: Key, C: Codec<V>, V, const N: usize> Visitor<'de> for KeyedVisitor<K, C, V, N> {
    type Value = [V; N];
    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("a map by key name")
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<[V; N], A::Error> {
        let mut out: [V; N] = std::array::from_fn(|_| C::fresh());
        while let Some(at) = map.next_key_seed(IndexOf::<K>(PhantomData))? {
            match at {
                Some(i) => out[i] = map.next_value_seed(SeedOf::<C, V>(PhantomData))?,
                None => {
                    map.next_value::<IgnoredAny>()?;
                }
            }
        }
        Ok(out)
    }
}

impl<K: Key, C: Codec<V>, V, const N: usize> Codec<[V; N]> for Keyed<K, C> {
    fn ser<S: Serializer>(v: &[V; N], s: S) -> Result<S::Ok, S::Error> {
        debug_assert_eq!(N, K::COUNT, "a per-key array is as long as its key");
        let mut m = s.serialize_map(Some(N))?;
        for (i, x) in v.iter().enumerate() {
            m.serialize_entry(K::key(i), &By::<C, V>(x, PhantomData))?;
        }
        m.end()
    }
    fn de<'de, D: Deserializer<'de>>(d: D) -> Result<[V; N], D::Error> {
        d.deserialize_map(KeyedVisitor::<K, C, V, N>(PhantomData))
    }
    fn fresh() -> [V; N] {
        std::array::from_fn(|_| C::fresh())
    }
}

/// `#[serde(with = "…")]` modules for per-key arrays: `keyed_with!(pub(crate) by_founder =
/// Keyed<crate::Founder, Plain>);` (types by absolute path).
#[macro_export]
macro_rules! keyed_with {
    ($($vis:vis $name:ident = $codec:ty;)+) => {$(
        $vis mod $name {
            #[allow(unused_imports)]
            use $crate::statecodec::{Codec, Keyed, Plain};
            pub fn serialize<V, S: serde::Serializer>(v: &V, s: S) -> Result<S::Ok, S::Error>
            where
                $codec: Codec<V>,
            {
                <$codec as Codec<V>>::ser(v, s)
            }
            pub fn deserialize<'de, V, D: serde::Deserializer<'de>>(d: D) -> Result<V, D::Error>
            where
                $codec: Codec<V>,
            {
                <$codec as Codec<V>>::de(d)
            }
        }
    )+};
}

// --- Compact (positional) values inside the named envelope ----------------------------------

/// A bulk value (a value per cell) saved compact: its postcard bytes as one binary entry of the
/// named envelope. Its own layout is positional, so a change to its element type is a bump.
pub mod compact {
    use super::*;

    /// `v` as a compact field holds it: for fixtures and tools that build or edit a value
    /// through its serialized form (a compact field reads as these bytes in any format).
    pub fn encode<V: Serialize>(v: &V) -> Vec<u8> {
        postcard::to_stdvec(v).expect("a compact value always serializes")
    }

    /// What [`encode`] wrote, read back.
    pub fn decode<V: DeserializeOwned>(bytes: &[u8]) -> Result<V, postcard::Error> {
        postcard::from_bytes(bytes)
    }

    pub fn serialize<V: Serialize, S: Serializer>(v: &V, s: S) -> Result<S::Ok, S::Error> {
        let bytes = postcard::to_stdvec(v).map_err(serde::ser::Error::custom)?;
        s.serialize_bytes(&bytes)
    }

    pub fn deserialize<'de, V: DeserializeOwned, D: Deserializer<'de>>(d: D) -> Result<V, D::Error> {
        let bytes: serde_bytes::ByteBuf = Deserialize::deserialize(d)?;
        postcard::from_bytes(&bytes).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    //! The tolerance rules, each through [`encode`] / [`decode`]: what an older or newer build's
    //! struct saved reads as here.
    use super::*;

    #[derive(Serialize, Deserialize, Debug, PartialEq)]
    struct Old {
        a: u32,
        kept: f64,
        gone: Vec<u8>,
        old_name: i64,
        pick: Pick1,
    }

    #[derive(Serialize, Deserialize, Debug, PartialEq, Clone, Copy)]
    enum Pick1 {
        A,
        B { x: u8 },
    }

    #[derive(Serialize, Deserialize, Debug, PartialEq)]
    enum Pick2 {
        New,
        B { x: u8 },
        A,
    }

    fn seven() -> u16 {
        7
    }

    #[derive(Serialize, Deserialize, Debug, PartialEq)]
    struct New {
        // Reordered, one removed (`gone`), one renamed, two added.
        kept: f64,
        #[serde(alias = "old_name")]
        new_name: i64,
        a: u32,
        #[serde(default)]
        added: Vec<u32>,
        #[serde(default = "seven")]
        added_seven: u16,
        maybe: Option<u8>,
        pick: Pick2,
    }

    fn old() -> Old {
        Old { a: 3, kept: 0.25, gone: vec![1, 2], old_name: -9, pick: Pick1::B { x: 4 } }
    }

    #[test]
    fn an_added_field_loads_an_older_save_at_its_default() {
        let new: New = decode(&encode(&old())).unwrap();
        assert_eq!((new.added, new.added_seven, new.maybe), (Vec::new(), 7, None));
    }

    #[test]
    fn a_removed_field_is_ignored_and_the_rest_reads_by_name() {
        let new: New = decode(&encode(&old())).unwrap();
        assert_eq!((new.a, new.kept), (3, 0.25));
    }

    #[test]
    fn a_renamed_field_loads_through_its_alias() {
        let new: New = decode(&encode(&old())).unwrap();
        assert_eq!(new.new_name, -9);
    }

    #[test]
    fn a_new_enum_variant_and_reordered_variants_do_not_break_older_saves() {
        let new: New = decode(&encode(&old())).unwrap();
        assert_eq!(new.pick, Pick2::B { x: 4 });
        let mut o = old();
        o.pick = Pick1::A;
        assert_eq!(decode::<New>(&encode(&o)).unwrap().pick, Pick2::A);
    }

    #[test]
    fn a_field_without_a_default_is_refused_not_invented() {
        #[derive(Deserialize)]
        #[allow(dead_code)]
        struct Needs {
            a: u32,
            required: u32,
        }
        assert!(decode::<Needs>(&encode(&old())).is_err());
    }

    struct Two;
    impl Key for Two {
        const COUNT: usize = 2;
        fn key(i: usize) -> &'static str {
            ["left", "right"][i]
        }
    }
    struct Three;
    impl Key for Three {
        const COUNT: usize = 3;
        fn key(i: usize) -> &'static str {
            ["right", "middle", "left"][i]
        }
    }
    crate::keyed_with! {
        by_two = Keyed<super::Two, Plain>;
        by_three = Keyed<super::Three, Plain>;
        by_two_three = Keyed<super::Two, Keyed<super::Three, Plain>>;
    }

    #[derive(Serialize, Deserialize, Debug, PartialEq)]
    struct PerTwo {
        #[serde(with = "by_two")]
        n: [u64; 2],
        #[serde(with = "by_two_three")]
        nested: [[f64; 3]; 2],
    }

    #[derive(Serialize, Deserialize, Debug, PartialEq)]
    struct PerThree {
        #[serde(with = "by_three")]
        n: [u64; 3],
    }

    #[test]
    fn a_per_key_array_round_trips_by_name() {
        let v = PerTwo { n: [5, 6], nested: [[1.0, 2.0, 3.0], [4.0, 5.0, 6.0]] };
        assert_eq!(decode::<PerTwo>(&encode(&v)).unwrap(), v);
    }

    /// A key added (`middle`) loads at its default, a key gone (none here) would be ignored, and
    /// entries land by name whatever the order of the keys.
    #[test]
    fn a_per_key_array_with_a_new_key_loads_an_older_save() {
        let older = PerTwo { n: [5, 6], nested: [[0.0; 3]; 2] };
        let newer: PerThree = decode(&encode(&older)).unwrap();
        assert_eq!(newer.n, [6, 0, 5]);
        // And back: `middle` is a key the two-key build does not know.
        let back: PerTwo = decode(&encode(&PerThree { n: [1, 2, 3] })).map(|p: PerTwoN| p.into()).unwrap();
        assert_eq!(back.n, [3, 1]);
    }

    #[derive(Deserialize)]
    struct PerTwoN {
        #[serde(with = "by_two")]
        n: [u64; 2],
    }
    impl From<PerTwoN> for PerTwo {
        fn from(p: PerTwoN) -> PerTwo {
            PerTwo { n: p.n, nested: [[0.0; 3]; 2] }
        }
    }

    #[derive(Serialize, Deserialize, Debug, PartialEq)]
    struct Env {
        schema: u32,
        body: u8,
    }

    #[test]
    fn the_head_names_a_named_envelope_and_a_positional_save() {
        assert_eq!(head(&encode(&Env { schema: 98, body: 1 })), Some(Head::Named(98)));
        let positional = postcard::to_stdvec(&(97u32, 5u8)).unwrap();
        assert_eq!(head(&positional), Some(Head::Positional(97)));
        assert_eq!(head(&[]), None);
        assert_eq!(head(&encode(&(1u8, 2u8))), None);
        let bytes = encode(&Env { schema: 98, body: 1 });
        let other = retag(&bytes, 300).unwrap();
        assert_eq!(head(&other), Some(Head::Named(300)));
        assert_eq!(decode::<Env>(&other).unwrap(), Env { schema: 300, body: 1 });
    }

    #[test]
    fn a_prefix_reads_and_leaves_what_follows() {
        let mut bytes = encode(&Env { schema: 1, body: 2 });
        bytes.extend(encode(&vec![("x".to_string(), 3u8)]));
        let (env, rest): (Env, &[u8]) = decode_prefix(&bytes).unwrap();
        assert_eq!(env, Env { schema: 1, body: 2 });
        assert_eq!(decode::<Vec<(String, u8)>>(rest).unwrap(), vec![("x".to_string(), 3)]);
    }

    #[test]
    fn a_compact_field_round_trips_inside_a_named_envelope() {
        #[derive(Serialize, Deserialize, Debug, PartialEq)]
        struct Grid {
            name: String,
            #[serde(with = "compact")]
            cells: Vec<(u8, f32)>,
        }
        let g = Grid { name: "g".into(), cells: vec![(1, 0.5), (2, 1.5)] };
        assert_eq!(decode::<Grid>(&encode(&g)).unwrap(), g);
    }
}
pub use serde_bytes as bytes;

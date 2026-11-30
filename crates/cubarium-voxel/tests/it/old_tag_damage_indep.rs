//! REVIEW-SIM-FIX-TESTS (fix 4): bytes behind an old positional tag (1..=28) are "another
//! version" only when they have an old world's shape; otherwise they are damage.
//!
//! Expectations come from the layouts the old encoders wrote, read with `git show`, not from
//! the new check:
//! - schemas 1..=22 (`cd8c1300d` .. `783676799` `snapshot.rs`): `postcard(Envelope { schema,
//!   world })`, and `World`'s first serialized field was `config: Config`, whose first four
//!   fields were `width, height, depth: u32` and `voxel_m: f64`;
//! - schemas 23..=28 (`f4f2c2fb9` .. `d912fd085`): `postcard(EnvelopeOut { schema, config:
//!   Vec<u8> /* savedoc::to_doc, CBOR */, world })`, and `World`'s `config` was
//!   `#[serde(skip)]`, so the first bytes after the document are the state's first field,
//!   `material: Vec<Material>`, not the config.
//! The shortest old world is a tag, three one-byte varints and an 8-byte f64: 12 bytes. So
//! every shorter file under an old tag is damage, whatever its bytes.

use cubarium_voxel::{Config, Material, SchemaMismatch, Topology, World, savedoc};

fn found(bytes: &[u8]) -> Option<u32> {
    World::load(bytes).err().and_then(|e| e.downcast_ref::<SchemaMismatch>().map(|m| m.found))
}

fn rng(seed: u64) -> impl FnMut() -> u8 {
    let mut s = seed;
    move || {
        s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (s >> 56) as u8
    }
}

/// Every file of 1 to 11 bytes behind an old tag is damage, never another version: random
/// fills, all-0x01, all-0x7f and fills that look like small varints followed by a plausible
/// f64 prefix. (11 bytes is one short of the smallest old world.)
#[test]
fn every_file_shorter_than_an_old_world_is_damage() {
    let mut r = rng(11);
    for t in 1u8..=28 {
        for len in 1usize..=11 {
            let mut fills: Vec<Vec<u8>> = vec![vec![0x01; len], vec![0x7f; len], vec![0x40; len]];
            // A shape cut short: three one-byte dimensions and as much of 0.25 as fits.
            let mut cut = vec![t, 4, 3, 2];
            cut.extend_from_slice(&0.25f64.to_le_bytes());
            cut.truncate(len);
            fills.push(cut);
            for _ in 0..24 {
                fills.push((0..len).map(|_| r()).collect());
            }
            for mut b in fills {
                b[0] = t;
                let err = World::load(&b).expect_err("no world is this short");
                assert!(err.downcast_ref::<SchemaMismatch>().is_none(), "{len} bytes {b:?} read as another version");
            }
        }
    }
    let err = World::load(b"\n").expect_err("a newline is no world");
    assert!(err.downcast_ref::<SchemaMismatch>().is_none(), "b\"\\n\" read as another version");
}

/// Schemas 1..=22: the config inline after the tag. Worlds of every width class a postcard
/// varint and a CBOR integer can take (one byte, two bytes, a low byte at or over 0x80) and
/// the voxel sizes the project used.
#[test]
fn inline_config_layouts_of_schemas_1_to_22_are_another_version() {
    for t in 1u32..=22 {
        for width in [1u32, 8, 64, 127, 128, 200, 256, 320, 384, 640, 1024, 70_000] {
            for voxel_m in [0.0625f64, 0.125, 0.25, 0.5, 2.0] {
                // Schema 1's eight config fields, then the world's arrays (one material per cell).
                let cells = (width * 3 * 2) as usize;
                let bytes = postcard::to_stdvec(&(t, (width, 3u32, 2u32, voxel_m, 1u64, 0.0f64, 0.0f64, 4u32), vec![Material::Air; cells]))
                    .unwrap();
                assert_eq!(found(&bytes), Some(t), "schema {t}, width {width}, voxel {voxel_m}");
            }
        }
    }
}

/// The prefix a schema 23..=28 encoder wrote for `config` and the given materials: the tag,
/// the CBOR config document as bytes, then the state's `material` vector (the rest of the
/// state, which the head check does not reach, as zeros).
fn doc_layout(t: u32, config: &Config, material: &[Material]) -> Vec<u8> {
    let doc = savedoc::to_doc(config);
    let mut bytes = postcard::to_stdvec(&(t, doc, material.to_vec())).unwrap();
    bytes.extend_from_slice(&[0u8; 64]);
    bytes
}

/// Schemas 23..=28 of a generated world: bedrock under every column (index order is y-major,
/// so the first cells are the floor row), the widths and sizes the project used, ring and
/// torus.
#[test]
fn doc_layouts_of_schemas_23_to_28_with_a_floor_are_another_version() {
    for t in 23u32..=28 {
        for width in [16u32, 64, 128, 200, 256, 320, 384, 400, 640] {
            for topology in [Topology::Ring, Topology::Torus] {
                let config = Config { width, height: 6, depth: 4, voxel_m: 0.125, topology, ..Config::default() };
                let cells = (width * 6 * 4) as usize;
                let plane = (width * 4) as usize;
                let material: Vec<Material> = (0..cells).map(|i| if i < plane { Material::Bedrock } else { Material::Air }).collect();
                assert_eq!(found(&doc_layout(t, &config, &material)), Some(t), "schema {t}, width {width}, {topology:?}");
            }
        }
    }
}

/// Schemas 23..=28 of a world whose first cells are air (`World::empty`, a blank map before
/// anything was set): still a real save of those schemas, so still another version, for any
/// width.
#[test]
fn doc_layouts_of_schemas_23_to_28_of_an_empty_world_are_another_version() {
    let mut damage = Vec::new();
    for t in 23u32..=28 {
        for width in [16u32, 64, 128, 256, 320, 384, 400, 448, 640] {
            let config = Config { width, height: 6, depth: 4, voxel_m: 0.125, ..Config::default() };
            let material: Vec<Material> = vec![Material::Air; (width * 6 * 4) as usize];
            if found(&doc_layout(t, &config, &material)) != Some(t) {
                damage.push((t, width));
            }
        }
    }
    assert!(damage.is_empty(), "real old saves of empty worlds read as damage (schema, width): {damage:?}");
}

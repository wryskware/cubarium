//! REVIEW-SIM-FIX: a damaged world file whose first byte happens to be an old schema tag
//! (1..=28) is damage, not "another version", when it lacks what every positional world of
//! those schemas held after its tag: the world's config, whose first fields were `width`,
//! `height`, `depth` (varints) and `voxel_m` (a positive finite f64), behind the config
//! document as a byte string from schema 23 on.

use crate::{SchemaMismatch, World};

fn mismatch(bytes: &[u8]) -> Option<u32> {
    World::load(bytes).err().and_then(|e| e.downcast_ref::<SchemaMismatch>().map(|m| m.found))
}

/// Bytes under an old tag too short or the wrong shape for an old world: a lone tag byte, a
/// newline, `\tcorrupt` (under the 12 bytes of a tag, three dimensions and a voxel size), and
/// a voxel size that is not a positive number. (Longer garbage can still happen to have the
/// shape: the rule tells damage only where no old save could look like it.)
#[test]
fn bytes_too_short_or_shapeless_for_an_old_world_are_damage() {
    let mut cases: Vec<Vec<u8>> = (1u8..=28).map(|t| vec![t]).collect();
    cases.push(b"\n".to_vec());
    cases.push(b"\tcorrupt".to_vec());
    cases.extend((1u8..=28).map(|t| vec![t, 4, 3, 2, 0, 0, 0, 0, 0, 0, 0xd0]));
    // An old tag, three dimensions (the first, 200, too long to be a config document's length
    // here) and a voxel size that is not a positive number.
    for bad in [0.0f64, -0.25, f64::NAN, f64::INFINITY] {
        let mut b = vec![5u8, 0xc8, 0x01, 3, 2];
        b.extend_from_slice(&bad.to_le_bytes());
        b.extend_from_slice(&[0; 8]);
        cases.push(b);
    }
    for b in cases {
        let err = World::load(&b).expect_err("not a world");
        assert!(err.downcast_ref::<SchemaMismatch>().is_none(), "{b:?} read as another version: {err:#}");
    }
}

/// What the old builds wrote still reads as another version: the schema-1 layout (tag, then
/// the world's config: width, height, depth, voxel_m, seed, rain, evaporation, substeps,
/// then the world's arrays), the schema-23 layout (tag, the config document as bytes, then
/// the world's state from `material` on: the config is `#[serde(skip)]` in the state from
/// schema 23, `f4f2c2fb9` world.rs; REVIEW-SIM-FIX4 replaced a fixture that put the config's
/// fields after the document, a layout no build wrote), and the schema-29 file in testdata
/// with its tag set to each of 23..=28.
#[test]
fn every_old_layout_still_reads_as_another_version() {
    // REVIEW-SIM-FIX4: each layout under the tags that wrote it (1..=22 inline, 23..=28 behind
    // the document); this test had asserted either layout under any tag.
    for t in 1u32..=22 {
        let one = postcard::to_stdvec(&(t, (4u32, 3u32, 2u32, 0.25f64, 1u64, 0.0f64, 0.0f64, 4u32), vec![0u8; 24])).unwrap();
        assert_eq!(mismatch(&one), Some(t), "schema-1 layout under tag {t}");
    }
    for t in 23u32..=28 {
        let config = crate::Config { width: 4, height: 3, depth: 2, ..crate::Config::default() };
        let doc = crate::savedoc::to_doc(&config);
        let blob = postcard::to_stdvec(&(t, doc, vec![crate::Material::Air; 24], vec![0.0f64; 24])).unwrap();
        assert_eq!(mismatch(&blob), Some(t), "schema-23 layout under tag {t}");
    }
    let real = crate::savefile::decompress(include_bytes!("testdata/world-schema29.voxel")).unwrap().into_owned();
    assert_eq!(real[0], 29, "fixture: a positional schema-29 world");
    for t in 23u8..=28 {
        let mut b = real.clone();
        b[0] = t;
        assert_eq!(mismatch(&b), Some(u32::from(t)), "the schema-29 file retagged {t}");
    }
}

//! SAVE-FORMAT-TESTS: the tolerance rules of the named state codec
//! (`cubarium_voxel::statecodec`) where a real saved struct cannot show them yet: a field
//! renamed with `#[serde(alias)]` and an enum variant renamed the same way, **nested** where
//! the real layers nest them (inside a list of records and inside a per-key map's entries),
//! read by a newer build from an older build's save, and the older build reading the newer
//! save back. Expectations are the stated rules (`statecodec` module note), worked by hand.

use cubarium_voxel::statecodec::{Key, decode, encode};
use serde::{Deserialize, Serialize};

/// The older build's key: two lineages.
struct OldKey;
impl Key for OldKey {
    const COUNT: usize = 2;
    fn key(i: usize) -> &'static str {
        ["grazer", "hunter"][i]
    }
}

/// The newer build's key: a lineage added in front, the old ones moved.
struct NewKey;
impl Key for NewKey {
    const COUNT: usize = 3;
    fn key(i: usize) -> &'static str {
        ["drifter", "hunter", "grazer"][i]
    }
}

cubarium_voxel::keyed_with! {
    by_old = Keyed<super::OldKey, Plain>;
    by_new = Keyed<super::NewKey, Plain>;
}

#[derive(Serialize, Deserialize, Debug, PartialEq, Clone, Copy, Default)]
enum OldMode {
    #[default]
    Rest,
    Walk {
        pace: f32,
    },
}

#[derive(Serialize, Deserialize, Debug, PartialEq, Clone, Copy, Default)]
enum NewMode {
    /// Added in front of the others.
    Swim,
    #[default]
    Rest,
    /// `Walk` renamed.
    #[serde(alias = "Walk")]
    Stride { pace: f32 },
}

#[derive(Serialize, Deserialize, Debug, PartialEq, Clone, Default)]
struct OldTally {
    kills: u32,
    old_meals: f64,
}

#[derive(Serialize, Deserialize, Debug, PartialEq, Clone, Default)]
struct NewTally {
    #[serde(alias = "old_meals")]
    meals: f64,
    kills: u32,
    #[serde(default)]
    naps: u16,
}

#[derive(Serialize, Deserialize, Debug, PartialEq, Clone)]
struct OldBody {
    id: u64,
    mode: OldMode,
}

#[derive(Serialize, Deserialize, Debug, PartialEq, Clone)]
struct NewBody {
    mode: NewMode,
    id: u64,
}

#[derive(Serialize, Deserialize, Debug, PartialEq)]
struct OldSave {
    bodies: Vec<OldBody>,
    #[serde(with = "by_old")]
    tally: [OldTally; 2],
}

#[derive(Serialize, Deserialize, Debug, PartialEq)]
struct NewSave {
    bodies: Vec<NewBody>,
    #[serde(with = "by_new")]
    tally: [NewTally; 3],
}

/// **Renames read through their aliases wherever the record sits**: an older save's bodies
/// (a variant since renamed, inside a list) and its per-lineage tallies (a field since renamed,
/// inside a per-key map whose key gained an entry in front) load into the newer build: each
/// value under its new name, each tally under its lineage by name, the new lineage and the
/// new field at their defaults. And the newer save, read by the older build, keeps what the
/// older build knows of the lineages it has (an unknown lineage and an unknown field ignored;
/// a renamed field is not readable backwards, so it is not checked).
#[test]
fn renamed_fields_and_variants_load_through_aliases_nested_in_lists_and_per_key_maps() {
    let old = OldSave {
        bodies: vec![OldBody { id: 4, mode: OldMode::Walk { pace: 0.5 } }, OldBody { id: 9, mode: OldMode::Rest }],
        tally: [OldTally { kills: 0, old_meals: 2.5 }, OldTally { kills: 3, old_meals: 0.25 }],
    };
    let new: NewSave = decode(&encode(&old)).expect("an older save loads");
    assert_eq!(new.bodies, vec![NewBody { id: 4, mode: NewMode::Stride { pace: 0.5 } }, NewBody { id: 9, mode: NewMode::Rest }]);
    assert_eq!(
        new.tally,
        [
            NewTally::default(),                         // drifter: not in the older save
            NewTally { meals: 0.25, kills: 3, naps: 0 }, // hunter
            NewTally { meals: 2.5, kills: 0, naps: 0 },  // grazer
        ]
    );

    let newer = NewSave {
        bodies: vec![NewBody { id: 1, mode: NewMode::Rest }],
        tally: [NewTally { meals: 9.0, kills: 9, naps: 9 }, NewTally { meals: 1.0, kills: 7, naps: 2 }, NewTally { meals: 3.0, kills: 5, naps: 1 }],
    };
    #[derive(Serialize, Deserialize, Debug, PartialEq, Default)]
    struct OldKills {
        kills: u32,
    }
    #[derive(Deserialize)]
    struct OldReader {
        bodies: Vec<OldBody>,
        #[serde(deserialize_with = "by_old::deserialize")]
        tally: [OldKills; 2],
    }
    let back: OldReader = decode(&encode(&newer)).expect("the older build reads a newer save");
    assert_eq!(back.bodies, vec![OldBody { id: 1, mode: OldMode::Rest }]);
    assert_eq!(back.tally, [OldKills { kills: 5 }, OldKills { kills: 7 }], "grazer then hunter, by name; drifter ignored");
}

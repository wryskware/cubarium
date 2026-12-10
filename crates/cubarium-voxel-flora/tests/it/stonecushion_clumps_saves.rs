//! **STONECUSHION-2, old saves** (Wrysk 2026-12-08: clumps, most spread by runners). A save
//! written before the change loads with the stonecushion's runner share at today's
//! default whether it held main's old 0 (all wind seed) or the trial branch's 0.5, while a
//! share the player set to anything else is kept; the founding-only knobs (founder colony
//! and spread) are not retired, so they load as saved.

use cubarium_voxel_flora::{Flora, FloraConfig, Species};
use serde::{Deserialize, Serialize};

const CUSHION: Species = Species::Stonecushion;

/// The plant layer's saved envelope, as `snapshot::encode` writes it.
#[derive(Serialize, Deserialize)]
struct Envelope {
    schema: u32,
    #[serde(with = "cubarium_voxel::statecodec::bytes")]
    config: Vec<u8>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    explicit_retired: Vec<String>,
    flora: Flora,
}

/// `flora` as a build from before the change saved it: no knob marked as deliberately set
/// to a retired value.
fn old_save(flora: &Flora) -> Vec<u8> {
    let bytes = cubarium_voxel_flora::snapshot::encode(flora);
    let mut env: Envelope = cubarium_voxel::statecodec::decode(&bytes).expect("fixture: the envelope reads");
    env.explicit_retired.clear();
    cubarium_voxel::statecodec::encode(&env)
}

fn load_with(clonal_share: f64, colony: u32, spread: f64) -> FloraConfig {
    let mut config = FloraConfig::default();
    let sc = config.species_mut(CUSHION);
    sc.clonal_share = clonal_share;
    sc.founder_colony = colony;
    sc.founder_spread = spread;
    let back = cubarium_voxel_flora::snapshot::decode(&old_save(&Flora::new(config))).expect("the old save loads");
    back.config().clone()
}

/// **Both past runner shares move to today's; any other stays.** Expected values are
/// today's default (compared, never pinned) for 0 and 0.5, the saved value for 0.3.
///
/// Catches: one of the two past defaults missing from the retired list; a retirement that
/// moves a value nobody had as a default.
#[test]
fn past_runner_shares_load_at_todays_and_a_set_one_is_kept() {
    let today = FloraConfig::default().species(CUSHION).clonal_share;
    for old in [0.0, 0.5] {
        assert_ne!(old, today, "fixture: {old} is not today's default, so the test can see it move");
        assert_eq!(load_with(old, 8, 0.0).species(CUSHION).clonal_share, today, "a save holding {old}");
    }
    let custom = 0.3;
    assert_ne!(custom, today, "fixture");
    assert_eq!(load_with(custom, 8, 0.0).species(CUSHION).clonal_share, custom, "a share the player set");
}

/// **The founding knobs load as saved.** A loaded world is past its founding, so main's
/// colony of 8 and no spread stay as they were (they are not retired), and so does a
/// trial save's colony of 1.
///
/// Catches: the founder colony or spread put on the retired list by mistake (a saved world's
/// recorded founding rewritten on load).
#[test]
fn founding_knobs_load_as_saved() {
    for (colony, spread) in [(8, 0.0), (1, 1.0)] {
        let sc = load_with(0.0, colony, spread);
        assert_eq!(sc.species(CUSHION).founder_colony, colony);
        assert_eq!(sc.species(CUSHION).founder_spread, spread);
    }
}

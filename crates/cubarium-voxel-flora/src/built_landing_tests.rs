//! MAT-BUILT-TESTS (independent pass on MAT-BUILT, colony P1): **no seed, spore or litter
//! lands on a column topped by a built cell** (`design/colony-p1-plan-2026-10-21.md` §2.6.1:
//! plants can't root on a wall or a door), by every dispersal mode, while the columns beside
//! it still take landings. The control is the same plan with rock where the walls are: there
//! the same draws do land on those column tops, so the test can see a refusal.
//!
//! In-crate because the landing draw (`seeds::landing`) is the crate's own; it is called
//! directly with explicit dispersal numbers, a few thousand keyed draws, no stepping.

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};

use crate::seeds::{Landing, landing};
use crate::{Dispersal, FloraConfig, Site, Species};

/// 9 × 9 soil plain (`y = 1..=2` over bedrock, wet), 0.25 m cells, with a one-cell cap of
/// `cap` on every column at `x = 3` and `x = 5` (`y = 3`): those columns' highest support face
/// is the cap's top, `y = 3`.
fn capped(cap: Material) -> World {
    let mut w = World::empty(VoxelConfig {
        width: 9,
        height: 8,
        depth: 9,
        voxel_m: 0.25,
        seed: 13,
        rain_m_per_s: 0.0,
        evaporation_m_per_s: 0.0,
        ..VoxelConfig::default()
    });
    let m = cubarium_voxel::Materials::DEFAULT;
    let pore = m.field_capacity(Material::Soil) * m.pore_capacity(Material::Soil) * w.config().voxel_volume();
    for z in 0..9 {
        for x in 0..9i64 {
            w.apply(WorldCommand::SetMaterial { x, y: 0, z, material: Material::Bedrock });
            for y in 1..=2 {
                w.apply(WorldCommand::AddWater { x, y, z, volume_m3: pore });
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
        for x in [3i64, 5] {
            w.apply(WorldCommand::SetMaterial { x, y: 3, z, material: cap });
        }
    }
    w
}

const HOME: Site = Site { x: 4, y: 2, z: 4 };

fn capped_site(s: Site) -> bool {
    (s.x == 3 || s.x == 5) && s.y == 3
}

/// For each of the five dispersal modes (a native species' numbers with an explicit short
/// reach, so most draws stay on the plain), 2,000 draws from a donor between the two capped
/// lines: with walls or doors as the caps, no draw banks on or loses litter onto a cap's top,
/// and some still land on the open columns; with rock caps the same modes do land on the caps'
/// tops. Catches: a landing path that reads `highest_support` without the built check (WALD,
/// wind, drop, spores, water each have their own), a spore rain's litter (`Lost`) put on a
/// wall top, and a built check so wide it refuses the natural columns.
#[test]
fn no_seed_spore_or_litter_lands_on_a_built_column_top() {
    let config = FloraConfig::default();
    let modes = [Dispersal::Drop, Dispersal::Wind, Dispersal::Spores, Dispersal::Water, Dispersal::Wald];
    let rock = capped(Material::Rock);
    let built: Vec<(Material, World)> = [Material::StoneWall, Material::Door].into_iter().map(|m| (m, capped(m))).collect();
    for mode in modes {
        let mut sc = config.species(Species::Bloomcrown).clone();
        sc.dispersal = mode;
        sc.hop = 2;
        sc.spore_tries = sc.spore_tries.max(4);
        sc.wald_mean_m = 0.5;
        sc.wald_shape_m = 1.0;
        let draws = |world: &World| -> (usize, usize) {
            let view = world.view();
            let (mut on_cap, mut elsewhere) = (0, 0);
            for tick in 0..2_000u64 {
                match landing(&view, &[], &config, &sc, HOME, 0.0, view.config.seed, tick) {
                    Landing::Bank(s) | Landing::Lost(s) if capped_site(s) => on_cap += 1,
                    Landing::Bank(s) if s != HOME => elsewhere += 1,
                    _ => {}
                }
            }
            (on_cap, elsewhere)
        };
        let (rock_cap, _) = draws(&rock);
        // A water seed lands only on a standing-water margin; this dry plain has none, so its
        // control sees no landing anywhere and only the refusal is checked for it.
        if mode != Dispersal::Water {
            assert!(rock_cap > 0, "{mode:?}: the rock control never landed on a cap's top: the test cannot see a refusal");
        }
        for (m, world) in &built {
            let (on_cap, elsewhere) = draws(world);
            assert_eq!(on_cap, 0, "{mode:?}: {on_cap} of 2000 draws landed on a {m:?} top");
            if mode != Dispersal::Water {
                assert!(elsewhere > 0, "{mode:?} beside {m:?} caps: nothing landed on the open columns either");
            }
        }
    }
}

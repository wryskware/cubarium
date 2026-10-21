//! **COLONY-T, law 14's trainer half** (`design/colony-plan-2026-10-18.md` §1, §10.14): the
//! trainer scores a colony as any body, `(E_end − E_start + E_given) / body_ref`, with `E` the
//! colony's body + brood + swarm pool (`cubarium_voxel_fauna::colony::energy`) and
//! `E_end = 0` at death. Laws only: no number is pinned.
//!
//! Wiring (C5 wires it; nothing is wired yet), at the end of `window.rs`:
//!
//! ```ignore
//! #[cfg(test)]
//! #[path = "colony_score_tests.rs"]
//! mod colony_score_tests;
//! ```
//!
//! Assumes C1-C2's `Founder::Colony`, `Fauna::introduce_colony`, `colony::ColonyStart`,
//! `colony::{energy, brood, swarm_pool}` and `FaunaConfig::colony` (see the header of
//! `cubarium-voxel-fauna/src/colony_tests.rs`).

use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_fauna::colony::{self, ColonyStart};
use cubarium_voxel_fauna::larva::LarvaHost;
use cubarium_voxel_fauna::{Fauna, FaunaConfig};
use cubarium_voxel_flora::{Command as FloraCommand, Flora, FloraConfig, Species};

use super::*;

/// A soil plain, a full-grown vaulttree, and a colony on it holding a swarm pool (so `E` has
/// more than its body in it).
fn colony_world() -> (Fauna, u64) {
    let mut w = World::empty(VoxelConfig {
        width: 40,
        height: 64,
        depth: 16,
        voxel_m: 0.25,
        seed: 7,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        ..VoxelConfig::default()
    });
    for z in 0..16 {
        for x in 0..40 {
            for y in 1..=2 {
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    let mut flora = Flora::new(FloraConfig::default());
    let wood = flora.config().species(Species::Vaulttree).wood_max;
    assert!(flora.apply(&w, FloraCommand::Seed { x: 20, z: 8, species: Species::Vaulttree, wood }));
    let stand = flora.view().stands.iter().find(|s| s.site.x == 20 && s.site.z == 8).expect("the stand").id;
    let mut fauna = Fauna::new(FaunaConfig::default());
    let t = fauna.config().colony;
    // fixture: a colony with a part-filled pool.
    let id = fauna
        .introduce_colony(&w, &flora, LarvaHost::Stand(stand), ColonyStart { workers: t.world_found_workers, pool_workers: 0.5 * t.found_workers })
        .expect("a colony on a crowned vaulttree");
    (fauna, id)
}

/// **The trainer's `E` for a colony is body + brood + swarm pool**, and a colony that dies in
/// the window scores `−E_start` (plus what it gave), as every body does.
#[test]
fn the_trainers_energy_for_a_colony_is_body_brood_and_pool_and_zero_at_death() {
    let (fauna, id) = colony_world();
    let a = *fauna.view().animal(id).expect("the colony");
    assert!(colony::swarm_pool(&a) > 0.0, "fixture: a pool");
    let e = colony::energy(&a);
    let want = a.body + colony::brood(&a) + colony::swarm_pool(&a);
    assert!((e - want).abs() <= 1e-12 * want, "colony::energy is body + brood + pool: {e} against {want}");
    assert!((body_energy(&a) - want).abs() <= 1e-12 * want, "the window's body_energy counts the pool and brood: {} against {want}", body_energy(&a));
    let body_reference = fauna.config().manifest(cubarium_voxel_fauna::Founder::Colony).body_reference;
    let mut meter = EnergyMeter::new(&a);
    meter.observe(&a);
    assert_eq!(meter.score(0.0, 0.0, body_reference).delta_normalized, 0.0, "no change, no score");
    meter.die();
    let s = meter.score(0.0, 0.0, body_reference);
    assert!((s.delta_normalized + want / body_reference).abs() <= 1e-12 * want / body_reference, "a death scores −E_start: {}", s.delta_normalized);
}

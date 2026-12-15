//! **FAUNA-GROW-2, independent: the cover's patched caches answer as a scan of the faces.**
//!
//! FAUNA-GROW-2 stopped throwing the wall-cell index ([`Cover::wall_covered_in_cell`]) away
//! on every face insertion and removal, and keeps the live flowers
//! ([`Cover::flowers_in_slots`]) as a patched slot set. Both must answer exactly what a scan
//! of [`Cover::iter`] (storage order) answers over the same state, after every kind of change
//! that moves a slot or a flower: faces grown and swap-removed (a vine cleared, a runner lost,
//! terrain pruned under faces), spurs opening, closing, drunk dry and set by hand.
//!
//! The oracle here is that scan, computed in the test from the face records themselves; the
//! caches are read (so built) before each change, so every later answer comes from the patch,
//! not a rebuild. The fixture is hand-built: a 24 × 10 soil plain, rock pillars across the ring
//! seam (`x = 22..=1`) and across the `x = 8` and `z = 8` cell edges, an overhang (undersides,
//! which the wall cells must leave out). No tuned number is asserted.

use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};

use crate::{Cover, Face, FaceDir, Flora, FloraConfig, Site, SpurPhase, VineId, WALL_CELL};

const W: u32 = 24;
const D: u32 = 10;
const H: u32 = 8;

fn rock(w: &mut World, xs: &[i64], ys: std::ops::RangeInclusive<u32>, zs: std::ops::RangeInclusive<u32>) {
    for &x in xs {
        for y in ys.clone() {
            for z in zs.clone() {
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Rock });
            }
        }
    }
}

fn world() -> World {
    let mut w = World::empty(VoxelConfig {
        width: W,
        height: H,
        depth: D,
        voxel_m: 0.25,
        seed: 41,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        soil_hold_deg: 0.0, ..VoxelConfig::default()
    });
    let pore = cubarium_voxel::Materials::DEFAULT.field_capacity(Material::Soil);
    let cap = w.config().materials.pore_capacity(Material::Soil) * w.config().voxel_volume();
    for z in 0..D {
        for x in 0..i64::from(W) {
            for y in 1..=2u32 {
                w.apply(WorldCommand::AddWater { x, y, z, volume_m3: pore * cap });
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    // Across the seam and the z = 8 cell edge.
    rock(&mut w, &[22, 23, 0, 1], 3..=5, 6..=9);
    // An overhang off it at x = 2 (undersides at y = 5).
    rock(&mut w, &[2], 5..=5, 6..=9);
    // Across the x = 8 cell edge.
    rock(&mut w, &[7, 8], 3..=4, 2..=3);
    w
}

/// Fast spur phases (a few ticks each, no rest) and every start paid, so flowers open and
/// close within the run; everything else the default.
fn config() -> FloraConfig {
    let mut c = FloraConfig::default();
    let vc = &mut c.latticevine;
    let dt = crate::DT;
    vc.bud_s = 2.0 * dt;
    vc.flower_s = 3.0 * dt;
    vc.fruit_s = 2.0 * dt;
    vc.spent_s = 2.0 * dt;
    vc.spur_share = 1.0;
    vc.spur_reserve_min = 0.0;
    c
}

/// Every (cx, cz) cell's wall faces from the cache vs a scan: same faces, once each.
fn assert_wall_cells_match(cover: &Cover, when: &str) {
    for cx in 0..=W.div_ceil(WALL_CELL) {
        for cz in 0..=D.div_ceil(WALL_CELL) {
            let mut got: Vec<Face> = cover.wall_covered_in_cell(cx, cz).map(|c| c.face).collect();
            got.sort_unstable();
            let mut want: Vec<Face> = cover
                .iter()
                .map(|c| c.face)
                .filter(|f| !f.dir.is_underside() && f.x / WALL_CELL == cx && f.z / WALL_CELL == cz)
                .collect();
            want.sort_unstable();
            assert_eq!(got, want, "{when}: wall cell ({cx}, {cz})");
        }
    }
}

/// The flowers' slots from the cache vs a scan in storage order (same slots, same order,
/// the record at each slot the one the scan reads).
fn assert_flowers_match(cover: &Cover, when: &str) {
    let got: Vec<(usize, Face)> = cover.flowers_in_slots().map(|(s, c)| (s, c.face)).collect();
    let want: Vec<(usize, Face)> = cover.iter().enumerate().filter(|(_, c)| c.in_flower()).map(|(s, c)| (s, c.face)).collect();
    assert_eq!(got, want, "{when}: flowers");
}

fn assert_caches(flora: &Flora, when: &str) {
    assert_wall_cells_match(&flora.cover, when);
    assert_flowers_match(&flora.cover, when);
}

/// Grow `vine` over every face it can reach near the pillars, one cover-adjacent face at a
/// time (each a slot insertion), checking the caches after each.
fn grow_all(flora: &mut Flora, world: &World, vine: VineId, budget: usize) -> usize {
    let mut added = 0;
    loop {
        let mut any = false;
        for x in 0..W {
            for y in 2..H {
                for z in 0..D {
                    for dir in FaceDir::ALL {
                        if added >= budget {
                            return added;
                        }
                        if flora.cover_face(world, vine, Face::new(x, y, z, dir), 1.0) {
                            added += 1;
                            any = true;
                            assert_caches(flora, &format!("grown face {added} of vine {vine}"));
                        }
                    }
                }
            }
        }
        if !any {
            return added;
        }
    }
}

/// **Wall cells and flowers stay equal to a scan through growth, spurs, eating, clearing
/// and terrain pruning**, at the seam, at the cell edges and with undersides present.
#[test]
fn wall_cells_and_flower_slots_answer_as_a_scan_through_every_slot_change() {
    let mut world = world();
    let mut flora = Flora::new(config());
    // Read both caches first, so every later answer comes from the patches.
    assert_caches(&flora, "empty");

    let seam = flora.paint_vine(&world, Site { x: 21, y: 2, z: 7 }, 1.0).expect("a vine at the seam pillar");
    assert_caches(&flora, "seam vine rooted");
    let edge = flora.paint_vine(&world, Site { x: 6, y: 2, z: 2 }, 1.0).expect("a vine at the x = 8 pillar");
    assert_caches(&flora, "edge vine rooted");
    let a = grow_all(&mut flora, &world, seam, 60);
    let b = grow_all(&mut flora, &world, edge, 30);
    assert!(a >= 20 && b >= 10, "fixture: both vines spread ({a}, {b})");
    let faces: Vec<Face> = flora.cover.iter().map(|c| c.face).collect();
    assert!(faces.iter().any(|f| f.x == 0) && faces.iter().any(|f| f.x == W - 1), "fixture: cover on both sides of the seam");
    assert!(faces.iter().any(|f| f.dir.is_underside()), "fixture: an underside is covered");
    assert!(faces.iter().any(|f| f.z / WALL_CELL == 1) && faces.iter().any(|f| f.z / WALL_CELL == 0 && f.x == 0), "fixture: both z cells");

    // Spurs set by hand: flowers anywhere in storage, one later drunk dry, one turned to fruit.
    let picks: Vec<Face> = faces.iter().copied().step_by(3).collect();
    for (k, &f) in picks.iter().enumerate() {
        assert!(flora.set_spur(f, SpurPhase::Flower, 0.01 * (k + 1) as f64));
        assert_caches(&flora, &format!("flower {k} set"));
    }
    assert!(flora.take_nectar(picks[0], 1.0).is_some(), "fixture: a flower drunk");
    assert_caches(&flora, "a flower drunk dry");
    assert!(flora.take_nectar(picks[1], 1e-6).is_some());
    assert_caches(&flora, "a flower sipped (still in flower)");
    assert!(flora.set_spur(picks[2], SpurPhase::Fruit, 0.02));
    assert_caches(&flora, "a flower turned to fruit");
    assert!(flora.take_fruit(picks[2], 1.0).is_some());
    assert_caches(&flora, "beads eaten");

    // The plants' own clock: flowers open and close; runners may be lost and faces contested.
    let mut opened = false;
    let mut closed = false;
    let mut before = flora.cover.iter().filter(|c| c.in_flower()).count();
    for t in 0..80 {
        flora.step(&mut world);
        assert_caches(&flora, &format!("plant tick {t}"));
        let now = flora.cover.iter().filter(|c| c.in_flower()).count();
        opened |= now > before;
        closed |= now < before;
        before = now;
    }
    assert!(opened && closed, "fixture: the grow step opened and closed flowers ({opened}, {closed})");

    // A vine cleared whole: many swap-removals, each moving the last slot.
    let n_before = flora.cover.face_count();
    assert_eq!(flora.clear_vines_at(Site { x: 6, y: 2, z: 2 }), 1);
    assert!(flora.cover.face_count() < n_before);
    assert_caches(&flora, "edge vine cleared");

    // Terrain pruned under faces at the seam (x = 0 and x = 23) and on the z cell edge.
    for (x, y, z) in [(0i64, 4u32, 8u32), (23, 4, 7), (0, 3, 6), (1, 5, 9)] {
        world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Air });
    }
    let n_before = flora.cover.face_count();
    flora.step(&mut world);
    assert!(flora.cover.face_count() < n_before, "fixture: faces pruned with their rock");
    assert_caches(&flora, "terrain pruned");
    // Growth back into what is left, after the prune.
    let _ = grow_all(&mut flora, &world, seam, 10);
    flora.step(&mut world);
    assert_caches(&flora, "regrown");
}

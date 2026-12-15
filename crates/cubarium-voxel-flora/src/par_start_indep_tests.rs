//! **PAR-START independent test pass.** The law: the world steps to the same saved bytes
//! at any worker count. Every expectation is the serial loops' own result
//! ([`crate::step::with_test_pieces`] with the serial reference on), never a number.
//!
//! - A wet world with a saturated zone, its plants' planned drink withdrawn the way the
//!   overlapped schedule does it (plan on the tick-start world, the world's water step,
//!   [`crate::DrinkPlan::withdraw_with`] on the schedule's thread count, the drink booked),
//!   at 1, 2 and 8 workers with every fan-out forced from one item: over a deep aquifer
//!   (every saturated draw paid whole: the split withdrawal), and over a drought that runs
//!   the aquifer short (the zone falls mid-batch: the serial withdrawal), with the ground
//!   cover as stands and as the field; and terrain edits that kill vines at their roots
//!   in the same prep (the stepping vines renumbered past the dead), take wall faces out
//!   from under the cover, and dig out stands' support.
//! - The sky cache merge against a stable sort, on random disjoint inputs.
//!
//! The serial reference shares PAR-START's own one-chunk code for the vines' prep (the
//! old loop is gone), so a fault in it that is the same at every thread count passes here.
//! The wet world's runs (all three, at 1 and 8 workers) were compared once by hand with
//! the same runs on the commit before PAR-START (0fcd2ba9a, its serial `withdraw`):
//! byte-equal after every tick (2026-12-02).

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, Materials, World};

use crate::step::with_test_pieces;
use crate::{Command, Face, FaceDir, Flora, FloraConfig, Site, Species, VineSeed};

const THREADS: [usize; 3] = [1, 2, 8];
/// Ticks per plant step: short, so a run holds many planned drinks.
const E: u32 = 4;
const TICKS: u32 = 12 * E;

/// How the aquifer is set once the water table has filled the zone.
#[derive(Clone, Copy, Debug)]
enum Aquifer {
    /// A store no batch can come near half of.
    Deep,
    /// This many cubic metres left in it, and the water table held still (its slow clock
    /// far off) so the zone stands until a withdrawal runs the store short.
    Drought(f64),
}

/// A 32 x 10 soil strip, rows 1..=3, wet except two dry rows, over a water table holding
/// rows 0..3 saturated; a rock wall along z = 5 (rows 4..=6) across the wrap in x with
/// latticevines rooted on both sides; turf, bloomcrowns and glowcaps among them; ground
/// cover as stands or in the field.
fn wet_world(aquifer: Aquifer, field: bool) -> (World, Flora) {
    let (w, d) = (32u32, 10u32);
    let (porosity, slow) = match aquifer {
        Aquifer::Deep => (1e4, 20),
        Aquifer::Drought(_) => (0.5, 1_000_000),
    };
    let config = VoxelConfig {
        width: w,
        height: 9,
        depth: d,
        voxel_m: 1.0,
        seed: 17,
        rain_m_per_s: 0.0,
        aquifer_porosity: porosity,
        initial_aquifer_head_m: 3.4,
        slow_water_every: slow,
        soil_hold_deg: 0.0, ..VoxelConfig::default()
    };
    let mut world = World::empty(config);
    let cap = Materials::DEFAULT.pore_capacity(Material::Soil) * world.config().voxel_volume();
    for z in 0..d {
        for x in 0..i64::from(w) {
            for y in 1..=3 {
                if z < 8 {
                    world.apply(WorldCommand::AddWater { x, y, z, volume_m3: 0.6 * cap });
                }
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    let wall: Vec<u32> = (24..w).chain(0..=7).collect();
    for &x in &wall {
        for y in 4..=6 {
            world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z: 5, material: Material::Rock });
        }
    }
    cubarium_voxel::water::water_table(&mut world, 1);
    let sat = world.view().soil().map_or(0, |s| s.sat_rows());
    assert!((2..=3).contains(&sat), "fixture: the zone holds soil rows under the top one (sat_rows {sat})");
    if let Aquifer::Drought(left) = aquifer {
        let now = world.view().aquifer_m3;
        world.apply(WorldCommand::ChargeAquifer { volume_m3: left - now });
    }

    let mut c = FloraConfig { step_every: E, plant_slices: 4, plant_slice_tile: 0, ..FloraConfig::default() }.drop_seeds_checked_each_tick();
    c.groundcover_field = field;
    {
        let s = c.species_mut(Species::Springturf);
        s.propagule_rate = 3.0;
        s.reserve_cap = 40.0;
    }
    {
        let v = &mut c.latticevine;
        v.contest_check_s = cubarium_voxel::DT;
        v.spread_check_s = cubarium_voxel::DT;
        v.sister_min_dist = 1;
    }
    let mut flora = Flora::new(c);
    let turf_wood = flora.config().species(Species::Springturf).wood_max;
    for x in (1..i64::from(w)).step_by(3) {
        for z in [1u32, 3, 7, 9] {
            flora.apply(&world, Command::Seed { x, z, species: Species::Springturf, wood: turf_wood });
        }
    }
    let pad_wood = flora.config().species(Species::Velvetpad).wood_max;
    for x in (2..i64::from(w)).step_by(5) {
        flora.apply(&world, Command::Seed { x, z: 2, species: Species::Bloomcrown, wood: 0.4 });
        flora.apply(&world, Command::Seed { x, z: 8, species: Species::Velvetpad, wood: pad_wood });
    }
    let cap_wood = flora.config().species(Species::Glowcap).wood_max;
    for x in (10..22).step_by(4) {
        flora.apply(&world, Command::Seed { x, z: 4, species: Species::Glowcap, wood: cap_wood });
    }
    let mut rooted = 0;
    for (k, &x) in wall.iter().enumerate().filter(|(k, _)| k % 2 == 0) {
        let reserve = if k % 4 == 0 { 6.0 } else { 0.05 };
        for (dir, root_z) in [(FaceDir::PosZ, 6u32), (FaceDir::NegZ, 4)] {
            let seed = VineSeed { root: Site { x, y: 3, z: root_z }, first: Face::new(x, 4, 5, dir), reserve, lineage: None };
            if let Some(id) = flora.seed_vine(&world, seed) {
                rooted += 1;
                flora.cover_face(&world, id, Face::new(x, 5, 5, dir), 0.5);
            }
        }
    }
    assert!(rooted >= 12, "fixture: {rooted} vines rooted on the wall");
    (world, flora)
}

/// Terrain edits at tick `t` (after its drink is settled), the same in every run: dig out
/// the soil under some vines' roots (several in one slice and in others), the rock under
/// some wall faces, and the soil under some stands.
fn edits(world: &mut World, t: u32) {
    let air = |world: &mut World, x: i64, y: u32, z: u32| world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Air });
    if t == 3 * E + 1 {
        for x in [24i64, 28, 0, 4] {
            air(world, x, 3, 6);
        }
        air(world, 26, 5, 5);
        air(world, 2, 4, 5);
        for x in [1i64, 7, 13] {
            air(world, x, 3, 1);
        }
    }
    if t == 7 * E + 2 {
        for x in [30i64, 2] {
            air(world, x, 3, 4);
        }
    }
}

/// What a run saw at its withdrawals: how many withdrew, how many drew on the aquifer with
/// the zone standing, how many lowered the zone, the most cells one batch held.
#[derive(Default, Debug)]
struct Seen {
    withdrawals: u32,
    aquifer_paid: u32,
    zone_fell: u32,
    first_draw: f64,
    entries: usize,
}

/// The overlapped schedule's order, `ticks` ticks: the plant step planned on the tick-start
/// world, the world's water step, the plan withdrawn on `threads`, the drink booked. The
/// layer's and the world's saved bytes after each tick.
fn run((mut world, mut flora): (World, Flora), threads: usize, serial: bool) -> (Vec<(Vec<u8>, Vec<u8>)>, Seen, Flora) {
    let mut after = Vec::new();
    let mut seen = Seen::default();
    with_test_pieces(serial, 1, || {
        for t in 0..TICKS {
            if let Some(mut step) = flora.begin_planned_clocked(&world, threads) {
                flora.read_planned(&mut step, &world, threads);
                flora.plan_drink(&mut step, &world, threads);
                flora.finish_planned(step, &world, threads);
            }
            world.step();
            if let Some(mut plan) = flora.take_drink_plan() {
                let (a0, z0) = (world.view().aquifer_m3, world.view().soil().map_or(0, |s| s.sat_rows()));
                plan.withdraw_with(&mut world, threads);
                let (a1, z1) = (world.view().aquifer_m3, world.view().soil().map_or(0, |s| s.sat_rows()));
                seen.withdrawals += 1;
                seen.entries = seen.entries.max(plan.withdrawn_counts().0);
                if z1 < z0 {
                    seen.zone_fell += 1;
                } else if a1 < a0 {
                    seen.aquifer_paid += 1;
                    if seen.first_draw == 0.0 {
                        seen.first_draw = a0 - a1;
                    }
                }
                flora.finish_drink(plan);
            }
            edits(&mut world, t);
            after.push((crate::snapshot::encode(&flora), cubarium_voxel::snapshot::encode(&world)));
        }
    });
    (after, seen, flora)
}

fn same_bytes(label: &str, make: impl Fn() -> (World, Flora)) -> Seen {
    let (want, seen, reference) = run(make(), 1, true);
    let l = &reference.ledger;
    assert!(seen.withdrawals >= 8, "{label}: fixture: {} withdrawals", seen.withdrawals);
    assert!(seen.entries >= 16, "{label}: fixture: the largest batch held {} cells", seen.entries);
    assert!(l.vine_deaths > 0, "{label}: fixture: no vine died at its root");
    assert!(l.vine_faces_lost > 0, "{label}: fixture: no face was lost");
    assert!(l.removed_organic_out > 0.0, "{label}: fixture: nothing was removed by the edits");
    for threads in THREADS {
        let (got, ..) = run(make(), threads, false);
        assert_eq!(got.len(), want.len());
        for (t, (a, b)) in want.iter().zip(&got).enumerate() {
            assert!(a.0 == b.0, "{label}, {threads} threads: the plants differ from the serial loops' after tick {}", t + 1);
            assert!(a.1 == b.1, "{label}, {threads} threads: the world differs from the serial loops' after tick {}", t + 1);
        }
    }
    seen
}

/// **Over a deep aquifer, the split withdrawal of a wet world's planned drink is the serial
/// one**, with the ground cover as stands and in the field: the saturated rows' draws come
/// from the aquifer while the zone stands, every tick's saved bytes equal at 1, 2 and 8
/// workers.
#[test]
fn a_wet_world_over_a_deep_aquifer_steps_the_same_at_any_worker_count() {
    for field in [false, true] {
        let label = format!("deep aquifer, field {field}");
        let seen = same_bytes(&label, || wet_world(Aquifer::Deep, field));
        assert!(seen.aquifer_paid > 0, "{label}: fixture: no withdrawal drew on the aquifer: {seen:?}");
        assert_eq!(seen.zone_fell, 0, "{label}: fixture: the deep aquifer ran short");
    }
}

/// **A drought that runs the aquifer short mid-run steps the same at any worker count**:
/// the store is left at one and a half times the first saturated draw, so a batch draws on it, then one comes
/// up short and lower the zone for their later entries.
#[test]
fn a_drought_draining_the_aquifer_steps_the_same_at_any_worker_count() {
    let (_, deep, _) = run(wet_world(Aquifer::Deep, false), 1, true);
    assert!(deep.first_draw > 0.0, "fixture: the deep world's first saturated draw");
    let seen = same_bytes("drought", || wet_world(Aquifer::Drought(1.5 * deep.first_draw), false));
    assert!(seen.zone_fell > 0, "fixture: no withdrawal ran the aquifer short: {seen:?}");
    assert!(seen.aquifer_paid > 0, "fixture: no withdrawal drew on the aquifer before it ran short: {seen:?}");
}

/// **Merging fresh sites into the sky cache is the stable sort of the two**, on random
/// disjoint inputs: an empty cache or fresh list, every fresh site before or after the
/// cache, runs of fresh sites between two cached ones, and duplicates within the fresh list.
#[test]
fn merging_into_the_sky_cache_is_the_stable_sort_on_random_inputs() {
    let mut s = 0x2545_F491_4F6C_DD1Du64;
    let mut next = move || {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        s
    };
    let site = |k: u64| Site { x: (k % 7) as u32, y: (k / 7 % 5) as u32, z: (k / 35) as u32 };
    for case in 0..300u32 {
        // Keys 0..140, each to the cache, the fresh list (sometimes twice) or neither.
        let (mut cache, mut fresh) = (Vec::new(), Vec::new());
        let (lo, hi) = match case % 5 {
            0 => (0, 70),
            1 => (70, 140),
            _ => (0, 140),
        };
        for k in 0..140u64 {
            let r = next() % 10;
            let in_fresh_range = (lo..hi).contains(&k);
            if case % 7 == 0 {
                // An empty cache.
                if r < 3 {
                    fresh.push((site(k), next() as f64));
                }
            } else if r < 3 && in_fresh_range {
                fresh.push((site(k), next() as f64));
                if r == 0 {
                    fresh.push((site(k), next() as f64));
                }
            } else if r < 7 && !(case % 5 < 2 && in_fresh_range) {
                cache.push((site(k), next() as f64));
            }
        }
        if case % 11 == 0 {
            fresh.clear();
        }
        cache.sort_by_key(|e| e.0);
        fresh.sort_by_key(|e| e.0);
        let mut want = cache.clone();
        want.extend(fresh.iter().copied());
        want.sort_by_key(|e| e.0);
        let mut got = cache.clone();
        crate::step::merge_sky(&mut got, &fresh);
        assert!(
            got.len() == want.len() && got.iter().zip(&want).all(|(a, b)| a.0 == b.0 && a.1.to_bits() == b.1.to_bits()),
            "case {case}: cache {} fresh {}",
            cache.len(),
            fresh.len()
        );
    }
}

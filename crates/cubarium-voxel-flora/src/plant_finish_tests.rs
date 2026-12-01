//! **PLANT-FINISH: the finish's plans made beside the animals' reads step as the finish
//! making them in place.**
//!
//! The overlapped tick computes three plans in [`Flora::read_planned`]
//! (`PlantStep::plan_ahead`): the drink's split, feed's wants and the film's reads of the
//! world, and applies each where it was computed before. The oracle is the same step with
//! the plans left to their old places (`with_late_plans(true)`), on one thread: the layer's
//! saved bytes, the world's and the ledger after every tick. Nothing here pins a number.

use cubarium_voxel::{Command as WorldCommand, Material, World};

use crate::plant_threads_worlds::{Snap, big_world, lay_litter, snap, tick, wall_vines, wet_ground};
use crate::step::{early_applied, with_late_plans};
use crate::{Command, Deposit, DepositKind, Flora, FloraConfig, Site, Species};

const THREADS: [usize; 3] = [1, 2, 8];
/// The plant clock of the finish world, in ticks.
const E: u32 = 40;

/// The pond: a pit one voxel deep in the soil (`y = 2` dug out, its floor the soil at
/// `y = 1`), full of standing water.
fn in_pond(x: u32, z: u32) -> bool {
    (18..=25).contains(&x) && (2..=5).contains(&z)
}

/// **Every planned piece busy**: the slices world's wall of vines (their wants beyond what
/// the soil gives, so the split's shares decide each credit), litter on every support face,
/// turf and glowcaps (fungi: feed's wants), and a rimmed pond of film on its floor with
/// litter under it and glowcaps on its shore, the soil round it wet enough for land film
/// (the film's spread reads its neighbours' faces: the shore's band is set wide and its
/// floor low, so the film spreads onto the shore). `E = 40`, `slices` slices.
fn finish_world(slices: u32) -> (World, Flora) {
    let (w, d, wall) = (32u32, 16u32, 8u32);
    let mut world = wet_ground(w, 10, d, 0.6, |_, y, z| z == wall && (3..=7).contains(&y));
    let cell = world.config().voxel_volume();
    for z in 0..d {
        for x in 0..w {
            if in_pond(x, z) {
                world.apply(WorldCommand::SetMaterial { x: i64::from(x), y: 2, z, material: Material::Air });
                world.apply(WorldCommand::AddWater { x: i64::from(x), y: 2, z, volume_m3: cell });
            }
        }
    }
    let mut c = FloraConfig { step_every: E, plant_slices: slices, plant_slice_tile: 0, ..FloraConfig::default() };
    c.film_shore_band_m = 1.5;
    c.film_shore_moisture_min = 0.3;
    {
        let v = &mut c.latticevine;
        v.transpiration_m3_per_s = 2.0;
        v.contest_check_s = cubarium_voxel::DT;
        v.spread_check_s = cubarium_voxel::DT;
        v.sister_min_dist = 1;
        v.wood_upkeep = 2e-2;
        v.leaf_upkeep = 1e-2;
    }
    for sp in [Species::Springturf, Species::Glowcap] {
        let s = c.species_mut(sp);
        s.propagule_rate = 3.0;
        s.reserve_cap = 40.0;
    }
    let mut flora = Flora::new(c);
    lay_litter(&mut flora, &world);
    wall_vines(&mut flora, &world, wall, 3, 2, 3);
    let turf = flora.config().species(Species::Springturf).wood_max;
    let cap = flora.config().species(Species::Glowcap).wood_max;
    for x in (1..i64::from(w)).step_by(4) {
        flora.apply(&world, Command::Seed { x, z: 12, species: Species::Springturf, wood: turf });
        flora.apply(&world, Command::Seed { x: x + 1, z: 13, species: Species::Glowcap, wood: cap });
    }
    for x in (17..=26).step_by(3) {
        flora.apply(&world, Command::Seed { x, z: 0, species: Species::Glowcap, wood: cap });
        flora.apply(&world, Command::Seed { x, z: 7, species: Species::Glowcap, wood: cap });
    }
    let filmed = flora.seed_film(&world);
    assert!(filmed >= 16, "fixture: film seeded on {filmed} faces");
    (world, flora)
}

/// What a run may do between ticks, after the tick of that number (1-based).
#[derive(Clone, Copy)]
enum Between {
    /// Save the layer and the world and step on from what was loaded.
    SaveLoad(u32),
    /// Step on from a clone of the layer.
    Clone(u32),
    /// Dig out the soil face under turf and glowcaps, and a stretch of the pond's floor.
    Dig(u32),
}

/// The dig's cells: under turf and glowcaps, and under the pond's floor.
const DUG: [(u32, u32, u32); 6] = [(1, 2, 12), (2, 2, 13), (6, 2, 13), (13, 2, 12), (19, 1, 3), (20, 1, 3)];

fn between(at: u32, events: &[Between], flora: &mut Flora, world: &mut World) {
    for &e in events {
        match e {
            Between::SaveLoad(t) if t == at => {
                *flora = crate::snapshot::decode(&crate::snapshot::encode(flora)).expect("the layer loads");
                *world = cubarium_voxel::snapshot::decode(&cubarium_voxel::snapshot::encode(world)).expect("the world loads");
            }
            Between::Clone(t) if t == at => *flora = flora.clone(),
            Between::Dig(t) if t == at => {
                for (x, y, z) in DUG {
                    world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Air });
                }
            }
            _ => {}
        }
    }
}

/// `ticks` ticks of a world on `threads`, chained or overlapped, the plans early or late,
/// with `events` between ticks: the snap after each tick, the layer at the end, and how many
/// early plans of each kind were applied.
fn run(start: &(World, Flora), planned: bool, late: bool, threads: usize, ticks: u32, events: &[Between]) -> (Vec<Snap>, Flora, [u32; 3]) {
    let (mut world, mut flora) = (start.0.clone(), start.1.clone());
    let before = early_applied();
    let mut after = Vec::new();
    with_late_plans(late, || {
        for t in 1..=ticks {
            tick(&mut flora, &mut world, planned, threads);
            after.push(snap(&flora, &world));
            between(t, events, &mut flora, &mut world);
        }
    });
    let now = early_applied();
    (after, flora, [now[0] - before[0], now[1] - before[1], now[2] - before[2]])
}

fn assert_same(label: &str, want: &[Snap], got: &[Snap]) {
    assert_eq!(want.len(), got.len(), "{label}: tick count");
    for (t, (a, b)) in want.iter().zip(got).enumerate() {
        assert!(a.0 == b.0, "{label}: the plants differ from the late plans' after tick {}", t + 1);
        assert!(a.1 == b.1, "{label}: the world differs from the late plans' after tick {}", t + 1);
        assert!(a.2 == b.2, "{label}: the ledger differs from the late plans' after tick {}", t + 1);
    }
}

/// The ground sites holding film.
fn film_sites(flora: &Flora) -> usize {
    flora.ground.iter().filter(|g| g.film > 0.0).count()
}

/// **The early plans step as the late ones**: the finish world, in 40, 4 and 1 slices, two
/// clocks, overlapped and chained, at 1, 2 and 8 threads, against the late plans on one
/// thread; the overlapped runs apply every kind of early plan.
#[test]
fn the_finish_world_steps_the_same_with_its_plans_made_beside_the_reads() {
    for slices in [40, 4, 1] {
        let start = finish_world(slices);
        let films0 = film_sites(&start.1);
        for planned in [true, false] {
            let label = format!("{slices} slices, {}", if planned { "overlapped" } else { "chained" });
            let (want, reference, _) = run(&start, planned, true, 1, 2 * E, &[]);
            let l = &reference.ledger;
            assert!(l.substrate_uptake[Species::Glowcap.index()] > 0.0, "{label}: fixture: no fungus fed");
            assert!(l.film_produced > 0.0, "{label}: fixture: no film grew");
            assert!(film_sites(&reference) > films0, "{label}: fixture: the film spread nowhere");
            assert!(l.transpired_m3 > 0.0, "{label}: fixture: nothing drank");
            assert!(l.establishments > 0, "{label}: fixture: no birth");
            for threads in THREADS {
                let (got, _, applied) = run(&start, planned, false, threads, 2 * E, &[]);
                if planned {
                    assert!(applied.iter().all(|&n| n > 0), "{label}, {threads} threads: early plans applied {applied:?}");
                } else {
                    assert_eq!(applied, [0; 3], "{label}: the chained tick plans nothing early");
                }
                assert_same(&format!("{label}, {threads} threads"), &want, &got);
            }
        }
    }
}

/// **A save and load, a clone and a dig mid-clock** between ticks: the plans live inside one
/// tick, so stepping on from each with early plans is stepping on with late ones.
#[test]
fn a_save_a_clone_and_a_dig_mid_clock_step_on_the_same_with_early_plans() {
    let events = [Between::Dig(E + 3), Between::SaveLoad(E + 11), Between::Clone(E + 17)];
    for slices in [40, 4] {
        let start = finish_world(slices);
        let label = format!("{slices} slices");
        let (want, reference, _) = run(&start, true, true, 1, 2 * E + 10, &events);
        let stood = |f: &Flora| f.stands.iter().filter(|s| DUG.iter().any(|&(x, y, z)| s.site == Site { x, y, z })).count();
        assert!(stood(&start.1) > 0 && stood(&reference) == 0, "{label}: fixture: the dig took no stand's face");
        for threads in THREADS {
            let (got, _, applied) = run(&start, true, false, threads, 2 * E + 10, &events);
            assert!(applied.iter().all(|&n| n > 0), "{label}, {threads} threads: early plans applied {applied:?}");
            assert_same(&format!("{label}, {threads} threads"), &want, &got);
        }
    }
}

/// **The drink's split under its book**: the big world's vines want fifty times what the
/// soil holds, so every credit is a share; the book that runs between the split and the
/// rest (the vines' drink, the field's water) is what the split's vine names point at.
#[test]
fn the_drink_split_ahead_of_its_book_credits_every_vine_as_in_place() {
    let start = big_world();
    let (want, reference, _) = run(&start, true, true, 1, 12, &[]);
    assert!(reference.ledger.transpired_m3 > 0.0, "fixture: nothing drank");
    for threads in THREADS {
        let (got, _, applied) = run(&start, true, false, threads, 12, &[]);
        assert!(applied[0] > 0, "{threads} threads: no split was made ahead");
        assert_same(&format!("big world, {threads} threads"), &want, &got);
    }
}

/// **Feed's wants under the defences' decay**: every stand browsed to a defence before each
/// tick, so the decay that runs between feed's plan and its apply writes the very stand
/// records the plan read (their `defence`, which it does not read).
#[test]
fn feed_planned_before_the_defences_decay_takes_what_it_takes_in_place() {
    let (world, mut flora) = finish_world(4);
    {
        let s = flora.config.species_mut(Species::Glowcap);
        s.defence_half_life_s = 0.5;
    }
    let start = (world, flora);
    let browsed = |late: bool, threads: usize| {
        let (mut world, mut flora) = (start.0.clone(), start.1.clone());
        let before = early_applied();
        let mut out = Vec::new();
        let mut decayed = false;
        with_late_plans(late, || {
            for _ in 0..2 * E {
                for s in &mut flora.stands {
                    s.defence = 1.0;
                }
                tick(&mut flora, &mut world, true, threads);
                decayed |= flora.stands.iter().any(|s| s.species == Species::Glowcap && s.defence < 1.0);
                out.push(snap(&flora, &world));
            }
        });
        (out, flora, decayed, early_applied()[1] - before[1])
    };
    let (want, reference, decayed, _) = browsed(true, 1);
    assert!(decayed, "fixture: no glowcap's defence decayed");
    assert!(reference.ledger.substrate_uptake[Species::Glowcap.index()] > 0.0, "fixture: no fungus fed");
    for threads in THREADS {
        let (got, _, _, fed) = browsed(false, threads);
        assert!(fed > 0, "{threads} threads: no feed was planned ahead");
        assert_same(&format!("browsed, {threads} threads"), &want, &got);
    }
}

/// **The film's reads under feed, growth and decomposition**: litter on the pond's floor
/// and fungi on its shore, so what runs between the film's reads and its step moves the
/// ground of the film's own sites; the reads are of the world only.
#[test]
fn the_film_read_ahead_steps_as_in_place_over_a_floor_that_decomposes() {
    let start = finish_world(1);
    let floor = |f: &Flora| -> f64 {
        f.ground.iter().filter(|g| g.film > 0.0).map(|g| g.litter + g.mineral).sum()
    };
    let (want, reference, _) = run(&start, true, true, 1, 2 * E, &[]);
    assert!(start.1.ground.iter().any(|g| g.film > 0.0 && g.litter > 0.0), "fixture: no litter under the film");
    assert!(floor(&reference) != floor(&start.1), "fixture: the film's floor never moved");
    for threads in THREADS {
        let (got, _, applied) = run(&start, true, false, threads, 2 * E, &[]);
        assert!(applied[2] > 0, "{threads} threads: no film read was made ahead");
        assert_same(&format!("pond, {threads} threads"), &want, &got);
    }
}

/// **The contract is load-bearing** (a control, not the schedule): a write to the ground a
/// fungus's plan read, made between the reads and the finish, as no part of the tick may,
/// gives early plans another result than late ones. The tick's own writers between the two
/// (the drink's book, the colony boundary and the animals' reads, which read the layer)
/// write none of what the plans read.
#[test]
fn a_write_between_the_reads_and_the_finish_is_seen_by_late_plans_only() {
    let start = finish_world(1);
    // The litter beside the shore glowcaps at (17, 2, 0) and (20, 2, 0).
    let sites: Vec<Site> = start.1.ground.iter().map(|g| g.site).filter(|s| s.z <= 1 && (16..=21).contains(&s.x)).collect();
    assert!(!sites.is_empty(), "fixture: ground beside the shore fungi");
    let stepped = |late: bool| {
        let (world, mut flora) = (start.0.clone(), start.1.clone());
        with_late_plans(late, || {
            let mut step = flora.begin_planned_clocked(&world, 1).expect("tick zero is a plant step");
            flora.read_planned(&mut step, &world, 1);
            for &s in &sites {
                assert!(flora.deposit(s, Deposit { kind: DepositKind::Litter, organic: 50.0, mineral: 0.5, energy: 200.0 }));
            }
            flora.plan_drink(&mut step, &world, 1);
            flora.finish_planned(step, &world, 1);
        });
        crate::snapshot::encode(&flora)
    };
    assert!(stepped(true) != stepped(false), "the write between was not read by the late plan, or the plan read nothing of it");
}

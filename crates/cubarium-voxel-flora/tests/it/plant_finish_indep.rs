//! PLANT-FINISH-TESTS: the independent tests of PLANT-FINISH (the finish's plans made in
//! `Flora::read_planned`, beside the animals' reads).
//!
//! The law: for the same world and inputs every result is what main computes. Main's order
//! for the overlapped tick is the plant step's parts run one after the other with each plan
//! made where it is applied: that is `Flora::step_planned_clocked` (one call: prep, the
//! reads, the drink's close and the finish, the plans made in place; it never calls
//! `read_planned`, so the early plans never run in it). The tests drive the same world in
//! the two orders, through the public API only (no test switch, the production build of the
//! layer), and compare the layer's saved bytes, the world's and the ledger after every tick.
//!
//! The in-between writers of the real tick (crates/cubarium-voxel-sim/src/lib.rs,
//! `BioStage`): the drink's book (`plan_drink`), the animals' reads and the colony
//! boundary (through `&Flora`), the defences' decay (inside the finish). Around them, and
//! also driven here, are the writers that sit outside the plan-to-apply window: what the
//! water leg takes from a planned cell before the settle (a shortfall), the animals' act
//! (browse, film grazing) after the finish, and between ticks the Map Editor's digs, floods
//! and removals, a save and load, and a clone. A tick that falls back to the chained
//! schedule sits between overlapped ones, so a plan left over from an overlapped tick would
//! show there.

use std::hash::{Hash, Hasher};

use cubarium_voxel::{CellEdit, Command as WorldCommand, Config as VoxelConfig, Material, Materials, World};
use cubarium_voxel_flora::{Command, Deposit, DepositKind, Face, FaceDir, Flora, FloraConfig, Site, Species, VineSeed};

/// The plant clock, in ticks.
const E: u32 = 8;
const W: u32 = 24;
const D: u32 = 12;
const H: u32 = 10;
/// The rock wall along x the vines climb.
const WALL: u32 = 6;
/// The ticks each run steps: ten clocks and a bit.
const TICKS: u32 = 10 * E + 5;

/// Whether column `(x, z)` is one of the two ponds, one on each z end of the world (the
/// film's spread there reads past the z seam).
fn pond(x: u32, z: u32) -> bool {
    (12..=15).contains(&x) && (z == 0 || z == D - 1)
}

/// Soil at `y = 1, 2` under every column, its pores 0.6 full, no rain; a rock wall at
/// `z = WALL`, `y = 3..=6`; the ponds dug to `y = 1` and filled.
fn ground() -> World {
    let config = VoxelConfig { width: W, height: H, depth: D, voxel_m: 1.0, seed: 41, rain_m_per_s: 0.0, soil_hold_deg: 0.0, ..VoxelConfig::default() };
    let mut world = World::empty(config);
    let cell = world.config().voxel_volume();
    let cap = Materials::DEFAULT.pore_capacity(Material::Soil) * cell;
    let mut edits = Vec::new();
    for z in 0..D {
        for x in 0..i64::from(W) {
            for y in 1..=2 {
                world.apply(WorldCommand::AddWater { x, y, z, volume_m3: 0.6 * cap });
                edits.push(CellEdit { x, y, z, material: Material::Soil });
            }
        }
    }
    for x in 0..i64::from(W) {
        for y in 3..=6 {
            edits.push(CellEdit { x, y, z: WALL, material: Material::Rock });
        }
    }
    world.apply_batch(&edits);
    for z in 0..D {
        for x in 0..W {
            if pond(x, z) {
                world.apply(WorldCommand::SetMaterial { x: i64::from(x), y: 2, z, material: Material::Air });
                world.apply(WorldCommand::AddWater { x: i64::from(x), y: 2, z, volume_m3: cell });
            }
        }
    }
    world
}

/// Every planned piece busy: vines on both sides of the wall drinking far beyond the soil
/// (the split's shares decide each credit) from the same cells as turf (in the ground-cover
/// field when `field`, else stands) and glowcaps at the wall's foot; litter on every
/// support face (feed's pools); glowcaps on both ponds' shores; film on the ponds' floors
/// with a shore band wide enough for it to spread onto land. Explicit settings only.
fn layer(slices: u32, field: bool) -> (World, Flora) {
    let world = ground();
    let mut c = FloraConfig { step_every: E, plant_slices: slices, plant_slice_tile: 0, groundcover_field: field, ..FloraConfig::default() };
    c.film_shore_band_m = 1.5;
    c.film_shore_moisture_min = 0.3;
    {
        let v = &mut c.latticevine;
        v.transpiration_m3_per_s = 2.0;
        v.contest_check_s = cubarium_voxel::DT;
        v.spread_check_s = cubarium_voxel::DT;
        v.sister_min_dist = 1;
    }
    for sp in [Species::Springturf, Species::Glowcap] {
        let s = c.species_mut(sp);
        s.propagule_rate = 3.0;
        s.reserve_cap = 40.0;
    }
    let mut flora = Flora::new(c);
    let view = world.view();
    for z in 0..D {
        for x in 0..W {
            for y in 1..H - 1 {
                if view.is_support(i64::from(x), y, z) {
                    // Litter a few orders of magnitude apart by site.
                    let organic = 10f64.powi(((x * 7 + z * 3 + y) % 7) as i32 - 3);
                    flora.deposit(Site { x, y, z }, Deposit { kind: DepositKind::Litter, organic, mineral: 0.01 * organic, energy: 4.0 * organic });
                }
            }
        }
    }
    let mut vines = 0;
    for x in (0..W).step_by(3) {
        for (dir, root_z) in [(FaceDir::PosZ, WALL + 1), (FaceDir::NegZ, WALL - 1)] {
            let seed = VineSeed { root: Site { x, y: 2, z: root_z }, first: Face::new(x, 3, WALL, dir), reserve: if x % 2 == 0 { 3.0 } else { 0.02 }, lineage: None };
            let id = flora.seed_vine(&world, seed).expect("fixture: a vine roots at the wall's foot");
            vines += 1;
            assert!(flora.cover_face(&world, id, Face::new(x, 4, WALL, dir), 0.4), "fixture: a second face");
        }
    }
    assert!(vines >= 16, "fixture: {vines} vines");
    let turf = flora.config().species(Species::Springturf).wood_max;
    let cap = flora.config().species(Species::Glowcap).wood_max;
    for x in (1..i64::from(W)).step_by(3) {
        // Beside the vines' roots: one cell, three drinkers.
        flora.apply(&world, Command::Seed { x, z: WALL + 1, species: Species::Springturf, wood: turf });
        flora.apply(&world, Command::Seed { x: x + 1, z: WALL - 1, species: Species::Glowcap, wood: cap });
        flora.apply(&world, Command::Seed { x, z: 3, species: Species::Springturf, wood: turf });
    }
    for x in (11..=16).step_by(2) {
        flora.apply(&world, Command::Seed { x, z: 1, species: Species::Glowcap, wood: cap });
        flora.apply(&world, Command::Seed { x, z: D - 2, species: Species::Glowcap, wood: cap });
    }
    let filmed = flora.seed_film(&world);
    assert!(filmed >= 8, "fixture: film seeded on {filmed} faces");
    (world, flora)
}

/// Which way a tick's plant step runs.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Order {
    /// The overlapped tick in the app's parts (`begin_planned_clocked`, `read_planned`,
    /// `plan_drink`, `finish_planned`): the plans made early.
    Parts,
    /// The overlapped tick in one call (`step_planned_clocked`): main's order.
    Whole,
}

/// What a run does around its ticks. Every run of one comparison does the same.
#[derive(Clone, Copy)]
struct Script {
    /// Every `n`-th tick (by `t % n == n - 1`) runs the chained schedule instead.
    chained_every: Option<u32>,
    /// The water leg takes the drink's cells dry before the settle on every tick.
    drain: bool,
    /// The animals' act after the finish: a browse of every stand's foliage on two
    /// columns and a graze of the film on every pond floor.
    act: bool,
    /// Between ticks: a dig mid-clock (`t == E + 3`), a flood (`2 * E + 5`), the Map
    /// Editor's removals (`3 * E + 1`), a save and load (`4 * E + 6`) and a clone
    /// (`5 * E + 2`).
    events: bool,
    /// The layer replaced by its clone between `read_planned` and `plan_drink` (the parts
    /// run only: the whole run has no between).
    clone_mid_step: bool,
}

const PLAIN: Script = Script { chained_every: None, drain: false, act: false, events: false, clone_mid_step: false };
const BUSY: Script = Script { chained_every: Some(7), drain: true, act: true, events: true, clone_mid_step: true };

/// The cells the drain empties: every vine root's cell and the turf beside it.
fn drain(world: &mut World) {
    for x in (0..i64::from(W)).step_by(2) {
        world.apply(WorldCommand::WithdrawPore { x, y: 2, z: WALL + 1, volume_m3: 10.0 });
    }
}

fn act(flora: &mut Flora) {
    for x in [1u32, 2] {
        for z in [WALL + 1, WALL - 1, 3] {
            flora.take_foliage(Site { x, y: 2, z }, 0.05);
        }
    }
    for z in [0, D - 1] {
        for x in 12..=15 {
            flora.take_film(Site { x, y: 1, z }, 1e-3);
        }
    }
}

fn between(t: u32, flora: &mut Flora, world: &mut World) {
    if t == E + 3 {
        // A dig mid-clock: the soil under a glowcap and a turf, a shore cell beside the
        // z-end pond (a film spread target) and a cell of the other pond's floor.
        for (x, y, z) in [(2u32, 2u32, WALL - 1), (4, 2, 3), (11, 2, 0), (13, 1, D - 1)] {
            world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Air });
        }
    }
    if t == 2 * E + 5 {
        // A flood: standing water on the shore beside both ponds.
        for x in [16i64, 17] {
            for z in [0, 1, D - 2, D - 1] {
                world.apply(WorldCommand::AddWater { x, y: 3, z, volume_m3: 0.3 });
            }
        }
    }
    if t == 3 * E + 1 {
        // The Map Editor's removals: a shore glowcap's column and a turf's.
        flora.apply(world, Command::Clear { x: 13, z: 1 });
        flora.apply(world, Command::Clear { x: 7, z: 3 });
    }
    if t == 4 * E + 6 {
        *flora = cubarium_voxel_flora::snapshot::decode(&cubarium_voxel_flora::snapshot::encode(flora)).expect("the layer loads");
        *world = cubarium_voxel::snapshot::decode(&cubarium_voxel::snapshot::encode(world)).expect("the world loads");
    }
    if t == 5 * E + 2 {
        *flora = flora.clone();
    }
}

/// One tick: the plant step in `order` (or the chained schedule), the animals' act, the
/// water leg (with the drain), the settle.
fn tick(t: u32, order: Order, s: Script, threads: usize, flora: &mut Flora, world: &mut World) {
    if s.chained_every.is_some_and(|n| t % n == n - 1) {
        world.step();
        flora.step_clocked(world, threads);
    } else {
        match order {
            Order::Parts => {
                if let Some(mut step) = flora.begin_planned_clocked(world, threads) {
                    flora.read_planned(&mut step, world, threads);
                    if s.clone_mid_step {
                        // Between the plans and their applies. (After `plan_drink` a clone
                        // drops the pending drink, `DrinkSlot`'s clone, on main as here.)
                        *flora = flora.clone();
                    }
                    flora.plan_drink(&mut step, world, threads);
                    flora.finish_planned(step, world, threads);
                }
            }
            Order::Whole => flora.step_planned_clocked(world, threads),
        }
        if s.act {
            act(flora);
        }
        if s.drain {
            drain(world);
        }
        world.step();
        flora.settle_drink(world);
    }
    if s.events {
        between(t, flora, world);
    }
}

type Snap = (Vec<u8>, Vec<u8>, String);

fn snap(flora: &Flora, world: &World) -> Snap {
    (cubarium_voxel_flora::snapshot::encode(flora), cubarium_voxel::snapshot::encode(world), format!("{:?}", flora.view().ledger))
}

fn run(start: &(World, Flora), order: Order, s: Script, threads: usize) -> (Vec<Snap>, Flora) {
    let (mut world, mut flora) = (start.0.clone(), start.1.clone());
    let mut out = Vec::with_capacity(TICKS as usize);
    for t in 0..TICKS {
        tick(t, order, s, threads, &mut flora, &mut world);
        out.push(snap(&flora, &world));
    }
    (out, flora)
}

fn assert_same(label: &str, want: &[Snap], got: &[Snap]) {
    assert_eq!(want.len(), got.len(), "{label}: tick count");
    for (t, (a, b)) in want.iter().zip(got).enumerate() {
        assert!(a.0 == b.0, "{label}: the layer's saved bytes differ from main's order after tick {t}");
        assert!(a.1 == b.1, "{label}: the world's saved bytes differ from main's order after tick {t}");
        assert!(a.2 == b.2, "{label}: the ledger differs from main's order after tick {t}");
    }
}

/// What the fixture must have exercised for a comparison to mean anything.
fn exercised(label: &str, start: &Flora, end: &Flora, births: bool) {
    let (v0, v) = (start.view(), end.view());
    let l = v.ledger;
    assert!(l.substrate_uptake[Species::Glowcap.index()] > 0.0, "{label}: fixture: no fungus fed");
    assert!(l.film_produced > 0.0, "{label}: fixture: no film grew");
    let films = |g: &[cubarium_voxel_flora::Ground]| g.iter().filter(|g| g.film > 0.0).count();
    assert!(films(v.ground) > films(v0.ground), "{label}: fixture: the film spread nowhere");
    assert!(l.transpired_m3 > 0.0, "{label}: fixture: nothing drank");
    // The field's turf is not a stand: births are asked of the stands-only worlds.
    assert!(!births || l.establishments > 0, "{label}: fixture: no birth");
}

/// **The overlapped tick's parts step as main's order**: 1 and 4 slices, turf as stands
/// and in the field, at 1, 2 and 8 threads, every tick's bytes against the whole step's on
/// the same thread count.
#[test]
fn the_parts_with_early_plans_step_as_the_whole_planned_step() {
    for (slices, field) in [(1, false), (4, true), (1, true)] {
        let start = layer(slices, field);
        if field {
            assert!(!start.1.view().field.cells().is_empty(), "fixture: no turf in the field");
        }
        for threads in [1, 2, 8] {
            let label = format!("{slices} slices, field {field}, {threads} threads, plain");
            let (want, end) = run(&start, Order::Whole, PLAIN, threads);
            exercised(&label, &start.1, &end, !field);
            let (got, _) = run(&start, Order::Parts, PLAIN, threads);
            assert_same(&label, &want, &got);
        }
    }
}

/// **Every writer around the window, and fallbacks to the chained tick**: the water leg
/// emptying the planned cells (a shortfall at every settle), the animals' act, digs, a
/// flood, the Map Editor's removals, a save and load and a clone between ticks, a clone of
/// the layer between the drink's book and the finish, and every seventh tick chained.
#[test]
fn the_parts_step_as_the_whole_step_with_every_writer_around_them() {
    for (slices, field) in [(1, true), (4, false)] {
        let start = layer(slices, field);
        for threads in [1, 2, 8] {
            let label = format!("{slices} slices, field {field}, {threads} threads, busy");
            let (want, end) = run(&start, Order::Whole, BUSY, threads);
            exercised(&label, &start.1, &end, !field);
            let (got, _) = run(&start, Order::Parts, BUSY, threads);
            assert_same(&label, &want, &got);
        }
    }
}

/// **A quiet world** (no births, no film, no vines): the stand and ground lists keep their
/// lengths from one plant step to the next, so a plan made on another step than the one
/// that applies it fits the lists and only its amounts can show it. Glowcaps over litter
/// feed every step; the mixed schedule's chained ticks fall between overlapped ones.
#[test]
fn a_quiet_world_whose_lists_keep_their_lengths_steps_as_main() {
    let world = ground();
    let mut c = FloraConfig { step_every: E, plant_slices: 1, plant_slice_tile: 0, ..FloraConfig::default() };
    for sp in Species::ALL {
        c.species_mut(sp).propagule_rate = 0.0;
    }
    let mut flora = Flora::new(c);
    let view = world.view();
    for z in 0..D {
        for x in 0..W {
            if view.is_support(i64::from(x), 2, z) {
                let organic = 1.0 + f64::from((x * 5 + z * 3) % 11);
                flora.deposit(Site { x, y: 2, z }, Deposit { kind: DepositKind::Litter, organic, mineral: 0.01 * organic, energy: 4.0 * organic });
            }
        }
    }
    let cap = flora.config().species(Species::Glowcap).wood_max;
    for x in (0..i64::from(W)).step_by(4) {
        for z in [2, 9] {
            assert!(flora.apply(&world, Command::Seed { x, z, species: Species::Glowcap, wood: cap }), "fixture: a glowcap at ({x}, {z})");
        }
    }
    let start = (world, flora);
    let lens = |f: &Flora| (f.view().stands.len(), f.view().ground.len());
    for s in [PLAIN, Script { chained_every: Some(3), ..PLAIN }] {
        for threads in [1, 2, 8] {
            let label = format!("quiet, chained every {:?}, {threads} threads", s.chained_every);
            let (want, end) = run(&start, Order::Whole, s, threads);
            assert_eq!(lens(&start.1), lens(&end), "{label}: fixture: the lists changed length");
            assert!(end.view().ledger.substrate_uptake[Species::Glowcap.index()] > 0.0, "{label}: fixture: no fungus fed");
            let (got, _) = run(&start, Order::Parts, s, threads);
            assert_same(&label, &want, &got);
        }
    }
}

/// **The film's reads under a world that changes between plant steps**: the ponds drained
/// (`RemoveWater`) a few ticks after one plant step and flooded again
/// later, the film's spread off so its receivers stay the same sites from step to step.
/// Film read on another step than the one it steps on would still see the water.
#[test]
fn a_pond_drained_and_flooded_between_plant_steps_steps_as_main() {
    let world = ground();
    let mut c = FloraConfig { step_every: E, plant_slices: 1, plant_slice_tile: 0, ..FloraConfig::default() };
    c.film_spread_per_s = 0.0;
    let mut flora = Flora::new(c);
    assert!(flora.seed_film(&world) >= 8, "fixture: film on the ponds' floors");
    let start = (world, flora);
    let cells: Vec<(i64, u32)> = (12..=15).flat_map(|x| [(x, 0), (x, D - 1)]).collect();
    for threads in [1, 2, 8] {
        let run_with_water = |order: Order| {
            let (mut world, mut flora) = (start.0.clone(), start.1.clone());
            let mut out = Vec::new();
            for t in 0..6 * E {
                tick(t, order, PLAIN, threads, &mut flora, &mut world);
                out.push(snap(&flora, &world));
                if t == E + 2 {
                    for &(x, z) in &cells {
                        world.apply(WorldCommand::RemoveWater { x, y: 2, z, volume_m3: 10.0 });
                    }
                }
                if t == 3 * E + 2 {
                    for &(x, z) in &cells {
                        world.apply(WorldCommand::AddWater { x, y: 2, z, volume_m3: 1.0 });
                    }
                }
            }
            (out, flora)
        };
        let label = format!("drained pond, {threads} threads");
        let (want, end) = run_with_water(Order::Whole);
        assert!(end.view().ledger.film_to_litter > 0.0, "{label}: fixture: no film died on the drained floor");
        assert!(end.view().ledger.film_produced > 0.0, "{label}: fixture: no film grew");
        let (got, _) = run_with_water(Order::Parts);
        assert_same(&label, &want, &got);
    }
}

/// The fixture check behind the busy script: the drain makes a shortfall the settle books
/// off who planned to drink (stands' `water_m3`, vines' `drank_m3`), on the first plant
/// tick, through the parts.
#[test]
fn the_drain_before_the_settle_makes_a_shortfall() {
    let (mut world, mut flora) = layer(1, false);
    let held = |f: &Flora| -> f64 {
        let v = f.view();
        v.stands.iter().map(|s| s.water_m3).sum::<f64>() + v.cover.vines().iter().map(|v| v.drank_m3).sum::<f64>()
    };
    let mut step = flora.begin_planned_clocked(&world, 1).expect("tick zero is a plant step");
    flora.read_planned(&mut step, &world, 1);
    flora.plan_drink(&mut step, &world, 1);
    flora.finish_planned(step, &world, 1);
    let before = held(&flora);
    drain(&mut world);
    world.step();
    flora.settle_drink(&mut world);
    assert!(held(&flora) < before, "no shortfall was booked: {} then {}", before, held(&flora));
}

/// **The old/new check** (run by name; not a same-result test): the busy parts run at 8 and
/// 2 threads, one hash a tick of the layer's bytes, the world's and the ledger. With
/// `CUBARIUM_PF_DUMP=<file>` it writes them (built on main, 16378c68d, whose
/// `read_planned` makes no plan ahead); with `CUBARIUM_PF_CHECK=<file>` it compares with
/// them line by line.
#[test]
#[ignore = "old/new check: run by name with CUBARIUM_PF_DUMP or CUBARIUM_PF_CHECK"]
fn old_new_check_of_the_busy_parts() {
    let mut lines = Vec::new();
    for (slices, field) in [(1, true), (4, false)] {
        let start = layer(slices, field);
        for threads in [8, 2] {
            let (got, _) = run(&start, Order::Parts, BUSY, threads);
            for (t, s) in got.iter().enumerate() {
                let mut h = std::collections::hash_map::DefaultHasher::new();
                s.hash(&mut h);
                lines.push(format!("{slices} {field} {threads} {t} {:016x}", h.finish()));
            }
        }
    }
    if let Ok(path) = std::env::var("CUBARIUM_PF_DUMP") {
        std::fs::write(&path, lines.join("\n") + "\n").expect("the dump is written");
    } else if let Ok(path) = std::env::var("CUBARIUM_PF_CHECK") {
        let old = std::fs::read_to_string(&path).expect("the old dump reads");
        let old: Vec<&str> = old.lines().collect();
        assert_eq!(old.len(), lines.len(), "line count");
        for (a, b) in old.iter().zip(&lines) {
            assert_eq!(a, b, "main's order and the early plans part");
        }
    } else {
        panic!("set CUBARIUM_PF_DUMP or CUBARIUM_PF_CHECK");
    }
}

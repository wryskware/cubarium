//! **GC-SLICE-FIX: every field column and stock is charged exactly its own time** through a
//! live change of the slice map (the implementer's tests; an independent pass follows).
//!
//! A world seven columns wide in bands. Before the change: two slices on a clock of seven
//! (bands `x < 4` and `x ≥ 4`, stepping at `t mod 7 = 0` and `3`). At t=10 the clock
//! becomes three slices on nine (bands `x < 3`, `3 ≤ x < 5`, `x ≥ 5`, stepping at
//! `t mod 9 = 0`, `3` and `6`). The middle band gathers x=3, last stepped at 7, and x=4,
//! last stepped at 10; x=5 last stepped at 10 too. Hand-counted, the induced defence (half
//! life eight ticks) has decayed by t=18 for: x=0 18 ticks (steps 7, 18), x=3 and x=4 12
//! (their last step at 12), x=5 15 (at 15). A stock born at t=10 on x=3 (z=1), its slice
//! last stepped at 7, has lived 2 ticks at its first step, t=12.

use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, DT, Material, World};

use super::super::{Move, Send, dispatch};
use crate::{Command, Flora, FloraConfig, Site, Species, SpeciesConfig};

const TURF: Species = Species::Springturf;
const PAD: Species = Species::Velvetpad;
const WIDTH: u32 = 7;
const DEPTH: u32 = 3;

fn face(x: u32, z: u32) -> Site {
    Site { x, y: 2, z }
}

fn soil() -> World {
    let mut world = World::empty(VoxelConfig {
        width: WIDTH,
        depth: DEPTH,
        height: 5,
        voxel_m: 1.0,
        seed: 31,
        rain_m_per_s: 0.0,
        evaporation_m_per_s: 0.0,
        closed_water_budget: false,
        initial_aquifer_head_m: 0.0,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        ..VoxelConfig::default()
    });
    for z in 0..DEPTH {
        for x in 0..WIDTH {
            world.apply(WorldCommand::SetMaterial { x: x.into(), y: 2, z, material: Material::Soil });
        }
    }
    world
}

/// The field on bands of `slices` on a clock of `every`; the covers only hold and decay
/// their defence (no income, upkeep, growth, water or spread).
fn config(slices: u32, every: u32) -> FloraConfig {
    let mut config = FloraConfig {
        voxel_m: 1.0,
        groundcover_field: true,
        groundcover_cover_min: 1.0 / 32.0,
        groundcover_founder_cover: 1.0,
        initial_mineral: 0.0,
        upkeep_q10: 1.0,
        step_every: every,
        plant_slices: slices,
        plant_slice_tile: 0,
        seed_check_s: DT,
        sprout_after_arming: false,
        ..FloraConfig::default()
    };
    for species in [TURF, PAD] {
        let sc = config.species_mut(species);
        sc.ground_cover = true;
        sc.alive_min = 0.25;
        sc.wood_max = 1.25;
        sc.alpha = 0.5;
        sc.reserve_cap = 1.0;
        sc.n_tissue = 0.125;
        sc.energy_density = 2.0;
        sc.maintenance = 0.0;
        sc.assimilation = 0.0;
        sc.wood_rate = 0.0;
        sc.foliage_rate = 0.0;
        sc.senescence = 0.0;
        sc.dieback = 0.0;
        sc.cure_after_s = 0.0;
        sc.cure_max_s = 0.0;
        sc.transpiration_m_per_s = 0.0;
        sc.rooting_radius = 0;
        sc.rooting_depth = 1;
        sc.propagule_rate = 0.0;
        sc.propagule_split = [0.5, 0.25, 0.25];
        sc.runners_overtop = false;
        sc.defence_half_life_s = 8.0 * DT;
        sc.defence_per_bite = 0.0;
        sc.profile = SpeciesConfig::one_stage(vec![SpeciesConfig::mat_layer([0.0, 1.0], 1.0, 1.0, 0.3)]);
    }
    config
}

fn advance(flora: &mut Flora, world: &mut World, to: u64) {
    while world.tick() < to {
        world.advance_tick();
        flora.step_clocked(world, 1);
    }
}

fn defence(flora: &Flora, site: Site, species: Species) -> f64 {
    flora.field.cell_at(site).and_then(|c| c.stock(species)).expect("fixture: a living stock").defence
}

fn decayed(ticks: f64) -> f64 {
    0.5 * 2.0_f64.powf(-ticks / 8.0)
}

const OLD: [Site; 4] = [Site { x: 0, y: 2, z: 0 }, Site { x: 3, y: 2, z: 0 }, Site { x: 4, y: 2, z: 0 }, Site { x: 5, y: 2, z: 0 }];

/// The fixture up to the change at t=10: pad founders on [`OLD`] at defence 1/2, a turf
/// donor on (4, 1) whose runner lands on (3, 1) at t=10 (a newborn at defence 1/2).
fn to_the_change() -> (Flora, World) {
    let mut world = soil();
    let mut flora = Flora::new(config(2, 7));
    for site in OLD {
        assert!(flora.apply(&world, Command::SeedOnFace { site, species: PAD, wood: 1.0 }), "fixture: founder");
        flora.field.cell_mut(site).unwrap().stocks[0].defence = 0.5;
    }
    let donor = face(4, 1);
    assert!(flora.apply(&world, Command::SeedOnFace { site: donor, species: TURF, wood: 1.0 }), "fixture: donor");
    advance(&mut flora, &mut world, 10);
    // One package (0.5 at a cost of 1/2 per unit of `0.25 / 0.5`), paid into the parcel.
    let s = &mut flora.field.cell_mut(donor).unwrap().stocks[0];
    s.reserve -= 0.5;
    s.parcel += 0.5;
    let (config, field, ground, ledger) = (&flora.config, &mut flora.field, &mut flora.ground, &mut flora.ledger);
    dispatch(config, field, ground, ledger, &[Send { from: donor, species: TURF, to: Move::Runner(face(3, 1)) }]);
    flora.field.cell_mut(face(3, 1)).expect("fixture: the runner rooted").stocks[0].defence = 0.5;
    (flora, world)
}

fn check(flora: &Flora, at: u64, what: &str) {
    let want = |ticks: f64| decayed(ticks);
    let cases: &[(Site, Species, f64)] = match at {
        12 => &[(OLD[1], PAD, 12.0), (OLD[2], PAD, 12.0), (face(3, 1), TURF, 2.0), (OLD[0], PAD, 7.0), (OLD[3], PAD, 10.0)],
        _ => &[(OLD[0], PAD, 18.0), (OLD[1], PAD, 12.0), (OLD[2], PAD, 12.0), (OLD[3], PAD, 15.0), (face(3, 1), TURF, 2.0)],
    };
    for &(site, species, ticks) in cases {
        let got = defence(flora, site, species);
        assert!((got - want(ticks)).abs() <= 32.0 * f64::EPSILON, "{what}, t={at}, {site:?}: got {got:.17}, expected {ticks} ticks' {:.17}", want(ticks));
    }
}

#[test]
fn a_live_change_of_bands_charges_each_column_and_newborn_its_own_time() {
    // Through the config replacement (the carry), and through a config swapped under the
    // clock (the clock's own reseeding from the stalest slice, as after a load).
    for carry in [true, false] {
        let (mut flora, mut world) = to_the_change();
        let new = FloraConfig { plant_slices: 3, step_every: 9, ..flora.config.clone() };
        if carry {
            flora.replace_config(new).expect("fixture: a valid clock");
        } else {
            flora.config = new;
        }
        let what = if carry { "carried" } else { "reseeded" };
        advance(&mut flora, &mut world, 12);
        check(&flora, 12, what);
        advance(&mut flora, &mut world, 18);
        check(&flora, 18, what);
        assert!(flora.field.excused.is_empty(), "{what}: every excuse spent once each column stepped");
    }
}

#[test]
fn a_save_between_the_change_and_the_next_step_keeps_the_owed_time() {
    let (mut flora, mut world) = to_the_change();
    let new = FloraConfig { plant_slices: 3, step_every: 9, ..flora.config.clone() };
    flora.replace_config(new).expect("fixture: a valid clock");
    advance(&mut flora, &mut world, 11);
    assert!(!flora.field.excused.is_empty(), "fixture: time is owed across the save");
    let mut loaded_world = cubarium_voxel::snapshot::decode(&cubarium_voxel::snapshot::encode(&world)).expect("the world loads");
    let mut loaded = crate::snapshot::decode_in_world(&crate::snapshot::encode(&flora), &loaded_world).expect("the flora loads");
    for t in [12, 18] {
        advance(&mut flora, &mut world, t);
        advance(&mut loaded, &mut loaded_world, t);
        check(&loaded, t, "loaded");
        assert!(crate::snapshot::encode(&flora) == crate::snapshot::encode(&loaded), "the loaded world stepped apart by t={t}");
    }
}

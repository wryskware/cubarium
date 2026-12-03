use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, DT, Material, Topology, World};

use super::super::{Move, Send, dispatch};
use crate::groundcover::{self, CoverStock, GroundCover};
use crate::spread::{Active, SliceMap, take_spread_work};
use crate::{Command, DeathCause, Flora, FloraConfig, Site, Species, SpeciesConfig};

#[path = "gc_perf_lifecycle_tests.rs"]
mod gc_perf_lifecycle_tests;

const TURF: Species = Species::Springturf;
const PAD: Species = Species::Velvetpad;
const WIDTH: u32 = 7;
const DEPTH: u32 = 5;
const EARLY: Site = face(0, 0);
const LATE: Site = face(4, 0);
const CLOCK: u32 = 7;

const fn face(x: u32, z: u32) -> Site {
    Site { x, y: 2, z }
}

fn soil(wet: &[Site]) -> World {
    let mut world = World::empty(VoxelConfig {
        width: WIDTH,
        depth: DEPTH,
        height: 5,
        voxel_m: 1.0,
        topology: Topology::Torus,
        seed: 19,
        rain_m_per_s: 0.0,
        evaporation_m_per_s: 0.0,
        closed_water_budget: false,
        initial_aquifer_head_m: 0.0,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        ..VoxelConfig::default()
    });
    let materials = &world.config().materials;
    let wet_m3 = materials.field_capacity(Material::Soil) * materials.pore_capacity(Material::Soil);
    for z in 0..DEPTH {
        for x in 0..WIDTH {
            let site = face(x, z);
            if wet.contains(&site) {
                world.apply(WorldCommand::AddWater { x: x.into(), y: site.y, z, volume_m3: wet_m3 });
            }
            set_material(&mut world, site, Material::Soil);
        }
    }
    world
}

fn set_material(world: &mut World, site: Site, material: Material) {
    world.apply(WorldCommand::SetMaterial { x: site.x.into(), y: site.y, z: site.z, material });
}

fn config(slices: u32, every: u32) -> FloraConfig {
    let mut config = FloraConfig {
        voxel_m: 1.0,
        groundcover_field: true,
        groundcover_cover_min: 1.0 / 32.0,
        groundcover_root_side_weight: 1.0,
        initial_mineral: 0.0,
        upkeep_q10: 1.0,
        step_every: every,
        plant_slices: slices,
        plant_slice_tile: 0,
        seed_check_s: DT,
        sprout_after_arming: false,
        ..FloraConfig::default()
    };
    for species in [TURF, PAD, Species::Stonecushion] {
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
        sc.seed_mass = 1;
        sc.seed_attrition_per_s = 0.0;
        sc.seed_max_age_s = 0.0;
        sc.runners_overtop = false;
        sc.defence_half_life_s = 8.0 * DT;
        sc.defence_per_bite = 0.0;
        sc.graze_refuge = 0.0;
        sc.crown_height_m = [0.5; 2];
        sc.crown_radius_m = [0.3; 2];
        sc.profile = SpeciesConfig::one_stage(vec![SpeciesConfig::mat_layer([0.0, 1.0], 1.0, 1.0, 0.3)]);
    }
    config
}

fn plant(flora: &mut Flora, world: &World, site: Site, species: Species, cover: f64) {
    flora.config.groundcover_founder_cover = cover;
    assert!(flora.apply(world, Command::SeedOnFace { site, species, wood: 1.0 }), "fixture: founder at {site:?}");
}

fn turf(flora: &Flora, site: Site) -> &CoverStock {
    flora.field.cell_at(site).and_then(|cell| cell.stock(TURF)).expect("fixture: living turf")
}

fn advance(flora: &mut Flora, world: &mut World, to: u64) {
    while world.tick() < to {
        world.advance_tick();
        flora.step_clocked(world, 1);
    }
}

// Dispatch preselected landings to exercise the real writes without depending on any RNG
// draw. Each package costs 0.25 / 0.5 = 0.5; moving reserve to the parcel funds it in place.
fn land(flora: &mut Flora, from: Site, moves: &[Move]) {
    let donor = &mut flora.field.cell_mut(from).unwrap().stocks[0];
    let cost = 0.5 * moves.len() as f64;
    assert!(donor.reserve >= cost);
    donor.reserve -= cost;
    donor.parcel += cost;
    let sends: Vec<_> = moves.iter().map(|&to| Send { from, species: TURF, to }).collect();
    dispatch(&flora.config, &mut flora.field, &mut flora.ground, &mut flora.ledger, &sends);
}

fn near(got: f64, want: f64, tolerance: f64, what: &str) {
    assert!((got - want).abs() <= tolerance, "{what}: got {got:.17}, expected {want:.17}");
}

#[test]
fn cross_slice_runner_birth_uses_only_the_ticks_it_lived() {
    // Width 7, two bands. The first band steps at t=7, the second at t=10,
    // the first again at t=14. A runner lands at the end of its donor's step.
    let cases = [(EARLY, LATE, 7, 10), (LATE, EARLY, 10, 14)];
    let got = cases.map(|(from, to, birth, due)| {
        let mut world = soil(&[]);
        let mut config = config(2, CLOCK);
        config.springturf.maintenance = 0.5;
        let mut flora = Flora::new(config);
        plant(&mut flora, &world, from, TURF, 1.0);
        advance(&mut flora, &mut world, birth);
        land(&mut flora, from, &[Move::Runner(to)]);
        assert_eq!(turf(&flora, to).reserve, 0.125);
        advance(&mut flora, &mut world, due - 1);
        assert_eq!(turf(&flora, to).reserve, 0.125, "receiver ran before its slice");
        advance(&mut flora, &mut world, due);
        turf(&flora, to).reserve
    });
    // Maintenance is linear at constant temperature and daylight. The rate of
    // 1/2 per second on 1/4 wood costs 1/8 per second, with a few f64 operations.
    let want = [0.125 - 0.125 * 3.0 * DT, 0.125 - 0.125 * 4.0 * DT];
    assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() < 16.0 * f64::EPSILON),
        "reserve after 3 and 4 lived ticks: got {got:?}, expected {want:?}");
}

#[test]
fn changing_slice_count_and_period_preserves_each_columns_time() {
    let mut world = soil(&[]);
    let mut flora = Flora::new(config(2, CLOCK));
    for site in [EARLY, LATE] {
        plant(&mut flora, &world, site, TURF, 1.0);
        flora.field.cell_mut(site).unwrap().stocks[0].defence = 0.5;
    }
    advance(&mut flora, &mut world, 10);
    let new = FloraConfig { plant_slices: 1, step_every: 6, ..flora.config.clone() };
    flora.replace_config(new).expect("fixture: valid live clock");
    // Both columns reach t=12. The last old steps ended at 7 and 10, so they owe
    // five and two ticks respectively. Both must have decayed for 12 ticks total.
    advance(&mut flora, &mut world, 12);
    let want = 0.5 * 2.0_f64.powf(-12.0 / 8.0);
    for site in [EARLY, LATE] {
        near(turf(&flora, site).defence, want, 32.0 * f64::EPSILON, &format!("defence at {site:?}"));
    }
}

#[test]
fn cross_slice_runners_cap_cover_whichever_slice_steps_first() {
    // Two planned packages compete for the last eighth of a face. The first
    // roots into that eighth and the second stays in a donor parcel.
    for (from, to, tick) in [(EARLY, LATE, 7), (LATE, EARLY, 10)] {
        let mut world = soil(&[]);
        let mut flora = Flora::new(config(2, CLOCK));
        plant(&mut flora, &world, from, TURF, 1.0);
        plant(&mut flora, &world, to, TURF, 0.875);
        advance(&mut flora, &mut world, tick);
        land(&mut flora, from, &[Move::Runner(to), Move::Runner(to)]);
        let occupied: f64 = flora.field.cell_at(to).unwrap().stocks.iter().map(|s| s.cover).sum();
        assert_eq!(occupied, 1.0, "receive on {to:?} at t={tick}");
        assert_eq!(flora.ledger.cover_runner[TURF.index()], 0.125);
        assert_eq!(turf(&flora, from).parcel, 0.5);
    }
}

#[test]
fn cross_slice_runner_write_reaches_the_consumer_cursor() {
    let mut world = soil(&[]);
    let mut flora = Flora::new(config(2, CLOCK));
    plant(&mut flora, &world, EARLY, TURF, 1.0);
    plant(&mut flora, &world, LATE, TURF, 0.875);
    advance(&mut flora, &mut world, 7);
    let read = |flora: &Flora| {
        let cell = flora.field.cell_at(LATE).unwrap();
        let drawn = groundcover::drawn_stand(&flora.config, cell, turf(flora, LATE));
        (GroundCover::shown_of(&flora.config, cell), drawn.wood)
    };
    let cursor = flora.field.cursor();
    let before = read(&flora);
    land(&mut flora, EARLY, &[Move::Runner(LATE)]);
    let donor_slice = Active::slice(SliceMap::new(2, 0, world.config().wrap()), 0);
    groundcover::sync_shown(&flora.config, &mut flora.field, &donor_slice);
    let fresh = read(&flora);
    assert!(before.0.is_some());
    assert_eq!(fresh.0, before.0, "fixture: the animal occupancy stays the same");
    // Existing 7/8 wood plus the package's 1/4 wood over one full face.
    assert_eq!(fresh.1, 1.125);
    let dirty = flora.field.changes_since(cursor).expect("cursor still in the log");
    let incremental = if dirty.contains(&LATE) { fresh } else { before };
    assert_eq!(incremental, fresh, "the renderer's read at {LATE:?} stayed stale");
}

#[test]
fn a_dig_in_another_slice_prunes_and_books_the_stock_by_its_tick() {
    let mut world = soil(&[]);
    let mut flora = Flora::new(config(2, CLOCK));
    plant(&mut flora, &world, EARLY, TURF, 1.0);
    plant(&mut flora, &world, LATE, TURF, 1.0);
    advance(&mut flora, &mut world, 6);
    let cursor = flora.field.cursor();
    set_material(&mut world, LATE, Material::Air);
    advance(&mut flora, &mut world, 10);

    assert!(flora.field.cell_at(LATE).is_none(), "the dug face survived its slice");
    assert_eq!(turf(&flora, EARLY).cover, 1.0);
    assert!(flora.field.changes_since(cursor).unwrap().contains(&LATE));
    // The removed face held 1 base + 0.5 leaf + 1 reserve and no site mineral.
    assert_eq!(flora.ledger.removed_organic_out, 2.5);
    assert_eq!(flora.ledger.removed_mineral_out, 2.5 * 0.125);
    assert_eq!(flora.ledger.removed_energy_out, 2.5 * 2.0);
    assert_eq!(flora.ledger.cover_removed[TURF.index()], 1.0);
}

#[test]
fn torus_edits_rebuild_only_stocks_whose_own_window_contains_the_edit() {
    let mut world = soil(&[]);
    let mut config = config(2, CLOCK);
    config.springturf.rooting_radius = 1;
    let mut flora = Flora::new(config);
    plant(&mut flora, &world, EARLY, TURF, 0.5);
    plant(&mut flora, &world, EARLY, PAD, 0.5);
    advance(&mut flora, &mut world, 7);
    // At (0,0) the wide stock reaches (6,0) across x and (0,4) across z;
    // (5,0) is one column too far. The radius-zero stock reaches none of them.
    let rebuilt = [face(5, 0), face(6, 0), face(0, 4)].map(|site| {
        set_material(&mut world, site, Material::Rock);
        take_spread_work();
        let next = world.tick() + u64::from(CLOCK);
        advance(&mut flora, &mut world, next);
        take_spread_work().field_access_rebuilt
    });
    assert_eq!(rebuilt, [0, 1, 1], "outside, across x, across z");
}

#[test]
fn drought_death_evicts_the_roots_of_the_stock_that_died() {
    let mut world = soil(&[]);
    let mut config = config(2, CLOCK);
    config.springturf.cure_after_s = DT;
    config.springturf.cure_max_s = 8.0 * DT;
    config.springturf.cure_water = 0.125;
    config.springturf.cure_resume_water = 0.25;
    let mut flora = Flora::new(config);
    plant(&mut flora, &world, EARLY, TURF, 1.0);
    advance(&mut flora, &mut world, 7);
    assert!(turf(&flora, EARLY).cured);
    advance(&mut flora, &mut world, 14);
    assert!(flora.field.cell_at(EARLY).is_none());
    assert_eq!(flora.ledger.cover_lost[DeathCause::Drought.index()][TURF.index()], 1.0);

    // Same terrain; a new stock still needs its own cache entry.
    plant(&mut flora, &world, EARLY, TURF, 1.0);
    take_spread_work();
    advance(&mut flora, &mut world, 21);
    assert_eq!(take_spread_work().field_access_rebuilt, 1);
}

#[test]
fn switch_off_steps_each_residual_cell_on_its_slice_for_its_own_time() {
    let mut world = soil(&[]);
    let mut flora = Flora::new(config(2, CLOCK));
    for site in [EARLY, LATE] {
        plant(&mut flora, &world, site, TURF, 1.0);
        flora.field.cell_mut(site).unwrap().stocks[0].defence = 0.5;
    }
    let off = FloraConfig { groundcover_field: false, ..flora.config.clone() };
    flora.replace_config(off).expect("fixture: valid switch-off");
    // Parent's ruling (GC-SLICE-FIX): residual field cells of a switched-off world step
    // on their own column's slice, each for the real time since it last stepped (the
    // old whole-field phases charged both cells ten ticks by t=7). The second band
    // steps at t=3 for three ticks and at t=10 for seven; the first at t=7 for seven.
    let decayed = |ticks: f64| 0.5 * 2.0_f64.powf(-ticks / 8.0);
    advance(&mut flora, &mut world, 7);
    for (site, ticks) in [(EARLY, 7.0), (LATE, 3.0)] {
        near(turf(&flora, site).defence, decayed(ticks), 32.0 * f64::EPSILON, &format!("switch off at {site:?}, t=7"));
    }
    advance(&mut flora, &mut world, 10);
    for (site, ticks) in [(EARLY, 7.0), (LATE, 10.0)] {
        near(turf(&flora, site).defence, decayed(ticks), 32.0 * f64::EPSILON, &format!("switch off at {site:?}, t=10"));
    }
}

#[test]
fn sliced_books_close_with_runner_seed_bite_and_drought() {
    const PERIOD: u32 = 11;
    let donor = face(1, 0);
    let seed = face(2, 0);
    let dry = face(6, 4);
    for slices in [1, 3, PERIOD] {
        let mut world = soil(&[donor, seed, LATE]);
        let mut config = config(slices, PERIOD);
        let turf = &mut config.springturf;
        turf.transpiration_m_per_s = 0.01;
        turf.wilt_water = 0.0;
        turf.full_water = 0.25;
        turf.establish_light_min = 0.0;
        turf.establish_light_margin = 0.0;
        turf.establish_water_min = 0.0;
        turf.establish_saturated_max = 1.0;
        turf.water_depth_min_m = 0.0;
        let pad = &mut config.velvetpad;
        pad.cure_after_s = DT;
        pad.cure_water = 0.125;
        pad.cure_resume_water = 0.25;
        pad.cure_shed = 0.5;
        let mut flora = Flora::new(config);
        plant(&mut flora, &world, donor, TURF, 1.0);
        plant(&mut flora, &world, dry, PAD, 1.0);
        let check = |flora: &Flora, world: &World| {
            let v = flora.view();
            let water = world.view();
            for (got, want, label) in [
                (v.organic(), v.ledger.expected_organic(), "organic"),
                (v.mineral(), v.ledger.expected_mineral(), "mineral"),
                (v.energy(), v.ledger.expected_energy(), "energy"),
                (water.total_water_m3(), water.ledger.expected_total(), "water"),
                (v.ledger.transpired_m3, water.ledger.transpiration_out, "transpiration receipt"),
            ] {
                // Roundoff allowance for at most 175 voxels and 33 ticks.
                let tolerance = 4096.0 * f64::EPSILON * want.abs().max(1.0);
                near(got, want, tolerance, &format!("{label}, {slices} slices at tick {}", world.tick()));
            }
        };
        for t in 1..=u64::from(3 * PERIOD) {
            world.step_with(1);
            flora.step_clocked(&mut world, 1);
            if t == u64::from(PERIOD) {
                land(&mut flora, donor, &[Move::Runner(LATE), Move::Seed(seed)]);
                let bite = flora.take_field_foliage(donor, TURF, 0.125, &(3..=3)).expect("fixture: graze");
                assert_eq!(bite.organic, 0.125);
                assert_eq!(bite.mineral, 0.125 * 0.125);
                assert_eq!(bite.energy, 0.125 * 2.0);
            }
            check(&flora, &world);
        }
        assert_eq!(flora.ledger.clonal_births[TURF.index()], 1);
        assert_eq!(flora.ledger.seeds_germinated[TURF.index()], 1);
        assert_eq!(flora.ledger.cures[PAD.index()], 1);
        assert!(flora.ledger.transpired_m3 > 0.0, "fixture: the wet turf drank");
    }
}

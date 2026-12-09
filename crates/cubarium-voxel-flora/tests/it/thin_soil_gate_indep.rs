//! **ROCK-TESTS, the thin-soil establishment gate, independent pass** (2026-12-05).
//! `SpeciesConfig::establish_soil_share_max`: a cohort may start only where soil is at most
//! this share of its whole root box (`rooting_depth` x (2 r + 1)^2 cells; a cell past a wall
//! counts as not soil). The requirements tested here:
//!
//! 1. At the default, 1.0, the gate refuses nothing (a box that is all soil passes), and a
//!    config that does not name the knob reads 1.0.
//! 2. Below 1.0 a face whose root box holds a larger share of soil than the limit is refused
//!    and one at or under it is accepted, every other gate equal.
//! 3. It applies to seeds (here) as to founders (`crates/cubarium-voxel-sim/tests/it/
//!    rock_founding_indep.rs`).
//! 4. An established stand is not killed or judged by it.
//!
//! Every share is counted by hand from the plot built here; no shipped default is read.

use cubarium_voxel::weather::DayClock;
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, Topology, World};
use cubarium_voxel_flora::{Command, Flora, FloraConfig, Gates, PlantStage, Site, Species, SpeciesConfig};

const CUSHION: Species = Species::Stonecushion;
const N: u32 = 5;
/// The plot's middle column and its support row: the box is rows 1..=2, columns 1..=3.
const MID: Site = Site { x: 2, y: 2, z: 2 };

/// A 0.25 m ring plot at noon, `N x N` columns, solid in rows 1..=2, no rain or evaporation.
/// `soil(x, y, z)` says which of those cells are soil (watered to half the available band);
/// the rest are rock.
fn plot(soil: impl Fn(u32, u32, u32) -> bool) -> World {
    let mut grid = VoxelConfig {
        width: N,
        height: 8,
        depth: N,
        voxel_m: 0.25,
        seed: 1205,
        topology: Topology::Ring,
        rain_m_per_s: 0.0,
        evaporation_m_per_s: 0.0,
        initial_atmosphere_m3: 0.0,
        day: DayClock { start_hour: 12.0, plant_night_factor: 1.0, ..DayClock::default() },
        ..VoxelConfig::default()
    };
    grid.climate.cc_per_c = 0.0;
    let mut world = World::empty(grid);
    let m = world.config().materials.clone();
    let wilt = m.wilting_point(Material::Soil);
    let pore = wilt + 0.5 * (m.field_capacity(Material::Soil) - wilt);
    let water = pore * m.pore_capacity(Material::Soil) * world.config().voxel_volume();
    for x in 0..N {
        for z in 0..N {
            for y in 1..=2 {
                if soil(x, y, z) {
                    world.apply(WorldCommand::AddWater { x: x.into(), y, z, volume_m3: water });
                    world.apply(WorldCommand::SetMaterial { x: x.into(), y, z, material: Material::Soil });
                } else {
                    world.apply(WorldCommand::SetMaterial { x: x.into(), y, z, material: Material::Rock });
                }
            }
        }
    }
    world
}

/// The stonecushion with a 3 x 3 x 2 root box (18 cells) and every gate but the thin-soil
/// one opened, at the given limit; no seed rain and no offsets.
fn config(limit: f64) -> FloraConfig {
    let mut fc = FloraConfig { groundcover_field: false, ..FloraConfig::default() };
    let sc: &mut SpeciesConfig = fc.species_mut(CUSHION);
    sc.rooting_depth = 2;
    sc.rooting_radius = 1;
    sc.establish_soil_share_max = limit;
    sc.establish_water_min = 0.0;
    sc.establish_saturated_max = 1.0;
    sc.establish_light_min = 0.0;
    sc.establish_light_margin = 0.0;
    sc.drown_depth_m = 1.0;
    sc.propagule_rate = 0.0;
    sc.clonal_share = 0.0;
    fc
}

fn gates(world: &World, limit: f64, site: Site) -> Gates {
    Flora::new(config(limit)).view().establishment_gates(&world.view(), site, CUSHION)
}

/// Every gate but the thin-soil one, so two readings can be compared on the rest.
fn others(g: &Gates) -> [bool; 7] {
    [g.pore_ok, g.aeration_ok, g.depth_ok, g.light_ok, g.substrate_ok, g.standing_ok, g.ground_ok]
}

/// The top row of the box soil, the row under it rock: 9 of 18 cells, a share of exactly 0.5.
fn half(_: u32, y: u32, _: u32) -> bool {
    y == 2
}

/// `half` and the cell under the middle face: 10 of 18.
fn half_and_one(x: u32, y: u32, z: u32) -> bool {
    y == 2 || (x, z) == (MID.x, MID.z)
}

/// **Requirement 1.** At 1.0 a root box that is all soil (share 1) passes the gate, and a
/// species table that does not name the knob reads 1.0.
///
/// Catches: a strict `<` at the limit applied at 1.0 (a full box refused), the gate reading
/// some other default when the key is missing.
#[test]
fn at_one_the_gate_refuses_nothing_and_a_config_without_the_key_reads_one() {
    let world = plot(|_, _, _| true);
    let g = gates(&world, 1.0, MID);
    assert!(g.soil_ok, "a full soil box refused at 1.0: {g:?}");
    assert!(g.passes(), "fixture: every gate open on full soil: {g:?}");

    let mut table = toml::Value::try_from(FloraConfig::default().species(Species::Springturf).clone()).unwrap();
    let removed = table.as_table_mut().unwrap().remove("establish_soil_share_max");
    assert!(removed.is_some(), "fixture: the species table names the knob");
    let back: SpeciesConfig = table.try_into().expect("a species table without the knob reads");
    assert_eq!(back.establish_soil_share_max, 1.0);
}

/// **Requirement 2, the boundary on one face.** The same face (9 of 18 cells soil, 0.5) under
/// a limit of exactly 0.5 is accepted and under the next float below 0.5 is refused, and every
/// other gate reads the same in both.
///
/// Catches: a strict `<` (refused at the limit), a `>=` reversal, a share over the soil
/// cells actually in the box or over one layer (1.0 or 0.11: wrong side of 0.5), the limit
/// leaking into another gate.
#[test]
fn a_face_at_the_limit_is_accepted_and_just_over_it_refused_with_every_other_gate_equal() {
    let world = plot(half);
    let at = gates(&world, 0.5, MID);
    let under = gates(&world, 0.5f64.next_down(), MID);
    assert_eq!(at.soil_share, 0.5, "9 soil cells of an 18-cell box: {at:?}");
    assert!(at.soil_ok && at.passes(), "share 0.5 refused at a limit of 0.5: {at:?}");
    assert!(!under.soil_ok && !under.passes(), "share 0.5 accepted at a limit below 0.5: {under:?}");
    assert_eq!(others(&at), others(&under), "the limit moved another gate");
}

/// **Requirement 2, counting.** One more soil cell (10 of 18, 0.556) is refused at 0.5 and
/// accepted at 0.6; and at the wall of a ring (the box's row past `z = 0` is outside the
/// world) a box all soil holds 12 cells of 18, 0.667: accepted at 0.7, refused at 0.6.
///
/// Catches: cells under the support face left out of the count (the 10-cell box would read
/// 9 and pass at 0.5); a share over the cells inside the world (the wall box would read 1.0
/// and be refused at 0.7).
#[test]
fn the_share_counts_the_whole_box_and_a_wall_counts_as_not_soil() {
    let world = plot(half_and_one);
    assert!(!gates(&world, 0.5, MID).soil_ok, "10 of 18 soil cells accepted at 0.5");
    assert!(gates(&world, 0.6, MID).soil_ok, "10 of 18 soil cells refused at 0.6");

    let world = plot(|_, _, _| true);
    let wall = Site { x: 2, y: 2, z: 0 };
    let g = gates(&world, 0.7, wall);
    assert!((g.soil_share - 12.0 / 18.0).abs() < 1e-12, "a wall box: {g:?}");
    assert!(g.soil_ok, "12 of 18 refused at 0.7: {g:?}");
    assert!(!gates(&world, 0.6, wall).soil_ok, "12 of 18 accepted at 0.6");
}

fn tick(flora: &mut Flora, world: &mut World) {
    world.step();
    flora.step(world);
}

/// **Requirement 3, seeds.** One seed on the middle face of the 10-of-18 plot, the bank
/// checked every tick: at a limit of 0.6 it comes up; at 0.5 it does not, all else equal.
///
/// Catches: the germination path reading its own gate set without the thin-soil gate (a
/// seedling at 0.5); a gate that keeps every seed down (none at 0.6).
#[test]
fn a_seed_comes_up_under_the_limit_and_stays_down_over_it() {
    const TICKS: u32 = 20;
    let mut came_up = Vec::new();
    for limit in [0.6, 0.5] {
        let mut world = plot(half_and_one);
        let mut flora = Flora::new(config(limit).drop_seeds_checked_each_tick());
        let g = flora.view().establishment_gates(&world.view(), MID, CUSHION);
        assert_eq!(others(&g), [true; 7], "fixture: every other gate open: {g:?}");
        flora.place_plant(&world, CUSHION, MID, PlantStage::Seed).expect("fixture: a seed on the face");
        let mut at = None;
        for k in 1..=TICKS {
            tick(&mut flora, &mut world);
            if flora.view().stand_at(MID).is_some_and(|s| s.species == CUSHION) {
                at = Some(k);
                break;
            }
        }
        came_up.push(at);
    }
    assert!(came_up[0].is_some(), "no seedling in {TICKS} ticks under a limit of 0.6 (share 10/18)");
    assert_eq!(came_up[1], None, "a seedling came up over the limit of 0.5 (share 10/18)");
}

/// **Requirement 4.** A stand placed on a box that is all soil, stepped 200 ticks under no
/// gate (1.0) and under a limit of 0.05 it fails: it lives in both, and its wood, foliage,
/// reserve and moisture are the same, bit for bit.
///
/// Catches: the gate read in an adult's upkeep, stress or death (the stand dies or drifts
/// under 0.05).
#[test]
fn an_established_stand_is_neither_killed_nor_judged_by_the_gate() {
    let mut out = Vec::new();
    for limit in [1.0, 0.05] {
        let mut world = plot(|_, _, _| true);
        let mut flora = Flora::new(config(limit));
        let wood = flora.view().config.species(CUSHION).wood_max;
        assert!(flora.apply(&world, Command::Seed { x: MID.x.into(), z: MID.z, species: CUSHION, wood }), "fixture: the stand");
        let site = flora.view().stands[0].site;
        assert_eq!(site, MID, "fixture: the stand stands on the middle face");
        let g = flora.view().establishment_gates(&world.view(), site, CUSHION);
        assert_eq!(g.soil_ok, limit >= 1.0, "fixture: the gate open at 1.0, shut at 0.05: {g:?}");
        for _ in 0..200 {
            tick(&mut flora, &mut world);
        }
        let s = *flora.view().stand_at(site).unwrap_or_else(|| panic!("the stand died under a limit of {limit}"));
        out.push((s.wood, s.foliage, s.reserve, s.moisture));
    }
    assert_eq!(out[0], out[1], "the stand's state under no gate, then under a gate it fails");
}

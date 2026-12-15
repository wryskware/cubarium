//! **The light rule** (Wrysk 2026-12-14, `design/flora.md` "How close plants stand"), parts 2
//! to 4 on hand-built worlds (part 1, the upkeep, is `derive`'s test): a crown shades with
//! its whole leaf area, two crowns cannot hold leaves in one cell, and a seedling asks
//! whether it can grow up. Each expectation is worked from the rule, not read off a run.

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};

use crate::seeds::newborn_stand;
use super::{Booked, Climate, Drink, Establish, Substrate, canopy_light, establishes, grow_stand_room};
use crate::{Command, Flora, FloraConfig, Ground, Site, Species, SpeciesConfig};

const VOXEL_M: f64 = 0.125;
const SIZE: u32 = 16;
const FACE_Y: u32 = 4;

fn face(x: u32, z: u32) -> Site {
    Site { x, y: FACE_Y, z }
}

/// `SIZE x SIZE` soil columns at field capacity up to `FACE_Y`, open sky, no rain.
fn field() -> World {
    let mut w = World::empty(VoxelConfig {
        width: SIZE,
        height: 40,
        depth: SIZE,
        voxel_m: VOXEL_M,
        seed: 3,
        rain_m_per_s: 0.0,
        ..VoxelConfig::default()
    });
    let pore = cubarium_voxel::Materials::DEFAULT.field_capacity(Material::Soil);
    let cap = w.config().materials.pore_capacity(Material::Soil) * w.config().voxel_volume();
    for x in 0..i64::from(SIZE) {
        for z in 0..SIZE {
            for y in 1..=FACE_Y {
                w.apply(WorldCommand::AddWater { x, y, z, volume_m3: pore * cap });
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    w
}

/// Nothing reproduces or cures; otherwise the decided defaults at the test's cell size.
fn quiet() -> FloraConfig {
    let mut c = FloraConfig::for_voxel_size(VOXEL_M);
    for sp in Species::ALL {
        let s = c.species_mut(sp);
        s.seed_attrition_per_s = 0.0;
        s.propagule_rate = 0.0;
        s.burr_pickup = 0.0;
        s.cure_after_s = 0.0;
    }
    c
}

fn grown(flora: &mut Flora, world: &World, site: Site, species: Species) {
    let wood = flora.config.species(species).wood_max;
    assert!(flora.apply(world, Command::SeedOnFace { site, species, wood }));
}

#[test]
fn the_decided_rule_is_the_default() {
    let c = FloraConfig::default();
    assert!(!c.porous_crowns && c.crown_room && c.establish_grown);
}

/// **Part 2: a crown shades with its whole leaf area.** Under one grown lanternberry, whose
/// grown layers are all of porosity 0.5, the optical depth over a low receiver with
/// porosity left out is twice the depth with it in (`k · LAI` against `k · 0.5 · LAI`, the
/// same share of each layer above the receiver either way), so `ln(L / open)` doubles.
/// The receiver's light response is made the identity (a huge `light_half`) to read `L`.
#[test]
fn a_crown_shades_with_its_whole_leaf_area() {
    let world = field();
    let mut config = quiet();
    let grown_stage = config.species(Species::Lanternberry).profile.last().unwrap().clone();
    assert!(grown_stage.foliage_layers().all(|(_, l)| l.porosity == 0.5), "fixture: every grown layer at 0.5");
    config.species_mut(Species::Springturf).light_half = 1e12;
    let mut flora = Flora::new(config);
    grown(&mut flora, &world, face(8, 8), Species::Lanternberry);
    let view = world.view();
    let receiver = newborn_stand(&flora.config, face(9, 8), Species::Springturf);
    let open = view.sky_visibility(9, FACE_Y, 8);
    let whole = canopy_light(&flora.config, &flora.stands, &view, open, &receiver);
    flora.config.porous_crowns = true;
    let porous = canopy_light(&flora.config, &flora.stands, &view, open, &receiver);
    assert!(porous < 0.99 * open && porous > 0.0, "fixture: the receiver is under the crown ({porous} of {open})");
    let ratio = (whole / open).ln() / (porous / open).ln();
    assert!((ratio - 2.0).abs() < 1e-6, "depth ratio {ratio} (whole {whole}, porous {porous}, open {open})");
}

/// A test species: one foliage layer filling the upper half of a 1 m crown of radius
/// 0.15 m at any size, so 1.2 cells: each crown is its column and the four beside it,
/// through cells 4 to 8 above its face (4 cells a column).
fn disc_species(c: &mut FloraConfig) -> Species {
    let sp = Species::Lanternberry;
    let sc = c.species_mut(sp);
    sc.profile = SpeciesConfig::one_stage(vec![SpeciesConfig::foliage_layer([0.5, 1.0], 1.0, 1.0, 0.5)]);
    sc.crown_radius_m = [0.15, 0.15];
    sc.crown_height_m = [1.0, 1.0];
    sp
}

/// **Part 3: crown room.** Two such crowns one column apart share two of their five
/// columns, the same cells in each: the stand that holds them (more wood, or the lower id
/// on a tie) keeps all 20 of its cells, room 1; the other keeps 12 of 20, room 0.6. A third
/// crown four columns off shares nothing, room 1. With the knob off every room is 1.
#[test]
fn two_crowns_share_their_cells_by_wood() {
    let world = field();
    let mut config = quiet();
    let sp = disc_species(&mut config);
    let mut flora = Flora::new(config);
    let w = flora.config.species(sp).wood_max;
    for (x, wood) in [(6, 0.8 * w), (7, 0.8 * w), (11, 0.8 * w)] {
        assert!(flora.apply(&world, Command::SeedOnFace { site: face(x, 8), species: sp, wood }));
    }
    let id_at = |f: &Flora, x: u32| f.view().stands.iter().position(|s| s.site == face(x, 8)).unwrap();
    let (a, b, c) = (id_at(&flora, 6), id_at(&flora, 7), id_at(&flora, 11));
    assert!(flora.stands[a].id < flora.stands[b].id, "fixture: the stand at x 6 is the older");
    let (room, _) = flora.crown_rooms(&world, 1);
    assert_eq!((room[a], room[b], room[c]), (1.0, 0.6, 1.0), "equal wood: the lower id holds");
    // More wood holds whatever the ids say.
    flora.stands[b].wood += 1e-6 * w;
    let (room, _) = flora.crown_rooms(&world, 1);
    assert_eq!((room[a], room[b]), (0.6, 1.0), "more wood holds");
    let (room4, _) = flora.crown_rooms(&world, 4);
    assert_eq!(room, room4, "the thread count changes nothing");
    flora.config.crown_room = false;
    let (room, _) = flora.crown_rooms(&world, 1);
    assert!(room.iter().all(|&r| r == 1.0), "knob off: {room:?}");
}

/// A stand's room caps its foliage: from the same state, in full light, water and mineral,
/// a stand at `0.6 · alpha · wood` grows more leaf with room 1 and none with room 0.6, while
/// both pay the same wood upkeep.
#[test]
fn room_caps_the_foliage_a_stand_grows() {
    let world = field();
    let mut config = quiet();
    let sp = disc_species(&mut config);
    let mut flora = Flora::new(config);
    let w = flora.config.species(sp).wood_max;
    assert!(flora.apply(&world, Command::SeedOnFace { site: face(8, 8), species: sp, wood: w }));
    let sc = flora.config.species(sp).clone();
    let mut s = flora.stands[0];
    s.foliage = 0.6 * sc.alpha * s.wood;
    s.reserve = sc.reserve_cap * s.wood;
    s.bin_layers(&flora.config);
    let climate = Climate { daylight: 1.0, upkeep: 1.0, night: 1.0, to_dawn_s: None, draw_key: 0, dt: crate::DT };
    let drink = Drink { moisture: 1.0, taken_m3: 0.0, saturated: 0.0, darkness: 0.0, available: 1.0, out_of_band: false };
    let run = |room: f64| {
        let mut st = s;
        let mut g = Ground::new(st.site, 1.0e3);
        let mut book = Booked::default();
        assert!(grow_stand_room(&flora.config, &mut st, &mut g, 1.0, room, climate, drink, Substrate::default(), &mut book).is_none());
        st
    };
    let (full, kept) = (run(1.0), run(0.6));
    assert!(full.foliage > s.foliage, "room 1 grows leaf: {} from {}", full.foliage, s.foliage);
    assert!(kept.foliage <= s.foliage, "room 0.6 grows none: {} from {}", kept.foliage, s.foliage);
}

/// **Part 4: the seedling asks whether it can grow up.** A bloomcrown seed one column from
/// a grown lanternberry (more wood, a crown as high as a grown bloomcrown's and wider): the
/// fixture sets the margin at nine tenths of the newborn's own cover there, so the newborn
/// pays (the gate's old question). Grown on that face, the bloomcrown's crown would lie
/// mostly inside the lanternberry's, which holds every shared cell, so its leaf is a fraction
/// of what its wood pays for: refused. Each part of that is switched off in turn to show it
/// is the reason: with the knob off, or with crown room off, the same seed is admitted. The
/// same seed in the open is admitted.
#[test]
fn a_seedling_whose_grown_crown_has_no_room_is_refused_and_one_in_the_open_is_not() {
    let world = field();
    let (sp, over) = (Species::Bloomcrown, Species::Lanternberry);
    let mut flora = Flora::new(quiet());
    grown(&mut flora, &world, face(4, 4), over);
    let view = world.view();
    let (beside, open) = (face(5, 4), face(12, 12));
    let sc = flora.config.species(sp).clone();
    let nb = newborn_stand(&flora.config, beside, sp);
    let l = canopy_light(&flora.config, &flora.stands, &view, view.sky_visibility(5, FACE_Y, 4), &nb);
    let g = super::establishment_gates(&view, beside, &sc);
    assert!(g.passes(), "fixture: the site gates pass beside");
    let mu = g.mean_water.map_or(0.0, |m| sc.moisture_at(m));
    let newborn_cover = super::break_even_cover(&sc, nb.wood, nb.foliage, l, mu, super::monod(&sc, flora.config.initial_mineral));
    assert!(l < 0.99 && newborn_cover > 0.0, "fixture: the newborn is in the crown's shade and pays something ({l}, {newborn_cover})");
    flora.config.species_mut(sp).establish_light_margin = 0.9 * newborn_cover;
    let ask = |flora: &Flora, site: Site| {
        let mut sky = Vec::new();
        establishes(&view, &mut sky, &flora.ground, &flora.stands, &flora.config, site, sp, 1.0)
    };
    assert_eq!(ask(&flora, open), Establish::Yes, "in the open");
    assert_eq!(ask(&flora, beside), Establish::Canopy, "beside, it could not grow up");
    flora.config.crown_room = false;
    assert_eq!(ask(&flora, beside), Establish::Yes, "without crown room the grown plant would pay");
    flora.config.crown_room = true;
    flora.config.establish_grown = false;
    assert_eq!(ask(&flora, beside), Establish::Yes, "the newborn alone pays there");
}

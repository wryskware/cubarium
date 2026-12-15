//! **LIGHT-RULE-TESTS** (independent test pass, 2026-12-14): the light rule (Wrysk
//! 2026-12-14, `design/flora.md` "How close plants stand"): a plant pays upkeep at the rate it
//! earns, a crown shades with its whole leaf area, two crowns cannot hold leaves in one cell,
//! and a seedling is admitted only if the plant it would become pays.
//!
//! Every expectation is worked by hand from the rule on a small hand-built field: room as a
//! count of crown cells (a disc of columns through a band of cells), light as
//! `exp(-k_ext * LAI)` from the crown's own leaf stock over its own disc, upkeep as six times
//! the value every save before the rule holds (read off the defaults record of main
//! 7cad38dc1, not off the code). The test crowns use radii that sit clear of a whole-cell
//! distance (1.2, 2.2, 3.2, 4.2 cells) and bands on whole cells, so no count hangs on whether
//! a disc's edge is open or closed.

use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};

use crate::step::{Booked, Climate, Drink, Establish, Substrate, with_test_pieces};
use crate::{Command, CrownCache, DeathCause, Flora, FloraConfig, Ground, Site, Species, SpeciesConfig};

const VOXEL_M: f64 = 0.125;
const SIZE: u32 = 16;
const FACE_Y: u32 = 4;

fn face(x: u32, z: u32) -> Site {
    Site { x, y: FACE_Y, z }
}

/// `SIZE x SIZE` soil columns at field capacity up to `FACE_Y`, open sky, no rain, no night;
/// a ring (the `x` axis wraps, `z` does not).
fn field() -> World {
    let mut w = World::empty(VoxelConfig {
        width: SIZE,
        height: 40,
        depth: SIZE,
        voxel_m: VOXEL_M,
        seed: 11,
        rain_m_per_s: 0.0,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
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

/// Nothing reproduces, cures or spreads; no ground-cover field.
fn quiet() -> FloraConfig {
    let mut c = FloraConfig::for_voxel_size(VOXEL_M);
    c.groundcover_field = false;
    for sp in Species::ALL {
        let s = c.species_mut(sp);
        s.seed_attrition_per_s = 0.0;
        s.propagule_rate = 0.0;
        s.burr_pickup = 0.0;
        s.cure_after_s = 0.0;
    }
    c
}

/// `sp` made a test crown: one foliage layer filling the upper half of the crown height
/// (`[0.5, 1.0]` of it), the whole crown radius, every leaf in it, at `porosity`. Radius and
/// height in metres, `[at no wood, at wood_max]`, linear between (one stage, no seedling cap).
fn disc(c: &mut FloraConfig, sp: Species, radius_m: [f64; 2], height_m: [f64; 2], porosity: f64) {
    let sc = c.species_mut(sp);
    sc.profile = SpeciesConfig::one_stage(vec![SpeciesConfig::foliage_layer([0.5, 1.0], 1.0, 1.0, porosity)]);
    sc.crown_radius_m = radius_m;
    sc.crown_height_m = height_m;
}

fn plant(flora: &mut Flora, world: &World, site: Site, species: Species, wood: f64) -> usize {
    assert!(flora.apply(world, Command::SeedOnFace { site, species, wood }), "fixture: planted at {site:?}");
    at(flora, site)
}

fn at(flora: &Flora, site: Site) -> usize {
    flora.stands.iter().position(|s| s.site == site).expect("a stand on the site")
}

/// Every stand's crown room, read three ways that must agree: through the crowns' reach
/// index (what the step reads), through the column lists the call builds when there is no
/// index, and split over four workers with every chunk one stand.
fn rooms(flora: &Flora, world: &World) -> Vec<f64> {
    let (indexed, count) = flora.crown_rooms(world, 1);
    assert_eq!(count.fallback, 0, "fixture: the index describes the stands");
    let all: Vec<u32> = (0..flora.stands.len() as u32).collect();
    let c = world.config();
    let (own, count) = crate::room::crown_room(&flora.config, &flora.stands, c.wrap(), c.voxel_m, &all, CrownCache::none(), 1);
    assert_eq!(count.fallback, 1, "fixture: no index, own column lists");
    assert_eq!(indexed, own, "the index and the column lists give one room");
    let (split, _) = with_test_pieces(false, 1, || flora.crown_rooms(world, 4));
    assert_eq!(indexed, split, "four workers give the one-worker room");
    indexed
}

fn near(got: f64, want: f64, what: &str) {
    assert!((got - want).abs() <= 1e-12 * want.abs().max(1.0), "{what}: {got}, want {want}");
}

// ============================================================================ crown room

/// Two equal crowns of radius 2.2 cells (13 columns each: offsets with `dx² + dz² <= 4`), two
/// columns apart, the same band. They share 5 columns, the line between them and the two
/// beside its middle: `(6,8) (7,8) (8,8) (7,7) (7,9)`. On equal wood the older (lower id)
/// keeps all 13 and the other keeps 8 of 13; give the younger more wood and it is the other
/// way round.
#[test]
fn two_equal_crowns_two_columns_apart_share_five_of_thirteen_columns() {
    let world = field();
    let mut config = quiet();
    let sp = Species::Lanternberry;
    disc(&mut config, sp, [0.275, 0.275], [1.0, 1.0], 0.5);
    let w = config.species(sp).wood_max;
    for (younger_wood, want_older, want_younger) in [(0.8 * w, 1.0, 8.0 / 13.0), (0.9 * w, 8.0 / 13.0, 1.0)] {
        let mut flora = Flora::new(config.clone());
        plant(&mut flora, &world, face(6, 8), sp, 0.8 * w);
        plant(&mut flora, &world, face(8, 8), sp, younger_wood);
        let (older, younger) = (at(&flora, face(6, 8)), at(&flora, face(8, 8)));
        assert!(flora.stands[older].id < flora.stands[younger].id, "fixture: the stand at x 6 is the older");
        let room = rooms(&flora, &world);
        near(room[older], want_older, "the older");
        near(room[younger], want_younger, "the younger");
    }
}

/// A big crown and a small one, the small one planted first (the lower id). Radius from
/// 0.15 m to 0.40 m and height from 0.5 m to 1.0 m over the wood:
/// - big, at `wood_max`: radius 3.2 cells (37 columns, `dx² + dz² <= 10`), height 8 cells,
///   leaf band 8..12 above the face at 4;
/// - small, at half `wood_max`: radius 2.2 cells (13 columns), height 6 cells, band 7..10.
///
/// Three columns apart, 7 of the small crown's 13 columns lie inside the big disc (offsets
/// from the small one's centre `(0,0) (-1,0) (-2,0) (0,±1) (-1,±1)`; `(1,0)` is 16 away,
/// `(0,±2)` 13, `(1,±1)` 17), and in each the two cells 8 and 9 of its three are the big
/// crown's too. The big one holds them (more wood, whatever the ids): the small keeps
/// `39 - 14 = 25` of 39 cells, the big all of its own.
#[test]
fn a_small_crown_beside_a_big_one_loses_the_cells_they_share() {
    let world = field();
    let mut config = quiet();
    let sp = Species::Lanternberry;
    disc(&mut config, sp, [0.15, 0.40], [0.5, 1.0], 0.5);
    let w = config.species(sp).wood_max;
    let mut flora = Flora::new(config);
    plant(&mut flora, &world, face(11, 8), sp, 0.5 * w);
    plant(&mut flora, &world, face(8, 8), sp, w);
    let (small, big) = (at(&flora, face(11, 8)), at(&flora, face(8, 8)));
    assert!(flora.stands[small].id < flora.stands[big].id, "fixture: the small one is the older");
    let room = rooms(&flora, &world);
    near(room[big], 1.0, "the big crown");
    near(room[small], 25.0 / 39.0, "the small crown");
}

/// Three crowns in a row, one column apart, radius 1.2 cells (a column and its four
/// neighbours, 5 columns), the same band. The cell over the middle stand is in all three
/// crowns, and goes to the one with the most wood of the three; each other shared column to
/// the stronger of its two.
///
/// Woods west > east > middle, planted east, middle, west (so the ids run against the
/// wood): west keeps 5 of 5; middle loses `(6,8)` and `(7,8)` to west and `(8,8)` to east,
/// 2 of 5; east loses `(7,8)` to west, 4 of 5.
///
/// All equal, ids west < middle < east: west 5 of 5; middle loses `(6,8)` and `(7,8)` to
/// west, 3 of 5; east loses `(7,8)` to west and `(8,8)` to middle, 3 of 5.
#[test]
fn three_crowns_in_a_row_each_lose_their_shared_cells_to_the_strongest() {
    let world = field();
    let mut config = quiet();
    let sp = Species::Lanternberry;
    disc(&mut config, sp, [0.15, 0.15], [1.0, 1.0], 0.5);
    let w = config.species(sp).wood_max;

    let mut flora = Flora::new(config.clone());
    plant(&mut flora, &world, face(8, 8), sp, 0.7 * w);
    plant(&mut flora, &world, face(7, 8), sp, 0.5 * w);
    plant(&mut flora, &world, face(6, 8), sp, 0.9 * w);
    let room = rooms(&flora, &world);
    let (west, middle, east) = (at(&flora, face(6, 8)), at(&flora, face(7, 8)), at(&flora, face(8, 8)));
    near(room[west], 1.0, "west, the most wood");
    near(room[middle], 0.4, "middle, the least wood");
    near(room[east], 0.8, "east");

    let mut flora = Flora::new(config);
    for x in [6, 7, 8] {
        plant(&mut flora, &world, face(x, 8), sp, 0.8 * w);
    }
    let room = rooms(&flora, &world);
    let (west, middle, east) = (at(&flora, face(6, 8)), at(&flora, face(7, 8)), at(&flora, face(8, 8)));
    assert!(flora.stands[west].id < flora.stands[middle].id && flora.stands[middle].id < flora.stands[east].id);
    near(room[west], 1.0, "west, equal wood, the oldest");
    near(room[middle], 0.6, "middle, equal wood");
    near(room[east], 0.6, "east, equal wood, the youngest");
}

/// The world wraps in `x`: crowns at `x = 15` and `x = 0` are one column apart across the
/// seam, and share `(15,8)` and `(0,8)`. Equal wood, the one at 15 planted first: it keeps
/// 5 of 5, the one at 0 keeps 3 of 5. Without the seam they would be 15 apart and share
/// nothing.
#[test]
fn crowns_across_the_x_seam_share_their_cells() {
    let world = field();
    assert!(world.config().wrap().x(16) == 0, "fixture: the world is a ring in x");
    let mut config = quiet();
    let sp = Species::Lanternberry;
    disc(&mut config, sp, [0.15, 0.15], [1.0, 1.0], 0.5);
    let w = config.species(sp).wood_max;
    let mut flora = Flora::new(config);
    plant(&mut flora, &world, face(SIZE - 1, 8), sp, 0.8 * w);
    plant(&mut flora, &world, face(0, 8), sp, 0.8 * w);
    let (east, west) = (at(&flora, face(SIZE - 1, 8)), at(&flora, face(0, 8)));
    assert!(flora.stands[east].id < flora.stands[west].id);
    let room = rooms(&flora, &world);
    near(room[east], 1.0, "x 15, the older");
    near(room[west], 0.6, "x 0, across the seam");
}

/// Ground cover takes no room: a springturf given the same crown and band as a lanternberry
/// one column off, with more wood, leaves the lanternberry all its cells, and has room 1
/// itself.
#[test]
fn ground_cover_takes_no_crown_room() {
    let world = field();
    let mut config = quiet();
    let (bush, turf) = (Species::Lanternberry, Species::Springturf);
    disc(&mut config, bush, [0.15, 0.15], [1.0, 1.0], 0.5);
    disc(&mut config, turf, [0.15, 0.15], [1.0, 1.0], 0.5);
    assert!(config.species(turf).ground_cover, "fixture: springturf is a ground cover");
    let more = 2.0 * config.species(bush).wood_max;
    config.species_mut(turf).wood_max = more;
    let bush_wood = config.species(bush).wood_max;
    let mut flora = Flora::new(config);
    let b = plant(&mut flora, &world, face(8, 8), bush, bush_wood);
    let t = plant(&mut flora, &world, face(9, 8), turf, more);
    let room = rooms(&flora, &world);
    near(room[b], 1.0, "the bush beside a bigger ground cover");
    near(room[t], 1.0, "the ground cover");
}

// ====================================================================== room and growth

/// A stand with room `r` grows its foliage to `alpha * W * r` and stops there; with room 1
/// to `alpha * W`. Its wood is at `wood_max` and its reserve full, so foliage is the only
/// thing growing; senescence is off so the level reached is the cap itself. Full light,
/// water and mineral; hour-long steps until nothing moves.
#[test]
fn a_stand_grows_its_leaf_to_its_room_share_of_alpha_w_and_no_further() {
    let world = field();
    let mut config = quiet();
    let sp = Species::Lanternberry;
    disc(&mut config, sp, [0.15, 0.15], [1.0, 1.0], 0.5);
    config.species_mut(sp).senescence = 0.0;
    let mut flora = Flora::new(config);
    let w = flora.config.species(sp).wood_max;
    plant(&mut flora, &world, face(8, 8), sp, w);
    let sc = flora.config.species(sp).clone();
    let mut start = flora.stands[0];
    start.foliage = 0.2 * sc.alpha * w;
    start.reserve = sc.reserve_cap * w;
    start.bin_layers(&flora.config);
    let climate = Climate { daylight: 1.0, upkeep: 1.0, night: 1.0, to_dawn_s: None, draw_key: 0, dt: 3600.0 };
    let drink = Drink { moisture: 1.0, taken_m3: 0.0, saturated: 0.0, darkness: 0.0, available: 1.0, out_of_band: false };
    let grow_with = |room: f64| {
        let mut s = start;
        let mut g = Ground::new(s.site, 1.0e3);
        let mut top: f64 = s.foliage;
        for _ in 0..2000 {
            let before = s.foliage;
            let mut book = Booked::default();
            let died = crate::step::grow_stand_room(&flora.config, &mut s, &mut g, 1.0, room, climate, drink, Substrate::default(), &mut book);
            assert!(died.is_none(), "fixture: the stand lives at room {room}");
            top = top.max(s.foliage);
            if s.foliage == before {
                break;
            }
        }
        (s.foliage, top)
    };
    let cap = sc.alpha * w;
    for room in [1.0, 8.0 / 13.0, 0.4] {
        let (end, top) = grow_with(room);
        assert!((end / (room * cap) - 1.0).abs() <= 1e-9, "room {room}: grew to {end}, want {}", room * cap);
        assert!(top <= room * cap * (1.0 + 1e-12), "room {room}: went past its cap to {top}");
    }
}

/// Through the plant step: two equal crowns one column apart (room 1 and 0.6, worked as in
/// `three_crowns_in_a_row_each_lose_their_shared_cells_to_the_strongest`), both with leaf at
/// `0.8 * alpha * W` (above the younger's cap of `0.6 * alpha * W`, below the older's), no
/// senescence, no shade (`k_ext` 0: the test crowns are dense enough to shade each other
/// dark, and only the room is under test). One step: the older grows leaf, the younger grows none. With `crown_room` off
/// both grow. So the room reaches the growth of the stand it was read for.
#[test]
fn the_plant_step_caps_the_leaf_of_the_stand_whose_room_it_read() {
    let mut config = quiet();
    let sp = Species::Lanternberry;
    disc(&mut config, sp, [0.15, 0.15], [1.0, 1.0], 0.5);
    config.species_mut(sp).senescence = 0.0;
    config.light_extinction_k = 0.0;
    for crown_room in [true, false] {
        let mut world = field();
        let mut flora = Flora::new(FloraConfig { crown_room, ..config.clone() });
        let w = flora.config.species(sp).wood_max;
        let alpha = flora.config.species(sp).alpha;
        plant(&mut flora, &world, face(7, 8), sp, w);
        plant(&mut flora, &world, face(8, 8), sp, w);
        let (older, younger) = (at(&flora, face(7, 8)), at(&flora, face(8, 8)));
        assert!(flora.stands[older].id < flora.stands[younger].id);
        for i in [older, younger] {
            flora.stands[i].foliage = 0.8 * alpha * w;
            flora.stands[i].bin_layers(&flora.config);
        }
        flora.step(&mut world);
        let (o, y) = (at(&flora, face(7, 8)), at(&flora, face(8, 8)));
        let (fo, fy) = (flora.stands[o].foliage, flora.stands[y].foliage);
        assert!(fo > 0.8 * alpha * w, "fixture: the older grows leaf in a step (crown_room {crown_room}): {fo}");
        if crown_room {
            assert!(fy <= 0.8 * alpha * w, "the younger, room 0.6, grew leaf: {fy}");
        } else {
            assert!(fy > 0.8 * alpha * w, "knob off: the younger grows as the older does: {fy}");
        }
    }
}

// ====================================================================== threads and saves

/// A whole plant step with crown room on leaves the same bytes at one worker (the serial
/// reference) and at four with every chunk one stand: crowns of mixed sizes in two
/// clusters, one across the `x` seam, three steps.
#[test]
fn a_plant_step_with_crown_room_is_the_same_bytes_at_one_and_four_threads() {
    let mut config = quiet();
    let sp = Species::Lanternberry;
    disc(&mut config, sp, [0.15, 0.40], [0.5, 1.0], 0.5);
    let w = config.species(sp).wood_max;
    let sites = [
        (6, 6, 1.0), (8, 6, 0.6), (7, 7, 0.6), (9, 8, 0.8), (6, 9, 0.3), (8, 9, 0.5),
        (15, 12, 0.7), (0, 12, 0.7), (1, 13, 0.9), (14, 13, 0.4),
    ];
    let run = |serial: bool, threads: usize| {
        let mut world = field();
        let mut flora = Flora::new(config.clone());
        for &(x, z, f) in &sites {
            plant(&mut flora, &world, face(x, z), sp, f * w);
        }
        let room = rooms(&flora, &world);
        assert!(room.iter().filter(|&&r| r < 1.0).count() >= 4, "fixture: crowns overlap ({room:?})");
        with_test_pieces(serial, 1, || {
            for _ in 0..3 {
                flora.step_with(&mut world, threads);
            }
        });
        crate::snapshot::encode(&flora)
    };
    let one = run(true, 1);
    let four = run(false, 4);
    assert!(one == four, "four threads moved the plant layer's bytes");
}

/// The basal upkeep every save before the rule holds: `crates/cubarium-voxel-sim/params/
/// defaults.txt` at main 7cad38dc1, `flora.<species>.maintenance`.
const OLD_UPKEEP: [(Species, f64); 8] = [
    (Species::Bloomcrown, 0.00031752257830851516),
    (Species::Lanternberry, 0.0002056441881079844),
    (Species::Siphonreed, 0.0002957530430858711),
    (Species::Springturf, 0.0007315584531356865),
    (Species::Stonecushion, 0.000032369626538411804),
    (Species::Umbrellafrond, 0.00026325508310669617),
    (Species::Vaulttree, 0.00012607151849751018),
    (Species::Velvetpad, 0.00005725240068018416),
];

/// **Part 1 across a save.** At the default clocks every photosynthetic species' upkeep is
/// `p_world / 3` times what a save from before the rule holds (6 at today's `p_world` of
/// 18). A save holding the old values loads at the new ones and nothing else in its config
/// moves; a save written now at the new values loads at them; a save written now with an
/// old value set on purpose keeps it.
#[test]
fn an_old_save_loads_at_the_new_upkeep_and_a_new_save_keeps_its_own() {
    use crate::snapshot::{decode_over, encode, encode_before_explicit_settings};
    let now = FloraConfig::default();
    let ratio = cubarium_voxel::weather::EcologyClocks::DEFAULT.p_world / 3.0;
    for (sp, old) in OLD_UPKEEP {
        let new = now.species(sp).maintenance;
        assert!((new / old / ratio - 1.0).abs() <= 1e-12, "{sp:?}: {new} is not p_world/3 x {old}");
    }
    let mut saved = now.clone();
    for (sp, old) in OLD_UPKEEP {
        saved.species_mut(sp).maintenance = old;
    }
    let load = |bytes: &[u8]| decode_over(bytes, None, &now, crate::registry::registry()).expect("the layer loads");
    let back = load(&encode_before_explicit_settings(&Flora::new(saved.clone())));
    assert_eq!(back.config(), &now, "the old save loads at today's config, upkeep and all");
    let again = load(&encode(&back));
    assert_eq!(again.config(), &now, "saved now, it keeps the new upkeep");
    let kept = load(&encode(&Flora::new(saved.clone())));
    for (sp, old) in OLD_UPKEEP {
        assert_eq!(kept.config().species(sp).maintenance, old, "{sp:?}: an old value set on purpose and saved now is kept");
    }
}

// ============================================================================== the shade

/// **Part 2.** A crown at `(8,8)` of radius 1.2 cells (0.15 m) and leaf band 8..12 over a
/// low stand at `(9,8)` whose leaf sits at 5..6, wholly below. The crown's leaf area index is
/// its leaf stock over its disc, `LAI = SLA * kg_per_unit * F / (pi * 0.15²)`. With the rule
/// the light under it is `exp(-k * LAI)` of the light without it; with `porous_crowns` the
/// old `exp(-k * (1 - p) * LAI)`, here `p = 0.25`. Read both in the step's light
/// (`founder_light`) and in the seedling gate's (`canopy_light`). The low stand's light
/// response is made the identity (a huge `light_half`).
#[test]
fn the_light_under_one_crown_is_exp_minus_k_lai_and_the_old_law_with_porous_crowns() {
    let world = field();
    let view = world.view();
    let mut config = quiet();
    let (crown, low) = (Species::Lanternberry, Species::Bloomcrown);
    disc(&mut config, crown, [0.15, 0.15], [1.0, 1.0], 0.25);
    disc(&mut config, low, [0.05, 0.05], [0.25, 0.25], 0.0);
    config.species_mut(low).light_half = 1e12;
    config.light_extinction_k = 0.5;
    let wood = 0.1 * config.species(crown).wood_max;
    let mut alone = Flora::new(config.clone());
    plant(&mut alone, &world, face(9, 8), low, config.species(low).wood_max);
    let mut under = Flora::new(config.clone());
    plant(&mut under, &world, face(8, 8), crown, wood);
    plant(&mut under, &world, face(9, 8), low, config.species(low).wood_max);
    let c = at(&under, face(8, 8));
    let r = at(&under, face(9, 8));
    // The gate reads a newcomer not yet in the stand list: the crown alone shades it.
    let mut crown_only = Flora::new(config.clone());
    plant(&mut crown_only, &world, face(8, 8), crown, wood);
    let sc = config.species(crown);
    let area = (std::f64::consts::PI * 0.15 * 0.15).max(config.min_layer_area_m2);
    let lai = sc.specific_leaf_area_m2_per_kg * sc.foliage_kg_per_unit * under.stands[c].foliage / area;
    assert!(lai > 0.2 && lai < 10.0, "fixture: a crown of real shade (LAI {lai})");
    let open_step = crate::step::founder_light(&config, &alone.stands, &world)[0];
    let open_gate = view.sky_visibility(9, FACE_Y, 8);
    for (porous, depth) in [(false, 0.5 * lai), (true, 0.5 * 0.75 * lai)] {
        let cfg = FloraConfig { porous_crowns: porous, ..config.clone() };
        let step = crate::step::founder_light(&cfg, &under.stands, &world)[r];
        let gate = crate::step::canopy_light(&cfg, &crown_only.stands, &view, open_gate, &under.stands[r]);
        let want = (-depth).exp();
        assert!((step / open_step / want - 1.0).abs() < 1e-9, "step light, porous {porous}: {} of open, want {want}", step / open_step);
        assert!((gate / open_gate / want - 1.0).abs() < 1e-9, "gate light, porous {porous}: {} of open, want {want}", gate / open_gate);
    }
}

// ================================================================================ the gate

/// The gate's question as the rule puts it, on a field with no shade (`k_ext` 0, so only room
/// moves the answer): does the grown plant, `alpha * wood_max * room` of leaf on
/// `wood_max` of wood in the light of the site, pay at the species' margin? `room` the
/// fraction to read the margin at.
fn margin_at(flora: &Flora, world: &World, site: Site, sp: Species, room: f64) -> f64 {
    let view = world.view();
    let sc = flora.config.species(sp);
    let g = crate::step::establishment_gates(&view, site, sc);
    assert!(g.passes(), "fixture: the site's own gates pass at {site:?}");
    let mu = g.mean_water.map_or(0.0, |m| sc.moisture_at(m));
    let l = crate::step::light_response(sc, view.sky_visibility(i64::from(site.x), site.y, site.z));
    let n = crate::step::monod(sc, flora.config.initial_mineral);
    let w = sc.wood_max;
    crate::step::break_even_cover(sc, w, sc.alpha * w * room, l, mu, n)
}

/// A seed that puts most of itself into leaf, so that the newborn's own test (its first
/// day's pay, before the rule's question) passes at the margins these tests set and the
/// grown plant's test is the one that answers.
const LEAFY_SEED: [f64; 3] = [0.2, 0.7, 0.1];

/// What the newborn itself pays on the site, with no shade: the gate's first question.
fn newborn_cover(flora: &Flora, world: &World, site: Site, sp: Species) -> f64 {
    let view = world.view();
    let sc = flora.config.species(sp);
    let nb = crate::seeds::newborn_stand(&flora.config, site, sp);
    let g = crate::step::establishment_gates(&view, site, sc);
    let mu = g.mean_water.map_or(0.0, |m| sc.moisture_at(m));
    let l = crate::step::light_response(sc, view.sky_visibility(i64::from(site.x), site.y, site.z));
    crate::step::break_even_cover(sc, nb.wood, nb.foliage, l, mu, crate::step::monod(sc, flora.config.initial_mineral))
}

fn ask(flora: &Flora, world: &World, site: Site, sp: Species) -> Establish {
    let mut sky = Vec::new();
    crate::step::establishes(&world.view(), &mut sky, &flora.ground, &flora.stands, &flora.config, site, sp, 1.0)
}

/// **Part 4.** A bloomcrown seed at `(5,8)` beside a lanternberry at `(4,8)`, both crowns
/// radius 1.2 cells and band 8..12, no shade at all. Grown, the bloomcrown would share 2 of
/// its 5 columns with the lanternberry: room 0.6 if the lanternberry holds them (as much wood
/// as the grown plant: the newcomer loses the tie), room 1 if it has less wood.
///
/// With the margin a little above what room 0.6 pays (`hi`): refused beside an equal crown;
/// admitted beside one with less wood, in the open, and beside the equal crown with either
/// `establish_grown` or `crown_room` off. With the margin a little below (`lo`): admitted
/// beside the equal crown (the room it reads is 0.6, not less).
#[test]
fn the_gate_refuses_a_seed_whose_grown_crown_would_lose_the_tie_and_admits_it_otherwise() {
    let world = field();
    let mut config = quiet();
    let (sp, over) = (Species::Bloomcrown, Species::Lanternberry);
    disc(&mut config, sp, [0.15, 0.15], [1.0, 1.0], 0.5);
    disc(&mut config, over, [0.15, 0.15], [1.0, 1.0], 0.5);
    config.species_mut(sp).propagule_split = LEAFY_SEED;
    config.light_extinction_k = 0.0;
    let grown = config.species(sp).wood_max;
    config.species_mut(over).wood_max = grown;
    let (beside, open) = (face(5, 8), face(12, 8));

    let build = |rival_wood: f64| {
        let mut flora = Flora::new(config.clone());
        plant(&mut flora, &world, face(4, 8), over, rival_wood);
        flora
    };
    let equal = build(grown);
    let less = build(grown * (1.0 - 1e-6));
    let hi = margin_at(&equal, &world, beside, sp, 0.6 * 1.02);
    let lo = margin_at(&equal, &world, beside, sp, 0.6 * 0.98);
    // The newborn's own test must pass at both margins, or the grown test is never asked.
    let newborn = newborn_cover(&equal, &world, beside, sp);
    assert!(newborn >= hi && hi > lo && lo > 0.0, "fixture: the newborn pays at both margins ({newborn}, {hi}, {lo})");

    let with = |flora: &Flora, margin: f64, edit: &dyn Fn(&mut FloraConfig)| {
        let mut f = flora.clone();
        f.config.species_mut(sp).establish_light_margin = margin;
        edit(&mut f.config);
        f
    };
    let none = |_: &mut FloraConfig| {};
    assert_eq!(ask(&with(&equal, hi, &none), &world, beside, sp), Establish::Canopy, "beside an equal crown: room 0.6");
    assert_eq!(ask(&with(&equal, lo, &none), &world, beside, sp), Establish::Yes, "the room it reads is 0.6, not less");
    assert_eq!(ask(&with(&less, hi, &none), &world, beside, sp), Establish::Yes, "beside less wood it would hold the cells");
    assert_eq!(ask(&with(&equal, hi, &none), &world, open, sp), Establish::Yes, "in the open");
    assert_eq!(ask(&with(&equal, hi, &|c| c.establish_grown = false), &world, beside, sp), Establish::Yes, "establish_grown off");
    assert_eq!(ask(&with(&equal, hi, &|c| c.crown_room = false), &world, beside, sp), Establish::Yes, "crown_room off");
}

/// The gate's room is the room the grown plant would have, every crown that shares its cells
/// counted, not only crowns over its own column. A bloomcrown seed at `(5,8)` would grow a
/// crown of radius 4.2 cells (57 columns: `dx² + dz² <= 17`); a lanternberry with more wood,
/// radius 2.2 cells (13 columns), stands five columns east at `(10,8)`, its crown not over the
/// seed's column. The two share 4 columns (offsets from the seed `(3,0) (4,0) (4,±1)`), the
/// same band 8..12: room `53/57`. The step's own room for that plant once grown (planted
/// newest at `wood_max`) says the same; the gate, its margin 1% above what `53/57` pays,
/// refuses the seed, and 1% below admits it.
#[test]
fn the_gate_counts_a_crown_that_shares_the_grown_plants_cells_but_not_its_column() {
    let world = field();
    let mut config = quiet();
    let (sp, over) = (Species::Bloomcrown, Species::Lanternberry);
    disc(&mut config, sp, [0.525, 0.525], [1.0, 1.0], 0.5);
    disc(&mut config, over, [0.275, 0.275], [1.0, 1.0], 0.5);
    config.species_mut(sp).propagule_split = LEAFY_SEED;
    config.light_extinction_k = 0.0;
    let grown = config.species(sp).wood_max;
    config.species_mut(over).wood_max = 2.0 * grown;
    let site = face(5, 8);
    let mut flora = Flora::new(config);
    plant(&mut flora, &world, face(10, 8), over, 2.0 * grown);
    let room = 53.0 / 57.0;
    {
        let mut once = flora.clone();
        let i = plant(&mut once, &world, site, sp, grown);
        near(rooms(&once, &world)[i], room, "the grown plant's room in the step");
    }
    let hi = margin_at(&flora, &world, site, sp, room * 1.01);
    let lo = margin_at(&flora, &world, site, sp, room * 0.99);
    let newborn = newborn_cover(&flora, &world, site, sp);
    assert!(newborn >= hi && hi > lo && lo > 0.0, "fixture: the newborn pays at both margins ({newborn}, {hi}, {lo})");
    let mut f = flora.clone();
    f.config.species_mut(sp).establish_light_margin = lo;
    assert_eq!(ask(&f, &world, site, sp), Establish::Yes, "1% below what its room pays");
    f.config.species_mut(sp).establish_light_margin = hi;
    assert_eq!(ask(&f, &world, site, sp), Establish::Canopy, "1% above what its room pays");
}

// ============================================================================== the books

fn assert_closes(flora: &Flora, when: &str) {
    let v = flora.view();
    for (held, expected, what) in [
        (v.organic(), v.ledger.expected_organic(), "organic"),
        (v.mineral(), v.ledger.expected_mineral(), "mineral"),
        (v.energy(), v.ledger.expected_energy(), "energy"),
    ] {
        assert!((held - expected).abs() <= 1e-12 * held.abs().max(1e-6), "{when}: flora {what} holds {held}, the ledger expects {expected}");
    }
}

/// The books close across a step in which stands die of their upkeep: vaulttrees that earn
/// nothing (no assimilation) and hold no reserve, their wood a hair over `alive_min`, beside
/// two lanternberries sharing crown cells. Upkeep they cannot pay takes wood they do not
/// have to spare, and they die starved; their wood, leaf and mineral go to the ground.
#[test]
fn the_ledgers_close_across_a_step_in_which_stands_starve_on_their_upkeep() {
    let mut world = field();
    let mut config = quiet();
    let (bush, tree) = (Species::Lanternberry, Species::Vaulttree);
    disc(&mut config, bush, [0.15, 0.15], [1.0, 1.0], 0.5);
    let t = config.species_mut(tree);
    t.assimilation = 0.0;
    t.reserve_cap = 0.0;
    let hair = t.alive_min * (1.0 + 1e-9);
    let mut flora = Flora::new(config);
    let w = flora.config.species(bush).wood_max;
    plant(&mut flora, &world, face(7, 8), bush, w);
    plant(&mut flora, &world, face(8, 8), bush, w);
    for x in [2, 4, 12] {
        plant(&mut flora, &world, face(x, 3), tree, hair);
    }
    assert_closes(&flora, "planted");
    flora.step(&mut world);
    let starved = flora.death_log().iter().filter(|d| d.species == tree && d.cause == DeathCause::Starved).count();
    assert_eq!(starved, 3, "fixture: the three vaulttrees starve ({:?})", flora.death_log());
    assert_eq!(flora.stands.iter().filter(|s| s.species == bush).count(), 2, "the bushes live");
    assert_closes(&flora, "after the step");
    flora.step(&mut world);
    assert_closes(&flora, "a step later");
}

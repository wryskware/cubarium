//! **ROCK-TESTS, founding on rock, independent pass** (2026-12-05): the thin-soil gate at
//! founding, `SpeciesConfig::founder_spread`, `founder_colony = 1`, and the per-species
//! founding counts (`Seeded::eligible_by_species`, `pool_by_species`, `stands_by_species`).
//!
//! Founding runs through the public seeder (`habitat::seed_pre_rolled`) on hand-built 1 m
//! ground with a dry pre-roll, every species' founding off but the ones under test, and the
//! founder shade proxy off (`founder_canopy_shade` 0) so a placed founder never changes
//! another face's light. Expectations are worked by hand from the ground built here and the
//! documented order (preferred ground first, then low to high, then x, then z); no shipped
//! default is read.

use cubarium_voxel::{Command, Config, Material, Topology, World};
use cubarium_voxel_fauna::{Fauna, FaunaConfig, Founder};
use cubarium_voxel_flora::{Flora, FloraConfig, Site, Species, SpeciesConfig};
use cubarium_voxel_sim::habitat::{self, PreRoll, Seeded};

const CUSHION: Species = Species::Stonecushion;
const TURF: Species = Species::Springturf;
const DEPTH: u32 = 4;
/// The founding spacing, voxels (1 m voxels).
const SPACING: u32 = 3;

/// A 1 m torus `width` x 4, solid in rows 1..=4 (the support face is row 4 everywhere) with
/// `column(x)` giving those four rows bottom up; soil at field capacity.
fn ground(width: u32, column: impl Fn(u32) -> [Material; 4]) -> World {
    let mut world = World::empty(Config {
        width,
        height: 8,
        depth: DEPTH,
        voxel_m: 1.0,
        seed: 7,
        topology: Topology::Torus,
        ..Config::default()
    });
    let m = world.config().materials.clone();
    let water = m.field_capacity(Material::Soil) * m.pore_capacity(Material::Soil) * world.config().voxel_volume();
    for z in 0..DEPTH {
        for x in 0..width {
            for (k, material) in column(x).into_iter().enumerate() {
                let y = k as u32 + 1;
                if material == Material::Soil {
                    world.apply(Command::AddWater { x: x.into(), y, z, volume_m3: water });
                }
                world.apply(Command::SetMaterial { x: x.into(), y, z, material });
            }
        }
    }
    world
}

const SOIL: [Material; 4] = [Material::Soil; 4];
/// Rock on top, one soil cell under it, rock below: a crack. The cushion's 1 x 1 x 4 box is a
/// quarter soil; the turf's 1 x 1 x 1 box (the top cell) holds none.
const CRACK: [Material; 4] = [Material::Rock, Material::Rock, Material::Soil, Material::Rock];

/// Every species' founding off, the shade proxy off, the spacing `SPACING`.
fn base() -> FloraConfig {
    let mut c = FloraConfig::for_voxel_size(1.0);
    c.groundcover_field = false;
    c.founder_canopy_shade = 0.0;
    c.founder_patch_spacing_m = f64::from(SPACING);
    for s in Species::ALL {
        c.species_mut(s).founder_per_m2 = 0.0;
    }
    c
}

/// A species founding `per_m2` founders a square metre of its free habitat (1 m faces), with
/// every establishment gate opened but the thin-soil gate at `soil_max`, single founders and
/// the given spread. Its root box is `depth` cells straight down.
fn open(sc: &mut SpeciesConfig, per_m2: f64, soil_max: f64, spread: f64, depth: u32) {
    sc.rooting_depth = depth;
    sc.rooting_radius = 0;
    sc.establish_soil_share_max = soil_max;
    sc.establish_water_min = 0.0;
    sc.establish_saturated_max = 1.0;
    sc.establish_light_min = 0.0;
    sc.establish_light_margin = 0.0;
    sc.drown_depth_m = 10.0;
    sc.founder_per_m2 = per_m2;
    sc.founder_cap = 100_000;
    sc.founder_colony = 1;
    sc.founder_spread = spread;
}

/// Found on a copy of `world` with a dry pre-roll: the summary and every stand placed.
fn found(world: &World, flora: FloraConfig) -> (Seeded, Vec<(Species, Site)>) {
    let mut world = world.clone();
    let sites = habitat::support_sites(&world);
    let pre = PreRoll { wettest: vec![0.0; sites.len()], sites, ..PreRoll::default() };
    let mut flora = Flora::new(flora);
    let mut fc = FaunaConfig::placeholder();
    fc.founding.reference_land_m2 = 0.0;
    fc.founding.arrival.mode = cubarium_voxel_fauna::ArrivalMode::AtFounding;
    fc.founding.accept_founder_hours = 0.0;
    let mut fauna = Fauna::new(fc);
    let seeded = habitat::seed_pre_rolled(&mut world, &mut flora, &mut fauna, &pre, [0; Founder::COUNT]);
    let stands = flora.view().stands.iter().map(|s| (s.species, s.site)).collect();
    (seeded, stands)
}

fn of(stands: &[(Species, Site)], species: Species) -> Vec<Site> {
    stands.iter().filter(|(s, _)| *s == species).map(|&(_, site)| site).collect()
}

fn sorted(mut v: Vec<Site>) -> Vec<(u32, u32, u32)> {
    let mut out: Vec<_> = v.drain(..).map(|s| (s.x, s.y, s.z)).collect();
    out.sort_unstable();
    out
}

/// Wrapped distance between two faces on the torus, the seeder's spacing measure
/// (|dx| + |dz|, each the shorter way round).
fn apart(a: Site, b: Site, width: u32) -> u32 {
    let dx = a.x.abs_diff(b.x);
    let dz = a.z.abs_diff(b.z);
    dx.min(width - dx) + dz.min(DEPTH - dz)
}

/// **The thin-soil gate applies to founders; founder spread never takes a face that fails
/// the gates, nor more founders than wanted.** Half the ground deep soil (x < 16), half
/// cracks (soil a quarter of the cushion's box). Under a limit of 0.3 the cushion's habitat
/// is the 64 crack faces, so it wants round(64 x 0.25) = 16, and every founder stands on a
/// crack; with no gate (1.0) its habitat is all 128 faces and some founders stand on deep
/// soil.
///
/// Catches: the seeder's own suitability skipping the thin-soil gate (founders on deep
/// soil, 128 eligible); a spread order drawn from all support faces rather than the
/// species' habitat; more founders than the habitat asks for.
#[test]
fn founders_keep_off_deep_soil_under_the_thin_soil_gate_at_full_spread() {
    let world = ground(32, |x| if x < 16 { SOIL } else { CRACK });
    for (limit, eligible) in [(0.3, 64), (1.0, 128)] {
        let mut c = base();
        open(c.species_mut(CUSHION), 0.25, limit, 1.0, 4);
        let (seeded, stands) = found(&world, c);
        let placed = of(&stands, CUSHION);
        let i = CUSHION.index();
        assert_eq!(seeded.eligible_by_species[i], eligible, "limit {limit}: the cushion's habitat");
        let want = (eligible as f64 * 0.25).round() as usize;
        assert!(!placed.is_empty() && placed.len() <= want, "limit {limit}: {} placed, want {want}", placed.len());
        if limit < 1.0 {
            assert!(placed.iter().all(|s| s.x >= 16), "a founder on deep soil under a limit of {limit}: {placed:?}");
        } else {
            assert!(placed.iter().any(|s| s.x < 16), "no founder on deep soil with no gate: {placed:?}");
        }
    }
}

/// The cushion alone on 64 x 4 open soil (256 faces, every one suitable and equally
/// preferred, so the order is x, then z), wanting `want` single founders at `spread`.
fn even_ground(want: usize, spread: f64) -> (Seeded, Vec<Site>) {
    let world = ground(64, |_| SOIL);
    let mut c = base();
    open(c.species_mut(CUSHION), want as f64 / 256.0, 1.0, spread, 4);
    let (seeded, stands) = found(&world, c);
    (seeded, of(&stands, CUSHION))
}

/// **At spread 1 the founders are taken evenly through the ordered habitat; at 0 from its
/// front, as before.** On the 64-column strip four founders at spread 1 stand 16 columns
/// apart all the way round (and eight stand 8 apart); at spread 0 the four are the first
/// four anchors of the order at the spacing of 3, worked by hand: (0, 0), (1, 2), (3, 0),
/// (4, 2).
///
/// Catches: a spread that is not read (front placement at 1); a stride that stops short of
/// the order's end or overshoots it (unequal gaps round the ring); a spread that changes the
/// order at 0.
#[test]
fn spread_one_places_founders_evenly_round_the_order_and_zero_from_its_front() {
    for want in [4usize, 8] {
        let (seeded, placed) = even_ground(want, 1.0);
        assert_eq!(seeded.eligible_by_species[CUSHION.index()], 256, "fixture: every face suitable");
        assert_eq!(placed.len(), want, "spread 1: founders placed");
        let mut xs: Vec<u32> = placed.iter().map(|s| s.x).collect();
        xs.sort_unstable();
        xs.dedup();
        assert_eq!(xs.len(), want, "spread 1: one founder a column: {placed:?}");
        let gaps: Vec<u32> = (0..want).map(|k| (xs[(k + 1) % want] + 64 - xs[k]) % 64).collect();
        assert!(gaps.iter().all(|&g| g as usize == 64 / want), "spread 1, {want} founders: columns {xs:?}, gaps {gaps:?}");
    }
    let (_, front) = even_ground(4, 0.0);
    let want: Vec<(u32, u32, u32)> = vec![(0, 4, 0), (1, 4, 2), (3, 4, 0), (4, 4, 2)];
    assert_eq!(sorted(front), want, "spread 0: the front of the order at the spacing");
}

/// **`founder_colony = 1` places single founders**: no two of them closer than the founding
/// spacing (so never neighbours), where colonies of 4 do place neighbours on the same
/// ground. **Founding is deterministic**: the same world and settings place the same faces
/// in the same order.
///
/// Catches: the colony size ignored (neighbours at 1); a spread order or anchor search that
/// depends on anything but the world and settings.
#[test]
fn single_founders_stand_apart_and_founding_repeats_exactly() {
    let world = ground(64, |_| SOIL);
    let run = |colony: u32, spread: f64| {
        let mut c = base();
        open(c.species_mut(CUSHION), 12.0 / 256.0, 1.0, spread, 4);
        c.species_mut(CUSHION).founder_colony = colony;
        found(&world, c)
    };
    for spread in [0.0, 1.0] {
        let (_, stands) = run(1, spread);
        let placed = of(&stands, CUSHION);
        assert_eq!(placed.len(), 12, "fixture: spread {spread}");
        for (i, &a) in placed.iter().enumerate() {
            for &b in &placed[i + 1..] {
                assert!(apart(a, b, 64) >= SPACING, "spread {spread}: single founders {a:?} and {b:?} closer than the spacing");
            }
        }
    }
    let (_, stands) = run(4, 0.0);
    let placed = of(&stands, CUSHION);
    assert!(
        placed.iter().enumerate().any(|(i, &a)| placed[i + 1..].iter().any(|&b| apart(a, b, 64) == 1)),
        "fixture: colonies of 4 place neighbours: {placed:?}"
    );
    let first = run(1, 1.0);
    let again = run(1, 1.0);
    assert_eq!(first.1, again.1, "the same world and settings placed different founders");
    assert_eq!(first.0, again.0, "the same world and settings reported a different founding");
}

/// The cracked strip with both founding: the turf (founded before the cushion) only on
/// deep soil (its one-cell box is rock on a crack), the cushion (limit 0.3) only on cracks.
fn disjoint(turf_spread: f64, cushion_spread: f64) -> (Seeded, Vec<(Species, Site)>) {
    let world = ground(48, |x| if x < 24 { SOIL } else { CRACK });
    let mut c = base();
    open(c.species_mut(TURF), 6.0 / 96.0, 1.0, turf_spread, 1);
    open(c.species_mut(CUSHION), 6.0 / 96.0, 0.3, cushion_spread, 4);
    found(&world, c)
}

/// **One species' spread does not move another's founders except through faces actually
/// taken.** Where the turf's and the cushion's habitats do not meet (and no founder shades
/// another), turning either one's spread from 0 to 1 moves its own founders and leaves the
/// other's exactly where they were.
///
/// Catches: a spread order kept and reused for the next species, a stride read off the
/// wrong species' config, a pool reordered in place for everyone after.
#[test]
fn one_species_spread_leaves_another_species_founders_where_they_were() {
    let (s00, base_stands) = disjoint(0.0, 0.0);
    let (_, turf_spread) = disjoint(1.0, 0.0);
    let (_, cushion_spread) = disjoint(0.0, 1.0);
    let (turf, cushion) = (of(&base_stands, TURF), of(&base_stands, CUSHION));
    assert_eq!(s00.eligible_by_species[TURF.index()], 96, "fixture: the turf's habitat is the deep soil");
    assert_eq!(s00.eligible_by_species[CUSHION.index()], 96, "fixture: the cushion's habitat is the cracks");
    assert!(turf.iter().all(|s| s.x < 24) && cushion.iter().all(|s| s.x >= 24), "fixture: disjoint habitats");
    assert!(!turf.is_empty() && !cushion.is_empty(), "fixture: both found");

    assert_ne!(sorted(of(&turf_spread, TURF)), sorted(turf.clone()), "fixture: the turf's spread moves the turf");
    assert_eq!(of(&turf_spread, CUSHION), cushion, "the turf's spread moved the cushion's founders");
    assert_ne!(sorted(of(&cushion_spread, CUSHION)), sorted(cushion.clone()), "fixture: the cushion's spread moves the cushion");
    assert_eq!(of(&cushion_spread, TURF), turf, "the cushion's spread moved the turf's founders");
}

/// **The founding counts agree with what was placed.** On open soil both species pass on
/// all 256 faces; the turf (first) places its founders; the cushion's free habitat is the
/// rest, and each species' placed count is its stands on the world.
///
/// Catches: `pool_by_species` read before the faces taken are removed (256 for the cushion)
/// or after its own founders are taken; a placed count that is not the stands' count.
#[test]
fn eligible_free_and_placed_counts_agree_with_the_world() {
    let world = ground(64, |_| SOIL);
    let mut c = base();
    open(c.species_mut(TURF), 10.0 / 256.0, 1.0, 1.0, 1);
    open(c.species_mut(CUSHION), 10.0 / 256.0, 1.0, 1.0, 4);
    let (seeded, stands) = found(&world, c);
    let (turf, cushion) = (of(&stands, TURF), of(&stands, CUSHION));
    let (t, k) = (TURF.index(), CUSHION.index());
    assert_eq!(seeded.eligible_by_species[t], 256);
    assert_eq!(seeded.eligible_by_species[k], 256);
    assert_eq!(seeded.pool_by_species[t], 256, "nothing founded before the turf");
    assert!(!turf.is_empty(), "fixture: the turf founds");
    assert_eq!(seeded.stands_by_species[t], turf.len());
    assert_eq!(seeded.pool_by_species[k], 256 - turf.len(), "the cushion's free faces: its habitat less the turf's founders");
    assert_eq!(seeded.stands_by_species[k], cushion.len());
    let want = (seeded.pool_by_species[k] as f64 * 10.0 / 256.0).round() as usize;
    assert!(!cushion.is_empty() && cushion.len() <= want, "{} cushions placed, want {want}", cushion.len());
    assert!(cushion.iter().all(|s| !turf.contains(s)), "a cushion founder on a turf founder's face");
}

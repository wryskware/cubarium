//! **STONECUSHION-2, founding, independent pass** (Wrysk 2026-12-08): "new worlds start with
//! the founders each plant asks for"; the stonecushion's founders "placed in small groups ...
//! a few tight cushions on rock ledges"; it "does not root on fully bare rock".
//!
//! Founding runs through the public seeder (`habitat::seed_pre_rolled`) on hand-built 1 m
//! torus ground, every species' founding off but the ones under test. The shade model is
//! set explicitly so the expectations can be worked by hand: every crown 1 voxel wide and
//! low (it covers its own face and the four faces beside it, not the diagonals, radius 1),
//! the founder shade proxy 0.6 and every light floor 0.6, so on open ground a face beside a
//! placed founder reads 0.4 and no founder of any species may stand there. No shipped
//! founding default (colony size, runner share, founder density) is read.
//!
//! Ground columns, rows 1..=4 bottom up, the support face row 4:
//! - `SOIL`: four soil cells. The turf's 1-cell box is soil; the cushion's 1 x 1 x 4 box is
//!   all soil, over its thin-soil limit of 0.3.
//! - `CRACK`: rock on top, one soil cell, rock: the cushion's box is a quarter soil (passes);
//!   the turf's top-cell box holds no soil (fails).
//! - `BARE`: all rock. No soil in any box: neither species may root there.

use cubarium_voxel::{Command, Config, Material, Topology, World};
use cubarium_voxel_fauna::{Fauna, FaunaConfig, Founder};
use cubarium_voxel_flora::{Flora, FloraConfig, Site, Species, SpeciesConfig};
use cubarium_voxel_sim::habitat::{self, PreRoll, Seeded};

const CUSHION: Species = Species::Stonecushion;
const TURF: Species = Species::Springturf;
const WIDTH: u32 = 64;
const DEPTH: u32 = 4;

const SOIL: [Material; 4] = [Material::Soil; 4];
const CRACK: [Material; 4] = [Material::Rock, Material::Rock, Material::Soil, Material::Rock];
const BARE: [Material; 4] = [Material::Rock; 4];

/// A 1 m torus `WIDTH` x `DEPTH`, rows 1..=4 from `column(x, z)`, soil at field capacity.
fn ground(column: impl Fn(u32, u32) -> [Material; 4]) -> World {
    let mut world = World::empty(Config {
        width: WIDTH,
        height: 8,
        depth: DEPTH,
        voxel_m: 1.0,
        seed: 1208,
        topology: Topology::Torus,
        ..Config::default()
    });
    let m = world.config().materials.clone();
    let water = m.field_capacity(Material::Soil) * m.pore_capacity(Material::Soil) * world.config().voxel_volume();
    for z in 0..DEPTH {
        for x in 0..WIDTH {
            for (k, material) in column(x, z).into_iter().enumerate() {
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

/// Every species' founding off; the shade proxy at `shade`; colony anchors 3 voxels apart.
fn base(shade: f64) -> FloraConfig {
    let mut c = FloraConfig::for_voxel_size(1.0);
    c.groundcover_field = false;
    c.founder_canopy_shade = shade;
    c.founder_patch_spacing_m = 3.0;
    for s in Species::ALL {
        c.species_mut(s).founder_per_m2 = 0.0;
    }
    c
}

/// Founding at `per_m2` in colonies of `colony`, spread evenly over the habitat, with every
/// gate open but water-in-the-box (a box with no soil fails it), the light floor 0.6 and the
/// thin-soil limit `soil_max`. Root box `depth` cells straight down. Crown 1 voxel wide and
/// half a voxel tall at every size.
fn open(sc: &mut SpeciesConfig, per_m2: f64, colony: u32, soil_max: f64, depth: u32) {
    sc.rooting_depth = depth;
    sc.rooting_radius = 0;
    sc.establish_soil_share_max = soil_max;
    sc.establish_water_min = 0.0;
    sc.establish_saturated_max = 1.0;
    sc.establish_light_min = 0.6;
    sc.establish_light_margin = 0.0;
    sc.drown_depth_m = 10.0;
    sc.founder_per_m2 = per_m2;
    sc.founder_cap = 100_000;
    sc.founder_colony = colony;
    sc.founder_spread = 1.0;
    sc.crown_radius_m = [1.0, 1.0];
    sc.crown_height_m = [0.5, 0.5];
    for p in &mut sc.profile {
        p.height_m_max = None;
    }
}

/// The cushion as the requirement pictures it: thin soil only (limit 0.3), root box the 4
/// cells under its face.
fn cushion(c: &mut FloraConfig, per_m2: f64, colony: u32) {
    open(c.species_mut(CUSHION), per_m2, colony, 0.3, 4);
}

/// Found on a copy of `world` with a dry pre-roll: the summary and every stand placed, in
/// the flora's own order, with its wood.
fn found(world: &World, flora: FloraConfig) -> (Seeded, Vec<(Species, Site, f64)>) {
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
    let stands = flora.view().stands.iter().map(|s| (s.species, s.site, s.wood)).collect();
    (seeded, stands)
}

fn of(stands: &[(Species, Site, f64)], species: Species) -> Vec<Site> {
    stands.iter().filter(|(s, _, _)| *s == species).map(|&(_, site, _)| site).collect()
}

/// Each axis the shorter way round the torus.
fn gaps(a: Site, b: Site) -> (u32, u32) {
    let dx = a.x.abs_diff(b.x);
    let dz = a.z.abs_diff(b.z);
    (dx.min(WIDTH - dx), dz.min(DEPTH - dz))
}

/// Edge neighbours: the faces a 1-voxel crown shades.
fn beside(a: Site, b: Site) -> bool {
    let (dx, dz) = gaps(a, b);
    dx + dz == 1
}

/// Sizes of the clumps, largest first: founders within two faces of each other on each axis
/// (corner to corner, or one face between) are in one clump, transitively.
fn clump_sizes(placed: &[Site]) -> Vec<usize> {
    let n = placed.len();
    let mut clump: Vec<usize> = (0..n).collect();
    // Relabel until stable: small n, plain and obviously right.
    loop {
        let mut changed = false;
        for i in 0..n {
            for j in 0..n {
                let (dx, dz) = gaps(placed[i], placed[j]);
                if dx <= 2 && dz <= 2 && clump[j] < clump[i] {
                    clump[i] = clump[j];
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
    let mut sizes: Vec<usize> = (0..n).map(|r| clump.iter().filter(|&&c| c == r).count()).filter(|&k| k > 0).collect();
    sizes.sort_unstable_by(|a, b| b.cmp(a));
    sizes
}

/// **Each species places what it asked for, and none stands in another's founding shade.**
/// Turf habitat (deep soil) and cushion habitat (cracks) alternate column by column, so
/// every face of one species' habitat is beside faces of the other's. Each founds at 12 per
/// 128 faces of its free, lit habitat. Under the shade a founder of either species beside a
/// founder of the other would stand at 0.4, under its floor; both must still place what they
/// asked, and no face holds two founders.
///
/// Fixture check: with the shade off they do stand side by side (so the check can fail).
///
/// Catches: the founding light reset or kept per species (a cushion beside a turf crown); a
/// replacement face drawn from another species' already placed faces; a refused face lost
/// instead of replaced (fewer than 12 of either).
#[test]
fn neither_species_founds_in_the_others_crown_shade_and_both_place_what_they_asked() {
    let world = ground(|x, _| if x % 2 == 0 { SOIL } else { CRACK });
    let run = |shade: f64| {
        let mut c = base(shade);
        open(c.species_mut(TURF), 12.0 / 128.0, 4, 1.0, 1);
        cushion(&mut c, 12.0 / 128.0, 4);
        found(&world, c)
    };
    let (_, unshaded) = run(0.0);
    let (t0, k0) = (of(&unshaded, TURF), of(&unshaded, CUSHION));
    assert!(
        k0.iter().any(|&k| t0.iter().any(|&t| beside(k, t))),
        "fixture: with no shade a cushion founder stands beside a turf founder: turf {t0:?} cushion {k0:?}"
    );

    let (seeded, stands) = run(0.6);
    let asked = |sp: Species| seeded.asked_by_species[sp.index()];
    // The species founded first has all 128 lit faces and asks 12. The habitat of the one
    // founded second is read under the first's crowns: 12 founders shade at most 24 of its
    // faces, so it still has at least 104 and asks at least round(104 x 12 / 128) = 10.
    let (first, second) = if asked(TURF) == 12 { (TURF, CUSHION) } else { (CUSHION, TURF) };
    assert_eq!(asked(first), 12, "one species asks 12: {:?}", seeded.asked_by_species);
    assert!((10..=12).contains(&asked(second)), "{} asks {}", second.name(), asked(second));
    for sp in [TURF, CUSHION] {
        let i = sp.index();
        let want = (seeded.pool_by_species[i] as f64 * 12.0 / 128.0).round() as usize;
        assert_eq!(asked(sp), want, "{}: asked is its free faces at 12/128", sp.name());
        assert_eq!(of(&stands, sp).len(), asked(sp), "{}: placed {:?}", sp.name(), of(&stands, sp));
        assert_eq!(seeded.stands_by_species[i], asked(sp), "{}: counted", sp.name());
    }
    let (turf, cush) = (of(&stands, TURF), of(&stands, CUSHION));
    assert!(turf.iter().all(|s| s.x % 2 == 0), "a turf founder off deep soil: {turf:?}");
    assert!(cush.iter().all(|s| s.x % 2 == 1), "a cushion founder off a crack: {cush:?}");
    for &k in &cush {
        for &t in &turf {
            assert!(!beside(k, t), "cushion {k:?} founded beside turf {t:?}, in its crown's shade");
        }
    }
    let mut faces: Vec<(u32, u32)> = stands.iter().map(|(_, s, _)| (s.x, s.z)).collect();
    faces.sort_unstable();
    faces.dedup();
    assert_eq!(faces.len(), stands.len(), "two founders on one face");
}

/// **Tight clumps on a rock ledge, the same every time.** A ledge two cracks wide (z 0 and
/// 1) along the whole torus, bare rock beside it (z 2 and 3). The cushion asks for
/// round(128 x 12 / 128) = 12 in colonies of 4, spread evenly (three colonies some 21 faces
/// apart). Under the shade a clump's founders cannot sit side by side on the ledge, so they
/// sit corner to corner or a face apart: three clumps of exactly 4, every founder on the
/// ledge, none on the bare rock. A second founding from the same world places the same
/// founders, face for face and wood for wood.
///
/// Catches: a refused face lost (clumps of 2, fewer than 12); a refused face replaced by the
/// next face in the habitat's order instead of the walk's next (a spread order strides 42
/// faces, so a clump splits into singles); a replacement that leaves the species' habitat
/// (a founder on bare rock); a colony that grows past its size (one blob); founding that
/// depends on anything but its inputs.
#[test]
fn founders_form_tight_clumps_of_the_colony_size_on_a_rock_ledge_and_repeat_exactly() {
    let world = ground(|_, z| if z < 2 { CRACK } else { BARE });
    let config = || {
        let mut c = base(0.6);
        cushion(&mut c, 12.0 / 128.0, 4);
        c
    };
    let (seeded, stands) = found(&world, config());
    let placed = of(&stands, CUSHION);
    let i = CUSHION.index();
    assert_eq!(seeded.eligible_by_species[i], 128, "fixture: the ledge is the habitat, the bare rock is not");
    assert_eq!(seeded.asked_by_species[i], 12, "asked");
    assert_eq!(placed.len(), 12, "placed {placed:?}");
    assert!(placed.iter().all(|s| s.z < 2), "a founder on bare rock: {placed:?}");
    for (n, &a) in placed.iter().enumerate() {
        for &b in &placed[n + 1..] {
            assert!(!beside(a, b), "{a:?} and {b:?} side by side under the shade");
        }
    }
    assert_eq!(clump_sizes(&placed), [4, 4, 4], "three clumps of four: {placed:?}");

    let (again_seeded, again) = found(&world, config());
    assert_eq!(again, stands, "the same world founds the same founders");
    assert_eq!(again_seeded.asked_by_species, seeded.asked_by_species);
}

/// **Asked for more than a ledge holds: every face it can take, and nothing else.** One
/// line of 64 cracks (z 0) round the torus, bare rock everywhere else. The cushion asks for
/// all 64 (one per square metre of its habitat). Under the shade no two founders may sit
/// side by side, so at most 32 fit, and a founding that has run out of room leaves no crack
/// it could still take: every crack without a founder is beside one (at least 64 / 3, so 22
/// founders). It places fewer than it asked, all on the line, the count it reports is the
/// stands.
///
/// Catches: a replacement that runs on past the habitat (a founder on bare rock); a
/// replacement that places on a face it refused once the good faces run out (two side by
/// side, more than 32); a walk that stops early and leaves takeable faces (a free crack
/// with no founder beside it); a reported count that is not the stands.
#[test]
fn asked_past_capacity_it_fills_the_ledge_and_goes_no_further() {
    let world = ground(|_, z| if z == 0 { CRACK } else { BARE });
    let mut c = base(0.6);
    cushion(&mut c, 1.0, 4);
    let (seeded, stands) = found(&world, c);
    let placed = of(&stands, CUSHION);
    let i = CUSHION.index();
    assert_eq!(seeded.eligible_by_species[i], 64, "fixture: the line is the habitat");
    assert_eq!(seeded.asked_by_species[i], 64, "asked for every face");
    assert_eq!(seeded.stands_by_species[i], placed.len(), "the count is the stands");
    assert!(placed.iter().all(|s| s.z == 0), "a founder on bare rock: {placed:?}");
    for (n, &a) in placed.iter().enumerate() {
        for &b in &placed[n + 1..] {
            assert!(!beside(a, b), "{a:?} and {b:?} side by side under the shade");
        }
    }
    assert!(!placed.is_empty() && placed.len() <= 32, "{} placed: none, or more than fit", placed.len());
    let left: Vec<u32> = (0..WIDTH)
        .filter(|&x| {
            let s = Site { x, y: placed[0].y, z: 0 };
            !placed.iter().any(|&p| (p.x, p.z) == (x, 0) || beside(p, s))
        })
        .collect();
    assert!(left.is_empty(), "cracks left in full light with no founder: x {left:?}; placed {placed:?}");
}

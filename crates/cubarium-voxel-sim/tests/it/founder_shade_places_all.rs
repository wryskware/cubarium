//! **STONECUSHION-2, founding places what each species asks for** (Wrysk 2026-12-08:
//! founder shade fixed for every ground cover). With the founder shade proxy on
//! (`founder_canopy_shade` 0.6), a founder's crown takes the light off the faces under it,
//! and a face under the species' `establish_light_min` is refused. The fix: a refused face
//! is replaced by the colony walk's next face, so every producer places the founders it
//! asked for (`Seeded::asked_by_species`), its colonies stay together, and the gates still
//! hold.
//!
//! Hand-built 1 m ground through the public seeder, every species' founding off but the
//! ones under test, every crown 1 voxel wide (it covers its own face and its four
//! neighbours) and low, every light floor 0.6: on open ground (sky 1) a face under one crown
//! reads 0.4 and is refused. Nothing here reads a shipped founding default.

use cubarium_voxel::{Command, Config, Material, Topology, World};
use cubarium_voxel_fauna::{Fauna, FaunaConfig, Founder};
use cubarium_voxel_flora::{Flora, FloraConfig, Site, Species, SpeciesConfig};
use cubarium_voxel_sim::habitat::{self, PreRoll, Seeded};

const CUSHION: Species = Species::Stonecushion;
const TURF: Species = Species::Springturf;
const WIDTH: u32 = 64;
const DEPTH: u32 = 4;
const FACES: f64 = (WIDTH * DEPTH) as f64;

/// A 1 m torus `WIDTH` x `DEPTH`, solid in rows 1..=4 with `column(x)` giving those rows
/// bottom up; soil at field capacity.
fn ground(column: impl Fn(u32) -> [Material; 4]) -> World {
    let mut world = World::empty(Config {
        width: WIDTH,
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
        for x in 0..WIDTH {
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
/// Rock on top, one soil cell under it, rock below: soil a quarter of a 1 x 1 x 4 root box.
const CRACK: [Material; 4] = [Material::Rock, Material::Rock, Material::Soil, Material::Rock];

/// Every species' founding off, the shade proxy at `shade`, the spacing 3 voxels.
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

/// A species founding `want` founders over `FACES` faces in colonies of `colony`, every
/// gate open but the light floor (0.6) and the thin-soil gate (`soil_max`); a crown 1 voxel
/// wide and half a voxel tall at every size. Root box `depth` cells straight down.
fn open(sc: &mut SpeciesConfig, want: usize, colony: u32, spread: f64, soil_max: f64, depth: u32) {
    sc.rooting_depth = depth;
    sc.rooting_radius = 0;
    sc.establish_soil_share_max = soil_max;
    sc.establish_water_min = 0.0;
    sc.establish_saturated_max = 1.0;
    sc.establish_light_min = 0.6;
    sc.establish_light_margin = 0.0;
    sc.drown_depth_m = 10.0;
    sc.founder_per_m2 = want as f64 / FACES;
    sc.founder_cap = 100_000;
    sc.founder_colony = colony;
    sc.founder_spread = spread;
    sc.crown_radius_m = [1.0, 1.0];
    sc.crown_height_m = [0.5, 0.5];
    // No seedling cap on the crown: every founder's crown is the 1 voxel above.
    for p in &mut sc.profile {
        p.height_m_max = None;
    }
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

/// Each axis the shorter way round the torus.
fn gaps(a: Site, b: Site) -> (u32, u32) {
    let dx = a.x.abs_diff(b.x);
    let dz = a.z.abs_diff(b.z);
    (dx.min(WIDTH - dx), dz.min(DEPTH - dz))
}

/// Edge neighbours: one face apart along one axis.
fn touching(a: Site, b: Site) -> bool {
    let (dx, dz) = gaps(a, b);
    dx + dz == 1
}

/// The founders in groups: two founders are in one group when they are within two faces
/// on each axis (corner to corner, or one face between). The groups, largest first.
fn groups(placed: &[Site]) -> Vec<Vec<Site>> {
    let mut label: Vec<usize> = (0..placed.len()).collect();
    fn root(label: &[usize], mut i: usize) -> usize {
        while label[i] != i {
            i = label[i];
        }
        i
    }
    for i in 0..placed.len() {
        for j in i + 1..placed.len() {
            let (dx, dz) = gaps(placed[i], placed[j]);
            if dx <= 2 && dz <= 2 {
                let (a, b) = (root(&label, i), root(&label, j));
                label[a] = b;
            }
        }
    }
    let mut by_root: Vec<Vec<Site>> = vec![Vec::new(); placed.len()];
    for (i, &site) in placed.iter().enumerate() {
        by_root[root(&label, i)].push(site);
    }
    let mut out: Vec<Vec<Site>> = by_root.into_iter().filter(|g| !g.is_empty()).collect();
    out.sort_by_key(|g| std::cmp::Reverse(g.len()));
    out
}

/// **With the shade on, each species places every founder it asked for.** Turf (founded
/// first) in colonies of 8 and the cushion in colonies of 4 on open soil. With the shade
/// off the colony walk puts founders on touching faces (the fixture: the faces the old
/// rule refused and lost); with it on no two founders of a species touch, and still each
/// places exactly what it asked for: the turf 24 of round(256 x 24 / 256), the cushion
/// round(its free faces x 12 / 256).
///
/// Catches: a refused face lost instead of replaced (fewer placed than asked); a
/// replacement that ignores the light check (touching founders under the shade); an
/// asked count that is not the one the founders are drawn against.
#[test]
fn every_species_places_what_it_asked_for_under_crown_shade() {
    let world = ground(|_| SOIL);
    let run = |shade: f64| {
        let mut c = base(shade);
        open(c.species_mut(TURF), 24, 8, 1.0, 1.0, 1);
        open(c.species_mut(CUSHION), 12, 4, 1.0, 1.0, 4);
        found(&world, c)
    };
    let (_, unshaded) = run(0.0);
    for sp in [TURF, CUSHION] {
        let placed = of(&unshaded, sp);
        assert!(
            placed.iter().enumerate().any(|(i, &a)| placed[i + 1..].iter().any(|&b| touching(a, b))),
            "fixture: with no shade the {} colonies sit on touching faces: {placed:?}",
            sp.name()
        );
    }
    let (seeded, stands) = run(0.6);
    let (t, k) = (TURF.index(), CUSHION.index());
    assert_eq!(seeded.asked_by_species[t], 24, "the turf asks for 24 of its 256 faces");
    let cushion_asked = (seeded.pool_by_species[k] as f64 * 12.0 / FACES).round() as usize;
    assert!(cushion_asked > 0, "fixture: the cushion has free faces left");
    assert_eq!(seeded.asked_by_species[k], cushion_asked, "the cushion asks on its free faces");
    for sp in [TURF, CUSHION] {
        let placed = of(&stands, sp);
        let i = sp.index();
        assert_eq!(placed.len(), seeded.asked_by_species[i], "{}: placed vs asked", sp.name());
        assert_eq!(seeded.stands_by_species[i], placed.len(), "{}: the count is the stands", sp.name());
        for (n, &a) in placed.iter().enumerate() {
            for &b in &placed[n + 1..] {
                assert!(!touching(a, b), "{}: founders {a:?} and {b:?} touch under the shade", sp.name());
            }
        }
    }
}

/// **A species' founders come in groups of its colony size, under the shade too.** The
/// cushion alone, 12 founders in colonies of 4, spread over the strip: three groups of
/// four, each founder within two faces of another of its group on each axis (corner to
/// corner, or one face between, where the shade keeps them off each other's sides), the
/// groups apart.
///
/// Catches: a refused face replaced by a far one (a group split); colonies run together;
/// the colony size ignored once a face is refused.
#[test]
fn the_cushions_founders_form_groups_of_its_colony_size() {
    let world = ground(|_| SOIL);
    let mut c = base(0.6);
    open(c.species_mut(CUSHION), 12, 4, 1.0, 1.0, 4);
    let (seeded, stands) = found(&world, c);
    let placed = of(&stands, CUSHION);
    assert_eq!(seeded.asked_by_species[CUSHION.index()], 12, "fixture: 12 asked");
    assert_eq!(placed.len(), 12, "placed: {placed:?}");
    let groups = groups(&placed);
    let sizes: Vec<usize> = groups.iter().map(Vec::len).collect();
    assert_eq!(sizes, [4, 4, 4], "groups of four: {placed:?}");
}

/// **The thin-soil gate still decides the cushion's habitat, under the shade.** Half the
/// strip deep soil (x < 32), half cracks. Under a limit of 0.3 its 128 crack faces are its
/// habitat and every founder stands on one, all 8 asked of them placed; with no limit (1.0)
/// all 256 faces are, and founders also take deep soil.
///
/// Catches: a replacement face drawn from outside the species' habitat (deep soil under
/// the gate); the gate dropped from the seeder's suitability.
#[test]
fn replacements_keep_to_the_thin_soil_gate() {
    let world = ground(|x| if x < WIDTH / 2 { SOIL } else { CRACK });
    for (limit, eligible) in [(0.3, 128usize), (1.0, 256)] {
        let mut c = base(0.6);
        open(c.species_mut(CUSHION), 0, 4, 1.0, limit, 4);
        c.species_mut(CUSHION).founder_per_m2 = 8.0 / eligible as f64;
        let (seeded, stands) = found(&world, c);
        let placed = of(&stands, CUSHION);
        let i = CUSHION.index();
        assert_eq!(seeded.eligible_by_species[i], eligible, "limit {limit}: habitat");
        assert_eq!(seeded.asked_by_species[i], 8, "limit {limit}: asked");
        assert_eq!(placed.len(), 8, "limit {limit}: placed {placed:?}");
        if limit < 1.0 {
            assert!(placed.iter().all(|s| s.x >= WIDTH / 2), "a founder on deep soil under the gate: {placed:?}");
        } else {
            assert!(placed.iter().any(|s| s.x < WIDTH / 2), "no founder on deep soil with no gate: {placed:?}");
        }
    }
}

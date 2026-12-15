//! **Root water** (Wrysk 2026-12-14, `design/flora.md` "How close plants stand"): income
//! follows the water a plant got, roots grow with the plant, and the bigger plant drinks
//! first. Each expectation is worked from the rule on a hand-built field, not read off a run.

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, DT, Material, World};

use super::{Drink, RootGeometry, Target, drink, drinkable_m3, root_dims};
use crate::{Command, Flora, FloraConfig, Species, StandStore};

const VOXEL_M: f64 = 0.125;
const FACE_Y: u32 = 4;

/// `width x depth` soil columns at field capacity up to `FACE_Y`, open sky, no rain.
fn field(width: u32, depth: u32) -> World {
    let mut w = World::empty(VoxelConfig {
        width,
        height: 40,
        depth,
        voxel_m: VOXEL_M,
        seed: 3,
        rain_m_per_s: 0.0,
        ..VoxelConfig::default()
    });
    let pore = cubarium_voxel::Materials::DEFAULT.field_capacity(Material::Soil);
    let cap = w.config().materials.pore_capacity(Material::Soil) * w.config().voxel_volume();
    for x in 0..i64::from(width) {
        for z in 0..depth {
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

fn plant(flora: &mut Flora, world: &World, x: u32, z: u32, species: Species, wood: f64) {
    assert!(flora.apply(world, Command::Seed { x: x.into(), z, species, wood }));
}

fn old(c: &mut FloraConfig) {
    (c.income_follows_drink, c.roots_grow, c.bigger_drinks_first) = (false, false, false);
}

fn bits(d: &[Drink]) -> Vec<[u64; 5]> {
    d.iter()
        .map(|d| [d.moisture.to_bits(), d.taken_m3.to_bits(), d.saturated.to_bits(), d.darkness.to_bits(), d.available.to_bits()])
        .collect()
}

fn near(got: f64, want: f64, what: &str) {
    assert!((got - want).abs() <= 1e-9 * want.abs(), "{what}: got {got:e}, want {want:e}");
}

#[test]
fn the_decided_rule_is_the_default() {
    let c = FloraConfig::default();
    assert!(c.income_follows_drink && c.roots_grow && c.bigger_drinks_first);
}

/// **Roots grow with the plant.** At this cell size a lanternberry's box is 2 columns either
/// side and 6 rows deep. A seedling's crown is capped at 0.125 m of its grown 0.4375 m,
/// `f = 2/7`: radius `2 · 2/7 = 0.57`, depth `6 · 2/7 = 1.71`, to the nearest voxel `(2, 1)`.
/// Grown, `f = 1`: the whole box. A grown vaulttree has its whole box too. Off, the seedling
/// has the whole box. On the field (soil rows 1 to 4 under the support) the seedling's box is
/// 3 x 3 x 2 cells, the grown one's 5 x 5 x 4.
#[test]
fn a_seedlings_root_box_is_smaller_than_its_grown_selfs() {
    let world = field(12, 12);
    let mut c = quiet();
    let sp = Species::Lanternberry;
    assert_eq!((c.species(sp).rooting_depth, c.species(sp).rooting_radius), (6, 2), "fixture: the box at 0.125 m");
    assert_eq!(c.species(sp).crown_radius_m_at(0.1 * c.species(sp).wood_max), 0.125, "fixture: the seedling's cap");
    assert_eq!(c.species(sp).crown_radius_m_at(c.species(sp).wood_max), 0.4375, "fixture: the grown crown");
    let wood_max = c.species(sp).wood_max;
    let mut flora = Flora::new(c.clone());
    plant(&mut flora, &world, 3, 3, sp, 0.1 * wood_max);
    plant(&mut flora, &world, 8, 8, sp, wood_max);
    plant(&mut flora, &world, 3, 9, Species::Vaulttree, c.species(Species::Vaulttree).wood_max);
    let at = |x: u32, z: u32| *flora.stands.iter().find(|s| s.site.x == x && s.site.z == z).unwrap();
    let (seedling, grown, tree) = (at(3, 3), at(8, 8), at(3, 9));
    assert_eq!(root_dims(&c, &seedling), (2, 1));
    assert_eq!(root_dims(&c, &grown), (6, 2));
    let vt = c.species(Species::Vaulttree);
    assert_eq!(root_dims(&c, &tree), (vt.rooting_depth, vt.rooting_radius));
    let view = world.view();
    let mut roots = RootGeometry::default();
    let stands = StandStore::from(vec![seedling, grown]);
    roots.sync(&view, &c, &stands, &[0, 1]);
    assert_eq!(roots.boxes[0].cells.len(), 18);
    assert_eq!(roots.boxes[1].cells.len(), 100);
    old(&mut c);
    assert_eq!(root_dims(&c, &seedling), (6, 2));
}

/// **A plant alone on wet soil drinks and earns as before.** Every voxel of its box gives all
/// it asked, so what it got is what it asked and `μ` is the soil's: the decided rule and the
/// rule before it give the same drink to the bit.
#[test]
fn a_lone_plant_on_wet_soil_drinks_and_earns_as_before() {
    let world = field(12, 12);
    let sp = Species::Lanternberry;
    let mut out = Vec::new();
    for decided in [true, false] {
        let mut c = quiet();
        if !decided {
            old(&mut c);
        }
        let wood = c.species(sp).wood_max;
        let mut flora = Flora::new(c);
        plant(&mut flora, &world, 6, 6, sp, wood);
        let mut w = world.clone();
        out.push(drink(&mut flora, &mut Target::Now(&mut w), 1, DT));
    }
    assert!(out[0][0].moisture > 0.0 && out[0][0].taken_m3 > 0.0, "fixture: it drank");
    assert_eq!(bits(&out[0]), bits(&out[1]));
}

/// **Income follows the water got.** A lone grown plant asked far more than its box holds
/// (a long step): each voxel gives what it holds, so it gets the box's water whatever it
/// asked, and its `μ` is the soil's times `got / asked`. The ask is proportional to the
/// step, so doubling the step halves `μ`; off, `μ` stays the soil's.
#[test]
fn income_follows_the_water_a_plant_got() {
    let world = field(12, 12);
    let sp = Species::Lanternberry;
    let run = |decided: bool, dt: f64| -> Drink {
        let mut c = quiet();
        c.income_follows_drink = decided;
        let wood = c.species(sp).wood_max;
        let mut flora = Flora::new(c);
        plant(&mut flora, &world, 6, 6, sp, wood);
        let mut w = world.clone();
        drink(&mut flora, &mut Target::Now(&mut w), 1, dt)[0]
    };
    let (long, longer) = (1e7, 2e7);
    let soil = run(false, long);
    assert_eq!(soil.moisture.to_bits(), run(false, longer).moisture.to_bits());
    let (a, b) = (run(true, long), run(true, longer));
    near(a.taken_m3, b.taken_m3, "the box's water, whatever the ask");
    assert!(a.moisture < 0.5 * soil.moisture, "fixture: the ask overbooks the box ({} of {})", a.moisture, soil.moisture);
    near(a.moisture, 2.0 * b.moisture, "twice the ask, half the share got");
}

/// **The bigger plant drinks first.** Two lanternberries side by side, the left grown, the
/// right at 60 % of its wood, each with a box of radius 1 and depth 3 at every size (the
/// roots' growth is the test above): the boxes share two of their three columns' rows, 18 voxels.
/// A long step makes every voxel short. The bigger takes its fill in every voxel it reaches
/// (all its box's water); the smaller gets the rest, nothing in the shared voxels: only its
/// own column's water. Off, the shared voxels split in the ratio of the asks.
#[test]
fn the_bigger_plant_takes_its_fill_first_and_the_smaller_gets_the_rest() {
    let world = field(12, 12);
    let sp = Species::Lanternberry;
    let run = |bigger_first: bool| -> (Vec<Drink>, f64, f64) {
        let mut c = quiet();
        c.roots_grow = false;
        c.bigger_drinks_first = bigger_first;
        (c.species_mut(sp).rooting_radius, c.species_mut(sp).rooting_depth) = (1, 3);
        let wood = c.species(sp).wood_max;
        let mut flora = Flora::new(c);
        plant(&mut flora, &world, 5, 6, sp, wood);
        plant(&mut flora, &world, 6, 6, sp, 0.6 * wood);
        assert!(flora.stands[0].site.x == 5 && flora.stands[1].site.x == 6, "fixture: stand order");
        // What each box holds above wilting, read before the drink.
        let view = world.view();
        let sum = |xs: std::ops::RangeInclusive<i64>| -> f64 {
            let mut s = 0.0;
            for x in xs {
                for z in 5..=7 {
                    for y in 2..=FACE_Y {
                        s += drinkable_m3(&view, world.config().index(x, y, z));
                    }
                }
            }
            s
        };
        let (big_box, small_own) = (sum(4..=6), sum(7..=7));
        let mut w = world.clone();
        (drink(&mut flora, &mut Target::Now(&mut w), 1, 1e7), big_box, small_own)
    };
    let (got, big_box, small_own) = run(true);
    near(got[0].taken_m3, big_box, "the bigger: every voxel it reaches");
    near(got[1].taken_m3, small_own, "the smaller: its own column only");
    let (split, ..) = run(false);
    assert!(split[1].taken_m3 > 1.1 * small_own, "off, the smaller shares the shared voxels");
    near(split[0].taken_m3 + split[1].taken_m3, got[0].taken_m3 + got[1].taken_m3, "the same water either way");
}

/// **1 and 4 threads give the same bytes**: a field planted on every column with woods that
/// differ, so most voxels are shared, a long step so most are short; over a thousand stands
/// and three bands, so the read, the order and the split all run in pieces.
#[test]
fn one_and_four_threads_give_the_same_bytes() {
    let world = field(48, 24);
    let mut c = quiet();
    let mut flora = Flora::new(c.clone());
    let species = [Species::Lanternberry, Species::Bloomcrown, Species::Umbrellafrond, Species::Vaulttree];
    let mut k = 0u64;
    for z in 0..24 {
        for x in 0..48 {
            k = k.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            let sp = species[(k >> 33) as usize % species.len()];
            let sc = c.species(sp);
            let t = ((k >> 11) % 1000) as f64 / 1000.0;
            plant(&mut flora, &world, x, z, sp, sc.alive_min + t * (sc.wood_max - sc.alive_min));
        }
    }
    assert!(flora.stands.len() > 1000, "fixture: {} stands", flora.stands.len());
    let run = |flora: &Flora, threads: usize| {
        let (mut f, mut w) = (flora.clone(), world.clone());
        let out = bits(&drink(&mut f, &mut Target::Now(&mut w), threads, 1e6));
        let pores: Vec<u64> = (0..w.config().cells()).map(|i| w.view().pore(i).to_bits()).collect();
        (out, pores, f.ledger.transpired_m3.to_bits())
    };
    let one = run(&flora, 1);
    assert_eq!(one, run(&flora, 4));
    old(&mut c);
    let mut before = flora.clone();
    before.config = c;
    assert_ne!(one.0, run(&before, 1).0, "fixture: the decided rule changed the drink");
}

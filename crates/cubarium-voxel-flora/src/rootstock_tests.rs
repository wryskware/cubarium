//! **The reed's rootstock** (REED-ROOTSTOCK, Wrysk 2026-12-08;
//! `design/lake-drawdown-plan-2026-12-08.md` item 5): for a species with
//! [`SpeciesConfig::rootstock_after_s`], no standing water and too much water end the
//! foliage, not the stand; a stand without foliage costs `cure_upkeep` of its maintenance;
//! its reserve pays for the new shoots; and its runners lay dormant rootstock on the lake
//! bed, not on dry land off it. A child of `step`.
//!
//! Every expectation is read from the config or set by the test: no tuned number is pinned.
//!
//! The bank, one column deep at the reference voxel (0.25 m), bedrock under all of it:
//!
//! ```text
//! x:      0     1     2      3        4
//!       wall  face  face   face     wall
//!             y 2   y 2    y 1      (to y 6)
//!             dry   dry    3 cells
//!                          of water (0.75 m)
//! ```
//!
//! Face 2 (the donor's) is dry but has the pool beside it: in its band. Face 1 is dry with
//! nothing beside it: out of band, dry mud. Face 3 is under 0.75 m: out of band, too deep
//! for the reed's shoots (`drown_depth_m` 0.5) and within its rootstock depth.

use super::*;
use crate::{Command, Flora, FloraConfig, Ground, Species, Stand};
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};

const REED: Species = Species::Siphonreed;

const DRY: Site = Site { x: 1, y: 2, z: 0 };
const BANK: Site = Site { x: 2, y: 2, z: 0 };
const DEEP: Site = Site { x: 3, y: 1, z: 0 };

fn bank() -> World {
    let mut w = World::empty(VoxelConfig {
        width: 5,
        height: 10,
        depth: 1,
        voxel_m: 0.25,
        seed: 7,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        ..VoxelConfig::default()
    });
    let set = |w: &mut World, x: i64, y: u32, material: Material| {
        w.apply(WorldCommand::SetMaterial { x, y, z: 0, material });
    };
    for x in 0..5i64 {
        set(&mut w, x, 0, Material::Bedrock);
    }
    for y in 1..=6 {
        set(&mut w, 0, y, Material::Rock);
        set(&mut w, 4, y, Material::Rock);
    }
    for x in [1i64, 2] {
        for y in 1..=2 {
            set(&mut w, x, y, Material::Soil);
        }
    }
    set(&mut w, 3, 1, Material::Soil);
    let cell = w.config().voxel_volume();
    for y in 2..=4 {
        w.apply(WorldCommand::AddWater { x: 3, y, z: 0, volume_m3: cell });
    }
    w
}

/// The default table with the temperature factor off and nothing reproducing.
fn config() -> FloraConfig {
    let mut c = FloraConfig::default();
    c.upkeep_q10 = 1.0;
    c.species_mut(REED).propagule_rate = 0.0;
    // The reed's upkeep before the light rule (2026-12-14): its dormancy (a tenth of that
    // upkeep, REED-ROOTSTOCK) was set to outlast the hold on it, which these tests test.
    c.species_mut(REED).maintenance = crate::registry::retired_maintenance(REED).unwrap();
    c
}

fn day() -> Climate {
    Climate { daylight: 1.0, upkeep: 1.0, night: 1.0, to_dawn_s: None, draw_key: 0, dt: crate::DT }
}

/// A full-grown reed founder on `site` (full foliage and reserve), cloned out with a
/// mineral-rich ground slot.
fn reed(config: &FloraConfig, world: &World, site: Site) -> (Stand, Ground) {
    let mut flora = Flora::new(config.clone());
    let wood = config.species(REED).wood_max;
    assert!(flora.apply(world, Command::SeedOnFace { site, species: REED, wood }));
    (flora.stands[0], Ground::new(site, 1.0e3))
}

/// What the drink hands a reed on `site`: its band read, and no income out of it.
fn drink_at(world: &World, site: Site, sc: &SpeciesConfig) -> Drink {
    let out = !in_water_band(&world.view(), site, sc);
    Drink { moisture: if out { 0.0 } else { 1.0 }, available: 1.0, out_of_band: out, ..Drink::default() }
}

fn tick(config: &FloraConfig, s: &mut Stand, g: &mut Ground, d: Drink) -> (Option<DeathCause>, Booked) {
    let mut book = Booked::default();
    let cause = grow_stand_cause(config, s, g, 1.0, day(), d, Substrate::default(), &mut book);
    (cause, book)
}

#[test]
fn the_fixture_puts_each_face_where_it_says() {
    let world = bank();
    let view = world.view();
    let sc = config().species(REED).clone();
    for s in [DRY, BANK, DEEP] {
        assert!(view.is_support(i64::from(s.x), s.y, s.z), "{s:?} is a face");
    }
    assert!(in_water_band(&view, BANK, &sc), "the bank has the pool beside it");
    assert!(!in_water_band(&view, DRY, &sc), "the dry face has no water on or beside it");
    let deep = view.water_depth_m(3, 1, 0);
    assert!(deep > sc.drown_depth_m && deep <= sc.rootstock_depth_m, "deep face under {deep} m");
    assert!(!in_water_band(&view, DEEP, &sc), "too deep for the shoots");
}

/// Out of its band for `rootstock_after_s` a reed's shoots die back (`cure_shed` of its
/// foliage to the litter) and it lives on, dormant, on dry mud and under deep water alike.
#[test]
fn a_reed_out_of_its_water_loses_its_shoots_and_lives() {
    let config = config();
    let world = bank();
    let sc = config.species(REED).clone();
    assert!(sc.rootstock_after_s > 0.0 && sc.cure_shed > 0.0, "the reed has a rootstock");
    let hold = (sc.rootstock_after_s / crate::DT).ceil() as u64;
    for site in [DRY, DEEP] {
        let (mut s, mut g) = reed(&config, &world, site);
        let p0 = s.foliage;
        let d = drink_at(&world, site, &sc);
        assert!(d.out_of_band, "{site:?}");
        for t in 1..hold {
            let (cause, book) = tick(&config, &mut s, &mut g, d);
            assert!(cause.is_none() && !s.cured && !book.cured, "{site:?}: green until the hold, tick {t}");
        }
        let (cause, book) = tick(&config, &mut s, &mut g, d);
        assert!(cause.is_none(), "{site:?}: alive");
        assert!(s.cured && book.cured, "{site:?}: died back at the hold");
        let kept = (1.0 - sc.cure_shed) * p0;
        assert!(s.foliage <= kept + 1e-12 * p0, "{site:?}: foliage {} vs at most {kept}", s.foliage);
        assert!(book.cure_shed > 0.0 && g.litter > 0.0, "{site:?}: the shoots went to the litter");
        for _ in 0..hold {
            assert!(tick(&config, &mut s, &mut g, d).0.is_none(), "{site:?}: the rootstock lives");
        }
        assert!(s.cured && s.wood == sc.wood_max, "{site:?}: still dormant, its wood paid for");
    }
}

/// Deep water drowns a stand of a species without a rootstock, and not the reed.
#[test]
fn deep_water_does_not_drown_the_rootstock() {
    let world = bank();
    let survivors = |config: FloraConfig| {
        let mut flora = Flora::new(config);
        let wood = flora.config.species(REED).wood_max;
        assert!(flora.apply(&world, Command::SeedOnFace { site: DEEP, species: REED, wood }));
        drown(&mut flora, &world, 1, &Active::all());
        flora.stands.len()
    };
    assert_eq!(survivors(config()), 1, "the reed's rootstock outlives deep water");
    let mut none = config();
    none.species_mut(REED).rootstock_after_s = 0.0;
    assert_eq!(survivors(none), 0, "the same reed with no rootstock drowns");
}

/// A dormant stand pays `cure_upkeep` of its maintenance (temperature and night factors
/// included) out of its reserve, and nothing else moves.
#[test]
fn a_dormant_rootstock_pays_its_reduced_upkeep_from_its_reserve() {
    let config = config();
    let world = bank();
    let sc = config.species(REED).clone();
    let (mut s, mut g) = reed(&config, &world, DRY);
    s.cured = true;
    s.foliage = 0.0;
    s.layer_stock = [0.0; crate::MAX_FOLIAGE_LAYERS];
    let d = drink_at(&world, DRY, &sc);
    let (q0, w0) = (s.reserve, s.wood);
    let climate = Climate { upkeep: 0.8, night: 0.5, ..day() };
    let mut book = Booked::default();
    let cause = grow_stand_cause(&config, &mut s, &mut g, 1.0, climate, d, Substrate::default(), &mut book);
    assert!(cause.is_none() && s.cured);
    let want = sc.maintenance * 0.8 * 0.5 * sc.cure_upkeep * w0 * crate::DT;
    // To the reserve's own rounding: the spend is a few millionths of it.
    assert!(((q0 - s.reserve) - want).abs() <= 1e-12 * q0, "spent {} want {want}", q0 - s.reserve);
    assert_eq!((s.wood, s.foliage, book.fixed), (w0, 0.0, 0.0), "no income, no growth, no dieback");
}

/// Its reserve gone, a dormant rootstock's wood pays and it dies when that runs out.
#[test]
fn a_rootstock_that_runs_out_of_reserve_dies() {
    let config = config();
    let world = bank();
    let sc = config.species(REED).clone();
    let (mut s, mut g) = reed(&config, &world, DRY);
    s.cured = true;
    s.foliage = 0.0;
    s.layer_stock = [0.0; crate::MAX_FOLIAGE_LAYERS];
    s.reserve = 0.0;
    s.wood = sc.alive_min * 1.000_001;
    let d = drink_at(&world, DRY, &sc);
    let mut died = None;
    for _ in 0..1_000_000 {
        if let (Some(c), _) = tick(&config, &mut s, &mut g, d) {
            died = Some(c);
            break;
        }
    }
    assert_eq!(died, Some(DeathCause::Drought), "it starves on its stores");
}

/// A dormant reed whose water is back in its band wakes at once and its reserve pays for
/// new shoots (the reflush, by day); a green one in its band keeps its clock at zero.
#[test]
fn a_dormant_reed_sprouts_from_its_reserve_when_the_water_is_right() {
    let config = config();
    let world = bank();
    let sc = config.species(REED).clone();
    let (mut s, mut g) = reed(&config, &world, BANK);
    s.cured = true;
    s.dry_s = 123.0;
    s.foliage = 0.0;
    s.layer_stock = [0.0; crate::MAX_FOLIAGE_LAYERS];
    let q0 = s.reserve;
    let d = drink_at(&world, BANK, &sc);
    assert!(!d.out_of_band);
    let (cause, book) = tick(&config, &mut s, &mut g, d);
    assert!(cause.is_none() && book.woke && !s.cured && s.dry_s == 0.0, "it wakes");
    assert!(s.foliage > 0.0, "new shoots");
    assert!(s.reserve < q0, "paid from the reserve: {} -> {}", q0, s.reserve);
    // With no income (the first tick's shoots earn nothing yet: foliage was 0), every shoot
    // came out of the reserve at its construction cost, beside the tick's upkeep.
    assert_eq!(book.fixed, 0.0);
    let paid = (1.0 + sc.build) * book.built + sc.maintenance * s.wood * crate::DT;
    assert!(((q0 - s.reserve) - paid).abs() <= 1e-9 * q0, "spent {} want {paid}", q0 - s.reserve);
    // A green reed in its band never starts its clock.
    let (_, _) = tick(&config, &mut s, &mut g, d);
    assert_eq!(s.dry_s, 0.0);
}

/// The full plant step: a reed on dry mud and one under deep water both end up dormant
/// and alive (the drink reads their band, the drowning pass spares them), and the bank's
/// reed in its band stays green.
#[test]
fn in_the_plant_step_dry_and_drowned_reeds_go_dormant_and_the_banked_one_stays_green() {
    let mut config = config();
    config.species_mut(REED).rootstock_after_s = 1.0;
    let mut world = bank();
    let mut flora = Flora::new(config);
    let wood = flora.config.species(REED).wood_max;
    for site in [DRY, BANK, DEEP] {
        assert!(flora.apply(&world, Command::SeedOnFace { site, species: REED, wood }));
    }
    for _ in 0..(10 * cubarium_voxel::TICK_HZ) {
        flora.step(&mut world);
    }
    let at = |site: Site| *flora.stands.iter().find(|s| s.site == site).expect("alive");
    for site in [DRY, DEEP] {
        let s = at(site);
        assert!(s.cured && s.foliage == 0.0, "{site:?} dormant: {s:?}");
    }
    assert!(!at(BANK).cured && at(BANK).foliage > 0.0, "the bank's reed is green");
}

/// A green donor on the bank sends its runner onto the lake bed out of its band, laid
/// dormant (its leaf share kept as reserve), and not onto dry land off the bed.
#[test]
fn a_runner_lays_rootstock_on_the_lake_bed_and_not_on_dry_land_off_it() {
    let world = bank();
    // `bed`: the lake bed's faces; the one that receives the runner, if any.
    let run = |bed: &[Site]| -> Option<Stand> {
        let mut c = config();
        let sc = c.species_mut(REED);
        sc.clonal_share = 1.0;
        let package = crate::seeds::package_of(sc);
        let mut flora = Flora::new(c);
        let wood = flora.config.species(REED).wood_max;
        assert!(flora.apply(&world, Command::SeedOnFace { site: BANK, species: REED, wood }));
        flora.stands[0].parcel = package;
        flora.lake_bed = Some(crate::seeds::LakeBed::with_faces(&world, bed));
        flora.tick = cubarium_voxel::ticks_at_least_one(1.0);
        crate::seeds::propagate(&mut flora, &world, 1.0, 1, &Active::all());
        let born: Vec<Stand> = flora.stands.iter().copied().filter(|s| s.site != BANK).collect();
        assert!(born.len() <= 1);
        born.first().copied()
    };
    assert!(run(&[]).is_none(), "no bed: neither the dry face nor the deep one takes a runner");
    for face in [DRY, DEEP] {
        let d = run(&[face]).unwrap_or_else(|| panic!("the bed's {face:?} takes the runner"));
        assert_eq!(d.site, face, "only the bed's face, never the dry land off it");
        let sc = config().species(REED).clone();
        let (w, p, q) = crate::seeds::newborn_stocks(&sc, crate::seeds::package_of(&sc));
        assert!(d.cured && d.foliage == 0.0 && d.support.is_none(), "{face:?}: laid dormant: {d:?}");
        assert_eq!(d.wood, w);
        assert!((d.reserve - (p + q)).abs() <= 1e-15, "{face:?}: the leaf share kept as reserve");
    }
    // Beyond the rootstock depth the deep bed takes nothing.
    let mut shallow = config();
    shallow.species_mut(REED).rootstock_depth_m = 0.6;
    let view = world.view();
    let bed = crate::seeds::LakeBed::with_faces(&world, &[DEEP]);
    assert!(!crate::seeds::lays_rootstock(&view, Some(&bed), DEEP, shallow.species(REED)));
    assert!(crate::seeds::lays_rootstock(&view, Some(&bed), DEEP, config().species(REED)));
}

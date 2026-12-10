//! **FRUIT-RAIN: a stand sets its crop only on watered roots** (Wrysk 2026-12-10, card
//! 20261210-w8bbb A; brief `/build/scratch/ECO-REBALANCE/fruit-rain/brief.md`). When a crop
//! sets, its size is the set it would have made times a ramp over the root box's mean
//! available water, nothing at or below `fruit_dry_water`, all at or above `fruit_wet_water`;
//! a stand too dry to set any rests as after a crop, and the reserve it did not spend stays
//! in its reserve.
//!
//! Every expected value is read from the config or from the same stand with the rule off
//! (both thresholds 0): no tuned number is pinned. A child of `step`, so a case grows one
//! stand one tick with a root read it builds by hand; the ledger case runs the world step.

use super::*;
use crate::study::{Start, start_stand};
use crate::{Command, CropPhase, Flora, FloraConfig, Ground, Species, Stand};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, Materials, World};

/// Full sun, mid-day: the set crop starts making its fruit this tick.
fn day() -> Climate {
    Climate { daylight: 1.0, upkeep: 1.0, night: 1.0, to_dawn_s: None, draw_key: 7, dt: crate::DT }
}

/// An adult of `species` whose crop sets this tick (its flowers close now; one with no
/// flowering stage sets at once from idle), with a reserve that pays any crop.
fn ready(config: &FloraConfig, species: Species) -> (Stand, Ground) {
    let sc = config.species(species);
    let mut s = start_stand(config, species, Start::Adult);
    assert!(s.profile_stage >= 1, "fixture: an adult");
    s.reserve = sc.reserve_cap * s.wood;
    s.fruit = 0.0;
    s.nectar = 0.0;
    s.fruit_rest_s = 0.0;
    s.crop = if sc.flower_s > 0.0 {
        crate::Crop { phase: CropPhase::Flower, flower_left_s: 0.5 * crate::DT, visits: 1, to_make: 0.0 }
    } else {
        crate::Crop::default()
    };
    (s, Ground::new(s.site, 1.0))
}

/// One tick with the root box at `available` (the moisture ramp held at 1 in every arm, so
/// only the set's water read differs): the stand after, and its books.
fn tick(config: &FloraConfig, species: Species, available: f64) -> (Stand, Booked) {
    let (mut s, mut g) = ready(config, species);
    let drink = Drink { moisture: 1.0, available, ..Drink::default() };
    let mut book = Booked::default();
    let died = grow_stand(config, &mut s, &mut g, 1.0, day(), drink, Substrate::default(), &mut book);
    assert!(!died, "fixture: the stand lives");
    (s, book)
}

fn off(config: &FloraConfig) -> FloraConfig {
    let mut c = config.clone();
    for sp in Species::ALL {
        let sc = c.species_mut(sp);
        sc.fruit_dry_water = 0.0;
        sc.fruit_wet_water = 0.0;
    }
    c
}

/// The fruiting species: one with flowers (lanternberry, bloomcrown) and one that sets at
/// once (vaulttree), whatever the shipped table says of each.
fn fruiting(c: &FloraConfig) -> Vec<Species> {
    let v: Vec<Species> = Species::ALL.into_iter().filter(|&sp| c.species(sp).fruit_per_s > 0.0 && c.species(sp).fruit_cap > 0.0).collect();
    assert!(v.iter().any(|&sp| c.species(sp).flower_s > 0.0), "fixture: a flowering fruiter");
    v
}

/// **Watered, dry and half-dry**: at `fruit_wet_water` the set is the set with the rule off;
/// at `fruit_dry_water` none sets, the crop is idle and rests, and the stand keeps the
/// reserve the watered stand spent on fruit this tick; half-way between sets half.
#[test]
fn a_stand_sets_by_its_root_water() {
    let c = FloraConfig::default();
    for sp in fruiting(&c) {
        let sc = c.species(sp);
        let (dry, wet) = (sc.fruit_dry_water, sc.fruit_wet_water);
        assert!(0.0 <= dry && dry < wet && wet <= 1.0, "{sp:?}: a ramp on the available-water scale");
        let (_, full) = tick(&off(&c), sp, wet);
        let full_set = full.crop_set.expect("with the rule off the crop sets").1;
        assert!(full_set > 0.0, "{sp:?}: fixture: a crop worth setting");

        let (watered, wb) = tick(&c, sp, wet);
        assert_eq!(wb.crop_set.map(|s| s.1), Some(full_set), "{sp:?}: watered sets as before");
        assert_eq!(watered.crop.phase, CropPhase::Fruit);

        let (above, ab) = tick(&c, sp, 1.0);
        assert_eq!(ab.crop_set.map(|s| s.1), Some(full_set), "{sp:?}: wetter still sets in full");
        assert_eq!(above.crop.phase, CropPhase::Fruit);

        let (dried, db) = tick(&c, sp, dry);
        assert!(db.crop_set.is_none(), "{sp:?}: dry sets nothing: {:?}", db.crop_set);
        assert_eq!(dried.crop.phase, CropPhase::Idle, "{sp:?}: the flowers drop");
        assert_eq!(dried.fruit, 0.0);
        assert_eq!(db.made, 0.0);
        if sc.fruit_rest_s > 0.0 {
            assert!(dried.fruit_rest_s > 0.0, "{sp:?}: a dry stand rests as after a crop");
        }
        // What the watered stand spent on fruit (the fruit and its respired overhead) the dry
        // one still holds.
        let spent = sc.fruit_cost.max(1.0) * wb.made;
        assert!(
            (dried.reserve - watered.reserve - spent).abs() <= 1e-12 * dried.reserve.max(1.0),
            "{sp:?}: kept {} against spent {spent}",
            dried.reserve - watered.reserve
        );

        let (_, bb) = tick(&c, sp, 0.0);
        assert!(bb.crop_set.is_none(), "{sp:?}: an empty box sets nothing");

        let (_, hb) = tick(&c, sp, 0.5 * (dry + wet));
        let half = hb.crop_set.expect("half-dry sets").1;
        assert!((half - 0.5 * full_set).abs() <= 1e-12 * full_set, "{sp:?}: half-dry sets half: {half} of {full_set}");
        let (_, qb) = tick(&c, sp, dry + 0.25 * (wet - dry));
        let quarter = qb.crop_set.expect("a quarter up sets").1;
        assert!((quarter - 0.25 * full_set).abs() <= 1e-12 * full_set, "{sp:?}: the ramp is linear");
    }
}

/// `width` soil columns at `available` water, one deep, 1 m voxels, open sky
/// (`cure_budget_tests`' slab).
fn slab(width: u32, available: f64) -> World {
    let mut w = World::empty(VoxelConfig { width, height: 8, depth: 1, voxel_m: 1.0, seed: 7, ..VoxelConfig::default() });
    let m = Materials::DEFAULT;
    let (wp, fc) = (m.wilting_point(Material::Soil), m.field_capacity(Material::Soil));
    let cap = m.pore_capacity(Material::Soil) * w.config().voxel_volume();
    for x in 0..i64::from(width) {
        for y in 1..=2u32 {
            w.apply(WorldCommand::AddWater { x, y, z: 0, volume_m3: (wp + available * (fc - wp)) * cap });
            w.apply(WorldCommand::SetMaterial { x, y, z: 0, material: Material::Soil });
        }
    }
    w
}

fn assert_conserved(flora: &Flora, when: &str) {
    let v = flora.view();
    let o = v.organic() - v.ledger.expected_organic();
    let n = v.mineral() - v.ledger.expected_mineral();
    let e = v.energy() - v.ledger.expected_energy();
    assert!(o.abs() <= 1e-9 * v.organic().max(1.0), "{when}: organic {o}");
    assert!(n.abs() <= 1e-9 * v.mineral().max(1.0), "{when}: mineral {n}");
    assert!(e.abs() <= 1e-9 * v.energy().max(1.0), "{when}: energy {e}");
}

/// **The ledgers close when a crop is not set**: a flowering lanternberry whose flowers
/// close on a slab well below `fruit_dry_water` sets nothing, and one on a wet slab sets;
/// every tick of both conserves organic matter, mineral and energy.
#[test]
fn the_ledgers_close_when_a_dry_stand_sets_no_crop() {
    let lb = Species::Lanternberry;
    let mut c = FloraConfig::default();
    for sp in Species::ALL {
        let s = c.species_mut(sp);
        s.seed_attrition_per_s = 0.0;
        s.propagule_rate = 0.0;
        s.burr_pickup = 0.0;
    }
    let sc = c.species(lb).clone();
    assert!(sc.flower_s > 0.0 && sc.fruit_dry_water > 0.0, "fixture: a flowering fruiter with a dry line");
    let mut sets = Vec::new();
    for available in [0.5 * sc.fruit_dry_water, 1.0] {
        let mut world = slab(3, available);
        let mut flora = Flora::new(c.clone());
        let site = Site { x: 1, y: 2, z: 0 };
        assert!(flora.apply(&world, Command::SeedOnFace { site, species: lb, wood: sc.wood_max }));
        let s = &mut flora.stands[0];
        assert!(s.profile_stage >= 1, "fixture: an adult");
        s.crop = crate::Crop { phase: CropPhase::Flower, flower_left_s: 2.5 * crate::DT, visits: 1, to_make: 0.0 };
        s.fruit_rest_s = 0.0;
        assert_conserved(&flora, "seeded");
        for k in 0..20 {
            flora.step(&mut world);
            assert_conserved(&flora, &format!("water {available}, tick {k}"));
        }
        let l = flora.view().ledger;
        sets.push(l.crops_set_by[lb.index()][0] + l.crops_set_by[lb.index()][1]);
    }
    assert_eq!(sets, vec![0, 1], "dry sets none, wet sets its crop");
}

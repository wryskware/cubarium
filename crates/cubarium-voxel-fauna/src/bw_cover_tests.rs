//! **BW-COVER, implementer's checks** (Wrysk 2026-11-04, "you can do your suggestion": larvae on
//! crowns only, plus cover in thick foliage): a crown's larvae hide in its foliage, so every
//! larva eater finds only `1 − cover` of them, cover rising with the crown's fullness.
//!
//! Mechanism only: every cover knob a test leans on is set explicitly; no default is pinned.

use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::{Command as FloraCommand, Flora, FloraConfig, Site, Species as Plant};

use crate::larva::{Cohort, LarvaHost};
use crate::{Fauna, FaunaConfig, Founder};

const BW: Founder = Founder::Bellwing;
const V: f64 = 0.25;
const HIDE: f64 = 0.8;

fn world() -> World {
    let mut w = World::empty(VoxelConfig {
        width: 32,
        height: 64,
        depth: 16,
        voxel_m: V,
        seed: 7,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        ..VoxelConfig::default()
    });
    let c = w.config().clone();
    let m = cubarium_voxel::Materials::DEFAULT;
    let cap = m.pore_capacity(Material::Soil) * c.voxel_volume();
    let fc = m.field_capacity(Material::Soil);
    for z in 0..c.depth {
        for x in 0..i64::from(c.width) {
            for y in 1..=2 {
                w.apply(WorldCommand::AddWater { x, y, z, volume_m3: fc * cap });
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    w
}

/// One full-grown, fruitless vaulttree at `x = 16, z = 8`.
fn tree(flora: &mut Flora, world: &World) -> (Site, u64) {
    let wood = flora.config().species(Plant::Vaulttree).wood_max;
    assert!(flora.apply(world, FloraCommand::Seed { x: 16, z: 8, species: Plant::Vaulttree, wood }));
    let fv = flora.view();
    let s = fv.stands.iter().find(|s| s.site.x == 16 && s.site.z == 8).expect("the stand");
    assert!(crate::larva::stand_hosts(&fv, s), "fixture: a crowned vaulttree hosts larvae");
    (s.site, s.id)
}

fn flora() -> Flora {
    let mut c = FloraConfig::default();
    c.vaulttree.fruit_per_s = 0.0;
    c.vaulttree.fruit_cap = 0.0;
    Flora::new(c)
}

/// No larval death or upkeep; cover `HIDE` on a full crown, curve exponent `shape`.
fn config(shape: f64) -> FaunaConfig {
    let mut c = crate::larva::insect_config();
    let f = &mut c.founders[BW.index()];
    let mut t = crate::larva::insect_life(f);
    t.death_per_s = 0.0;
    t.crowd_death_per_s = 0.0;
    t.cover_full = HIDE;
    t.cover_shape = shape;
    f.larva = Some(t);
    f.core.maintenance_per_s = 0.0;
    c
}

/// `n` hatched larvae well short of the emergence size (they stay on the host).
fn hatched(fauna: &Fauna, n: f64) -> Cohort {
    let sc = fauna.config().founder(BW).core;
    let organic = n * 2.0 * sc.reproduction.egg_organic;
    Cohort {
        count: n,
        organic,
        mineral: sc.n_tissue * organic,
        energy: sc.energy_density * organic,
        age_s: sc.reproduction.incubation_s + 1.0,
        unfed_s: 0.0,
        mother: None,
        dose: 0.0,
    }
}

fn turn(fauna: &mut Fauna, world: &World, flora: &mut Flora) {
    let t = fauna.config().founder(BW).larva.expect("table");
    let stride = cubarium_voxel::ticks_at_least_one(t.step_s);
    fauna.tick = (fauna.tick / stride + 1) * stride;
    let mut born = Vec::new();
    fauna.lane(|cx| crate::larva::step_field(cx, &world.view(), flora, &mut born));
    assert!(born.is_empty(), "fixture: nothing emerges");
}

fn fullness_now(flora: &Flora, id: u64) -> f64 {
    let fv = flora.view();
    let s = fv.stands.iter().find(|s| s.id == id).expect("the tree");
    crate::larva::crown_fullness(&fv, s)
}

/// A tree with 40 hatched larvae after one field step.
fn scene(shape: f64) -> (World, Flora, Fauna, LarvaHost, f64) {
    let world = world();
    let mut flora = flora();
    let (site, id) = tree(&mut flora, &world);
    let mut fauna = Fauna::new(config(shape));
    let c = hatched(&fauna, 40.0);
    fauna.introduce_larvae(BW, LarvaHost::Stand(id), site, None, c);
    turn(&mut fauna, &world, &mut flora);
    let full = fullness_now(&flora, id);
    (world, flora, fauna, LarvaHost::Stand(id), full)
}

#[test]
fn cover_is_zero_on_a_stripped_crown_and_cover_full_on_a_full_one_along_its_curve() {
    let mut t = config(2.0).founders[BW.index()].larva.unwrap();
    let c = |t: &crate::larva::Larva, f: f64| crate::larva::cover(t, f);
    assert_eq!(c(&t, 0.0), 0.0);
    assert!((c(&t, 1.0) - HIDE).abs() < 1e-12);
    assert!((c(&t, 0.5) - HIDE * 0.25).abs() < 1e-12, "shape 2: half a crown hides a quarter");
    assert!((c(&t, 2.0) - HIDE).abs() < 1e-12 && c(&t, f64::NAN) == 0.0, "fullness clamps to 0..1");
    t.cover_shape = 1.0;
    assert!((c(&t, 0.5) - HIDE * 0.5).abs() < 1e-12, "shape 1 is linear");
    t.cover_full = 0.0;
    assert_eq!(c(&t, 1.0), 0.0, "cover_full 0 hides nothing");
    let mut prev = -1.0;
    t.cover_full = HIDE;
    for k in 0..=20 {
        let v = c(&t, f64::from(k) / 20.0);
        assert!(v >= prev, "cover never falls as the crown fills");
        prev = v;
    }
}

#[test]
fn a_new_crown_host_has_cover_and_its_field_step_includes_the_leaf_eaten() {
    let world = world();
    let mut flora = flora();
    let (site, id) = tree(&mut flora, &world);
    let host = LarvaHost::Stand(id);
    let mut fauna = Fauna::new(config(2.0));
    let c = hatched(&fauna, 40.0);
    fauna.introduce_larvae_on(&flora, BW, host, site, None, c);
    let full = fullness_now(&flora, id);
    let t = fauna.config().founder(BW).larva.unwrap();
    let (seen, _) = crate::larva::visible(&fauna, host).unwrap();
    assert!((seen - c.count * (1.0 - crate::larva::cover(&t, full))).abs() < 1e-9);
    turn(&mut fauna, &world, &mut flora);
    let after = fullness_now(&flora, id);
    assert!(after < full, "fixture: the larvae ate leaf");
    assert_eq!(fauna.view().larvae.host(host).unwrap().crown_fullness, after);
}

#[test]
fn a_field_step_reads_the_host_crown_and_a_stripped_crown_hides_almost_nothing() {
    let (world, mut flora, mut fauna, host, full) = scene(2.0);
    assert!(full > 0.5, "fixture: a fresh full-grown crown is mostly full: {full}");
    let h = fauna.view().larvae.host(host).expect("the host").clone();
    assert!((h.crown_fullness - full).abs() < 1e-9, "the step read the crown it stood on");
    let t = fauna.config().founder(BW).larva.unwrap();
    let inc = fauna.config().founder(BW).core.reproduction.incubation_s;
    let (n, o) = h.hatched(inc);
    let (vn, vo) = crate::larva::visible(&fauna, host).expect("some larvae are found");
    let e = 1.0 - crate::larva::cover(&t, full);
    assert!((vn - e * n).abs() < 1e-9 && (vo - e * o).abs() < 1e-12, "an eater sees the exposed share");
    assert!(e < 0.6, "a full crown hides a good part of its larvae: exposed {e}");

    // Strip the crown to its floor: the next step reads it thin and the larvae are exposed.
    let site = h.site;
    let _ = flora.take_foliage_by_insects(site, 1.0e9);
    let thin = fullness_now(&flora, match host {
        LarvaHost::Stand(id) => id,
        LarvaHost::Vine(_) | LarvaHost::Field { .. } => unreachable!(),
    });
    assert!(thin < full * 0.5, "fixture: stripped: {thin} of {full}");
    turn(&mut fauna, &world, &mut flora);
    let h = fauna.view().larvae.host(host).expect("the host").clone();
    assert!((h.crown_fullness - thin).abs() < 1e-9);
    let (n, _) = h.hatched(inc);
    let (vn, _) = crate::larva::visible(&fauna, host).expect("found");
    assert!(vn / n > e, "a thin crown exposes more of its larvae than a full one");
}

#[test]
fn every_larva_eater_finds_only_the_exposed_share_and_the_take_is_booked_at_its_crown() {
    // Seedporter: a bite asking for everything takes only the exposed hatched tissue.
    let (_, _, mut fauna, host, full) = scene(2.0);
    let t = fauna.config().founder(BW).larva.unwrap();
    let e = 1.0 - crate::larva::cover(&t, full);
    let before = fauna.view().larvae.host(host).unwrap().organic();
    let (got, n) = fauna.lane(|cx| crate::larva::take_larvae(cx, host, 1.0e9)).expect("a bite");
    assert!((got.organic - e * before).abs() < 1e-9 * before.max(1.0), "seedporter: {} of {before}", got.organic);
    let l = fauna.view().ledger.larva;
    assert!((l.eaten_crown - n).abs() < 1e-9 && (l.eaten_crown_fullness - n * full).abs() < 1e-9);

    // Colony: a take of the whole host takes the exposed share of every cohort.
    let (_, _, mut fauna, host, _) = scene(2.0);
    let count = fauna.view().larvae.host(host).unwrap().count();
    fauna.lane(|cx| crate::larva::colony_take(cx, host, 1.0)).expect("a take");
    let left = fauna.view().larvae.host(host).map_or(0.0, |h| h.count());
    assert!((left - (1.0 - e) * count).abs() < 1e-9, "colony: {left} of {count} left");
    assert!((fauna.view().ledger.larva.eaten_colony - e * count).abs() < 1e-9);

    // Browser: a bite of all the foliage takes the exposed share of the larvae on it.
    let (_, _, mut fauna, host, _) = scene(2.0);
    let LarvaHost::Stand(id) = host else { unreachable!() };
    fauna.lane(|cx| crate::larva::browse_larvae(cx, id, 1.0)).expect("a bite");
    let left = fauna.view().larvae.host(host).map_or(0.0, |h| h.count());
    assert!((left - (1.0 - e) * count).abs() < 1e-9, "browser: {left} of {count} left");

    // No cover: every eater finds all of them (cover_full 0 is today's world without cover).
    let (_, _, mut fauna, host, _) = scene(2.0);
    fauna.config_mut().founders[BW.index()].larva.as_mut().unwrap().cover_full = 0.0;
    fauna.lane(|cx| crate::larva::colony_take(cx, host, 1.0));
    assert!(fauna.view().larvae.host(host).is_none(), "no cover: the colony takes the whole host");
}

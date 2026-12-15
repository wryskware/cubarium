//! MYC-FIELD's own checks of the mycelium ([`crate::mycelium`]): the books, the troop's sizes,
//! the save, the thread count, a flush on wet ground and none on dry. The independent tests of
//! package 1 are a separate pass.
//!
//! Fixture: a 16 x 16 torus at 0.125 m, bedrock under two rows of soil (the support face at
//! `y = 2`), the day clock off. Columns `x < 8` hold field capacity in their soil (wetness 1
//! for the glowcap's ramp), the rest are dry (wetness 0). Every face carries 3 g of litter.
//! The world's clock is moved by hand and never stepped, so the water holds still.

use crate::snapshot::{decode_in_world, encode};
use crate::{Deposit, DepositKind, Flora, FloraConfig, Site};
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, DT, Material, World};

const N: u32 = 16;
const V: f64 = 0.125;
const LITTER: f64 = 0.003;

fn world() -> World {
    let mut w = World::empty(VoxelConfig {
        width: N,
        height: 8,
        depth: N,
        voxel_m: V,
        seed: 23,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        ..VoxelConfig::default()
    });
    let fc = w.config().materials.field_capacity(Material::Soil) * w.config().materials.pore_capacity(Material::Soil) * w.config().voxel_volume();
    for z in 0..N {
        for x in 0..i64::from(N) {
            w.apply(WorldCommand::SetMaterial { x, y: 0, z, material: Material::Bedrock });
            for y in 1..=2 {
                if x < 8 {
                    w.apply(WorldCommand::AddWater { x, y, z, volume_m3: fc });
                }
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    w
}

fn site(x: u32, z: u32) -> Site {
    Site { x, y: 2, z }
}

/// Plant layer with no stands and slow litter rot, stepping every 40 ticks (2 s) in `slices`.
fn flora(w: &World, slices: u32) -> Flora {
    let mut c = FloraConfig::for_voxel_size(V);
    c.step_every = 40;
    c.step_every_2x = 40;
    c.step_every_3x = 40;
    c.plant_slices = slices;
    let mut f = Flora::in_world(w, c);
    for z in 0..N {
        for x in 0..N {
            assert!(f.deposit(site(x, z), Deposit { kind: DepositKind::Litter, organic: LITTER, mineral: 0.02 * LITTER, energy: 2.0 * LITTER }));
        }
    }
    f
}

fn run(f: &mut Flora, w: &mut World, seconds: f64, threads: usize) {
    let ticks = (seconds / DT).round() as u64;
    for _ in 0..ticks {
        w.advance_tick();
        f.step_clocked(w, threads);
    }
}

fn residuals(f: &Flora) -> [f64; 3] {
    let v = f.view();
    [v.organic() - v.ledger.expected_organic(), v.mineral() - v.ledger.expected_mineral(), v.energy() - v.ledger.expected_energy()]
}

/// Float noise on books of `stock` size: twelve digits.
fn close(a: f64, b: f64, stock: f64) -> bool {
    (a - b).abs() <= 1e-12 * stock.abs().max(1.0)
}

fn myc_total(f: &Flora) -> f64 {
    f.view().ground.iter().map(|g| g.myc).sum()
}

#[test]
fn healthiest_troop_is_one_two_four_four() {
    let c = crate::MyceliumConfig::default();
    assert_eq!(crate::cap_sizes(&c, c.troop_max_kg), vec![3, 2, 2, 1, 1, 1, 1, 0, 0, 0, 0]);
    // The smallest troop: a 23 cm cap and a 16 cm one.
    assert_eq!(crate::cap_sizes(&c, c.troop_min_kg), vec![2, 1]);
    // Under the smallest size: one button.
    assert_eq!(crate::cap_sizes(&c, 1e-4), vec![0]);
}

#[test]
fn no_network_changes_nothing_and_steps_nothing() {
    let mut w = world();
    let mut a = flora(&w, 1);
    run(&mut a, &mut w, 60.0, 1);
    assert!(a.view().network_ids().next().is_none());
    assert_eq!(myc_total(&a), 0.0);
    assert_eq!(a.view().ledger.myc_grown, 0.0);
}

#[test]
fn books_close_through_growth_spread_drying_and_a_flush() {
    let mut w = world();
    let mut f = flora(&w, 4);
    let wet = f.found_network(&w, site(3, 8)).expect("wet litter founds");
    let dry = f.found_network(&w, site(12, 8)).expect("dry litter founds");
    assert_ne!(wet, dry);
    let before = residuals(&f);
    let of = |f: &Flora, id: u32| f.view().ground.iter().filter(|g| g.net == id).map(|g| g.myc).sum::<f64>();
    let m0 = of(&f, wet);
    let founded = f.view().ground.iter().filter(|g| g.net == wet).count();
    run(&mut f, &mut w, 2.0 * 720.0, 2);
    let after = residuals(&f);
    for k in 0..3 {
        let stock = [f.view().organic(), f.view().mineral(), f.view().energy()][k];
        assert!(close(after[k], before[k], stock), "currency {k}: {before:?} -> {after:?}");
    }
    let v = f.view();
    // The wet network grew and spread; the dry one is gone and its id freed.
    assert!(of(&f, wet) > m0, "grew: {m0} -> {}", of(&f, wet));
    assert!(v.network(dry).is_none(), "the dry network died");
    let wet_faces = v.ground.iter().filter(|g| g.net == wet).count();
    assert!(wet_faces > founded, "spread past its founding disc: {founded} -> {wet_faces}");
    assert!(v.ground.iter().all(|g| (g.myc > 0.0) == (g.net != 0)), "myc > 0 exactly where net != 0");
    assert!(v.ledger.myc_uptake_by_pool[0] > 0.0);
    assert!(v.ledger.myc_fruited > 0.0);
}

#[test]
fn a_flush_on_wet_ground_and_none_on_dry() {
    let mut w = world();
    let mut f = flora(&w, 1);
    let wet = f.found_network(&w, site(3, 8)).unwrap();
    let dry = f.found_network(&w, site(12, 8)).unwrap();
    // Fill both stores to their caps by hand (booked as founded), so only the ground decides.
    for id in [wet, dry] {
        let cap = f.config.mycelium.store_cap(f.view().network_sums(id).unwrap().mass);
        let n = f.mycelium.networks[id as usize - 1].as_mut().unwrap();
        let add = cap - n.store.organic;
        n.store.organic += add;
        n.store.mineral += 0.045 * add;
        n.store.energy += 2.0 * add;
        f.ledger.seeded_organic_in += add;
        f.ledger.seeded_mineral_in += 0.045 * add;
        f.ledger.seeded_energy_in += 2.0 * add;
    }
    let wet_s = f.config.mycelium.flush_wet_s;
    run(&mut f, &mut w, wet_s - 6.0, 1);
    assert!(f.view().network(wet).unwrap().troop.is_none(), "not before flush_wet_s");
    run(&mut f, &mut w, 12.0, 1);
    let v = f.view();
    let tr = v.network(wet).unwrap().troop.as_ref().expect("a troop after flush_wet_s");
    assert!(tr.peak > 0.0);
    assert!(v.network(dry).is_none_or(|n| n.troop.is_none()), "none on dry ground");
    // Up within its rise: the caps drawn hold what the troop holds.
    let rise = f.config.mycelium.troop_rise_s;
    run(&mut f, &mut w, rise + 4.0, 1);
    let v = f.view();
    let tr = v.network(wet).unwrap().troop.as_ref().unwrap();
    assert!((tr.caps.organic - tr.peak).abs() < 1e-9 * tr.peak.max(1.0) || tr.caps.organic < tr.peak);
    let mut caps = Vec::new();
    v.troop_caps(&mut caps);
    assert!(!caps.is_empty());
    assert!(caps.iter().all(|c| c.net == wet && c.fill > 0.0));
    assert_eq!(v.troop_at(tr.site), Some(wet));
    assert!(v.edible_caps(wet) > 0.0);
}

#[test]
fn bites_are_booked_as_consumed() {
    let mut w = world();
    let mut f = flora(&w, 1);
    let id = f.found_network(&w, site(3, 3)).unwrap();
    run(&mut f, &mut w, 4.0, 1);
    let before = residuals(&f);
    let s = site(3, 3);
    let edible = f.view().edible_mycelium_at(s);
    assert!(edible > 0.0);
    let t = f.take_ground_mycelium(s, 1.0).expect("a bite");
    assert!((t.organic - edible).abs() < 1e-15, "stops at the edible share");
    assert_eq!(f.view().ledger.myc_taken, t.organic);
    assert!(f.take_caps(id, 1.0).is_none(), "no troop, no caps");
    let after = residuals(&f);
    for k in 0..3 {
        let stock = [f.view().organic(), f.view().mineral(), f.view().energy()][k];
        assert!(close(after[k], before[k], stock), "currency {k}: {before:?} -> {after:?}");
    }
}

#[test]
fn one_thread_and_four_agree() {
    let go = |threads: usize| {
        let mut w = world();
        let mut f = flora(&w, 4);
        f.found_mycelium(&w);
        run(&mut f, &mut w, 300.0, threads);
        let g: Vec<(Site, f64, f64, u32)> = f.view().ground.iter().map(|g| (g.site, g.myc, g.litter, g.net)).collect();
        (g, f.mycelium.networks.clone())
    };
    let (a, b) = (go(1), go(4));
    assert!(a.0.iter().any(|e| e.1 > 0.0));
    assert_eq!(a, b);
}

#[test]
fn a_save_round_trip_keeps_the_faces_and_rebuilds_the_sums() {
    let mut w = world();
    let mut f = flora(&w, 1);
    assert!(f.found_mycelium(&w) > 0);
    run(&mut f, &mut w, 120.0, 1);
    f.rebuild_mycelium(&w);
    let back = decode_in_world(&encode(&f), &w).expect("loads");
    let (a, b) = (f.view(), back.view());
    let faces = |v: &crate::FloraView<'_>| v.ground.iter().map(|g| (g.site, g.myc, g.myc_mineral, g.myc_energy, g.net)).collect::<Vec<_>>();
    assert_eq!(faces(&a), faces(&b));
    assert_eq!(f.mycelium.networks, back.mycelium.networks);
    for id in a.network_ids() {
        assert_eq!(a.network_sums(id), b.network_sums(id), "network {id}");
    }
}

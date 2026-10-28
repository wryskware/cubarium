//! Isolated rider transfers: authored stocks and rates, with no other step stages.

use super::*;
use cubarium_voxel_sim::params::Params;

const HOST: Founder = Founder::Browser; // the frondgrazer
const RIDER: Founder = Founder::Lanternjaw;

fn fixture() -> FaunaModel {
    let mut p = Params::defaults();
    p.fauna.life.ecological_day_s = 10.0;
    p.fauna.parasite_take_body_per_day = 10.0;
    p.fauna.parasite_host_bear_per_day = 100.0;
    p.fauna.parasite_detach_body_fraction = 1.0;
    p.fauna.founders[HOST.index()].core.n_tissue = 0.05;
    p.fauna.founders[HOST.index()].core.reproduction.brood_share = 0.25;
    let rsc = &mut p.fauna.founders[RIDER.index()].core;
    rsc.body_max = 100.0;
    rsc.n_tissue = 0.8;
    rsc.fuel_cap = 0.0;
    let mut m = FaunaModel::new(&p, Fits::unfitted(), 1.0);
    let mut rider = Cohort::new(3.0, 2.0, 0.4);
    rider.host = Some(HOST);
    rider.b.fuel = 13.0;
    m.add(RIDER, rider);
    m.mineral = 7.0;
    m
}

fn host(n: f64, body: f64, reserve: f64, fuel: f64) -> Cohort {
    let mut c = Cohort::new(n, body, reserve);
    c.b.fuel = fuel;
    c.b.brood = reserve * 0.5;
    c
}

fn near(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() <= 1e-12 * expected.abs().max(1.0),
        "{actual} != {expected}"
    );
}

fn transfer(m: &mut FaunaModel, dt: f64, expected: f64) {
    let before = m.clone();
    m.riders(dt);
    let host_loss: f64 = before.pops[HOST.index()]
        .iter()
        .zip(&m.pops[HOST.index()])
        .map(|(a, b)| {
            assert_eq!(a.b.fuel, b.b.fuel, "riders leave host fuel untouched");
            assert!(b.b.body >= 0.0 && b.b.reserve >= 0.0);
            assert!(b.b.brood >= 0.0 && b.b.brood <= b.b.reserve);
            a.n * (a.b.organic() - b.b.organic())
        })
        .sum();
    let old_rider = &before.pops[RIDER.index()][0];
    let rider = &m.pops[RIDER.index()][0];
    near(host_loss, expected);
    near(rider.n * (rider.b.reserve - old_rider.b.reserve), host_loss);
    assert_eq!(rider.b.fuel, old_rider.b.fuel);
    near(m.organic_held(), before.organic_held());
    assert_eq!(m.mineral, before.mineral, "the shared mineral inventory stays inside fauna");
    near(m.ledger[HOST.index()].rider_loss, expected);
    near(m.ledger[RIDER.index()].rider_take, expected);
    assert_eq!(m.ledger[HOST.index()].rider_loss, m.ledger[RIDER.index()].rider_take);
    for f in Founder::ALL {
        assert_eq!(m.ledger[f.index()].flows, before.ledger[f.index()].flows);
        assert_eq!(m.ledger[f.index()].flows.digestion_heat, 0.0);
    }
}

#[test]
fn riders_take_reserve_before_structure_with_or_without_host_fuel() {
    for fuel in [0.0, 11.0] {
        let mut m = fixture();
        m.add(HOST, host(5.0, 5.0, 3.0, fuel));
        // Three riders each take two units; five hosts each pay 1.2 reserve.
        transfer(&mut m, 1.0, 6.0);
        let h = &m.pops[HOST.index()][0].b;
        near(h.reserve, 1.8);
        assert_eq!(h.body, 5.0);
        near(h.brood, 1.5 - 0.25 * 1.2);
        assert_eq!(m.pops[RIDER.index()][0].host, Some(HOST));
    }
}

#[test]
fn riders_take_structure_after_each_host_cohorts_reserve() {
    let mut m = fixture();
    m.add(HOST, host(2.0, 5.0, 3.0, 11.0));
    m.add(HOST, host(3.0, 5.0, 0.25, 19.0));
    transfer(&mut m, 1.0, 6.0);
    near(m.pops[HOST.index()][0].b.reserve, 1.8);
    assert_eq!(m.pops[HOST.index()][0].b.body, 5.0);
    assert_eq!(m.pops[HOST.index()][1].b.reserve, 0.0);
    near(m.pops[HOST.index()][1].b.body, 4.05);
    assert_eq!(m.pops[HOST.index()][1].b.brood, 0.0);
}

#[test]
fn riders_stop_at_available_tissue_even_when_hosts_hold_fuel() {
    let mut m = fixture();
    m.add(HOST, host(2.0, 5.0, 0.25, 11.0));
    m.add(HOST, host(3.0, 5.0, 0.0, 19.0));
    // Demand is 60, but only 25.5 units of host tissue exist.
    transfer(&mut m, 10.0, 25.5);
    for h in &m.pops[HOST.index()] {
        assert_eq!(h.b.body, 0.0);
        assert_eq!(h.b.reserve, 0.0);
    }
}

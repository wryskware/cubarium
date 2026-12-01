//! Independent LJ-RIDER contract tests. Expected transfers come from hand-set stocks
//! and rates, not `rider_take_per_s`, `host_bears`, or the withdrawal implementation.
//! Only the drain/drop-off stages run: no world stepping, growth, upkeep or digestion.

use super::maintenance::{drain_riders, drop_off_grown};
use super::predation_fixture::{animal, clock_off, introduce};
use crate::{Animal, Attachment, Fauna, FaunaConfig, Founder, StartingStores, DT};
use cubarium_voxel::World;

fn config() -> FaunaConfig {
    let mut c = FaunaConfig::default();
    c.life.ecological_day_s = 10.0;
    c.parasite_tissue_yield = 1.0;
    c.parasite_take_body_per_day = 4.0;
    c.parasite_host_bear_per_day = 1.0;
    c.parasite_detach_body_fraction = 0.25;
    c.parasite_switch = false;
    for founder in [Founder::Lanternjaw, Founder::Browser] {
        let core = &mut c.founders[founder.index()].core;
        core.body_min = 0.01;
        core.birth_body = 0.5;
    }
    c.founders[Founder::Lanternjaw.index()].core.body_max = 64.0;
    c.founders[Founder::Browser.index()].core.body_max = 256.0;
    c
}

/// Assign actual stocks after introduction; neither the oracle nor the scenario
/// depends on arrival fractions, default body sizes, fuel caps or tissue densities.
fn stock(
    f: &mut Fauna,
    id: u64,
    body: f64,
    reserve: f64,
    mineral_density: f64,
    energy_density: f64,
    fuel: f64,
) {
    let mut a = f.body_mut(id);
    a.body = body;
    a.reserve = reserve;
    a.mineral = (body + reserve) * mineral_density;
    a.energy = (body + reserve) * energy_density;
    a.fuel = fuel;
    a.fuel_energy = fuel * 19.0;
}

fn pair(
    f: &mut Fauna,
    world: &World,
    host_body: f64,
    host_reserve: f64,
    rider_body: f64,
) -> (u64, u64) {
    let h = introduce(f, world, Founder::Browser, StartingStores::FULL);
    let r = introduce(f, world, Founder::Lanternjaw, StartingStores::FULL);
    stock(f, h, host_body, host_reserve, 0.375, 7.0, 32.0);
    stock(f, r, rider_body, 0.125, 0.0625, 2.0, 0.5);
    f.body_mut(r).attached = Some(Attachment { host: h });
    (h, r)
}

fn close(got: f64, expected: f64, what: &str) {
    let tolerance = 1e-11 * expected.abs().max(1.0);
    assert!(
        (got - expected).abs() <= tolerance,
        "{what}: got {got:.16e}, expected {expected:.16e}"
    );
}

/// Check every endpoint independently: conservation alone would accept a transfer
/// into the wrong stock, or moving the wrong mineral/energy density to both ends.
fn transfer(before: [Animal; 2], after: [Animal; 2], take: f64) {
    let [h0, r0] = before;
    let [h1, r1] = after;
    assert!(
        h1.reserve >= 0.0 && h1.body >= 0.0,
        "host stocks must stay nonnegative: reserve={}, body={}",
        h1.reserve,
        h1.body
    );
    assert_eq!(
        (h1.fuel, h1.fuel_energy),
        (h0.fuel, h0.fuel_energy),
        "host fuel must not pay the take"
    );
    assert_eq!(
        (r1.fuel, r1.fuel_energy),
        (r0.fuel, r0.fuel_energy),
        "rider fuel must not receive the take"
    );
    close(
        h1.reserve,
        (h0.reserve - take).max(0.0),
        "reserve pays first",
    );
    close(
        h1.body,
        h0.body - (take - h0.reserve).max(0.0),
        "structure pays only the remainder",
    );
    close(
        r1.reserve - r0.reserve,
        take,
        "whole organic take reaches rider reserve",
    );
    assert_eq!(r1.body, r0.body, "the drain itself does not grow the rider");
    let tissue = h0.body + h0.reserve;
    for (name, lost, gained, density) in [
        (
            "organic",
            h0.body + h0.reserve - h1.body - h1.reserve,
            r1.reserve - r0.reserve,
            1.0,
        ),
        (
            "mineral",
            h0.mineral - h1.mineral,
            r1.mineral - r0.mineral,
            if tissue > 0.0 {
                h0.mineral / tissue
            } else {
                0.0
            },
        ),
        (
            "energy",
            h0.energy - h1.energy,
            r1.energy - r0.energy,
            if tissue > 0.0 {
                h0.energy / tissue
            } else {
                0.0
            },
        ),
    ] {
        close(
            gained,
            take * density,
            &format!("{name} gain at host density"),
        );
        close(lost, take * density, &format!("{name} host loss"));
        close(lost, gained, &format!("{name} books close"));
    }
}

fn snapshot(f: &Fauna, ids: (u64, u64)) -> [Animal; 2] {
    [animal(f, ids.0), animal(f, ids.1)]
}

fn drain(f: &mut Fauna, threads: usize) {
    let before = (
        f.ledger.respired_out,
        f.ledger.respired_digestion_out,
        f.ledger.heat_out,
    );
    f.in_stage(|c, b| drain_riders(c, b, threads));
    assert_eq!(
        (
            f.ledger.respired_out,
            f.ledger.respired_digestion_out,
            f.ledger.heat_out
        ),
        before,
        "no part of a rider's take is respired or heated"
    );
}

#[test]
fn take_grows_with_rider_until_host_bearing_limit() {
    let world = clock_off(811);
    let mut f = Fauna::new(config());
    let ids = pair(&mut f, &world, 8.0, 16.0, 1.0);
    // 4 bodies/day over a 10-second day: 0.4, 0.8, 1.6 units/s.
    // This host bears only 8 * 1 / 10 = 0.8 units/s.
    for (body, rate_per_s) in [(1.0, 0.4), (2.0, 0.8), (4.0, 0.8)] {
        stock(&mut f, ids.1, body, 0.125, 0.0625, 2.0, 0.5);
        let before = snapshot(&f, ids);
        drain(&mut f, 1);
        transfer(before, snapshot(&f, ids), rate_per_s * DT);
    }
}

#[test]
fn reserve_then_structure_transfers_whole_tissue_and_ignores_fuel() {
    let world = clock_off(812);
    let take = 0.4 * DT;
    for fuel in [0.0, take / 4.0, 32.0] {
        for reserve in [take * 2.0, take * 0.375, 0.0] {
            let mut f = Fauna::new(config());
            let ids = pair(&mut f, &world, 8.0, reserve, 1.0);
            stock(&mut f, ids.0, 8.0, reserve, 0.375, 7.0, fuel);
            let before = snapshot(&f, ids);
            drain(&mut f, 1);
            transfer(before, snapshot(&f, ids), take);
            close(f.ledger.parasite_taken_organic, take, "take booked once");
        }
    }
}

#[test]
fn lean_host_gives_only_available_tissue_then_nothing() {
    let world = clock_off(813);
    let mut c = config();
    // A one-unit ask per tick, well above this host's 5/32 units of tissue.
    c.parasite_take_body_per_day = c.life.ecological_day_s / DT;
    c.parasite_host_bear_per_day = 64.0 * c.parasite_take_body_per_day;
    let mut f = Fauna::new(c);
    let ids = pair(&mut f, &world, 0.125, 0.03125, 1.0);
    for take in [0.15625, 0.0] {
        let before = snapshot(&f, ids);
        drain(&mut f, 1);
        transfer(before, snapshot(&f, ids), take);
        let host = animal(&f, ids.0);
        assert_eq!(
            (host.body, host.reserve, host.mineral, host.energy),
            (0.0, 0.0, 0.0, 0.0)
        );
    }
    close(
        f.ledger.parasite_taken_organic,
        0.15625,
        "only available tissue booked",
    );
}

#[test]
fn two_hosts_close_all_books_for_64_ticks_and_match_threads() {
    let world = clock_off(814);
    let mut c = config();
    c.parasite_take_body_per_day = c.life.ecological_day_s / (32.0 * DT);
    c.parasite_host_bear_per_day = 64.0 * c.parasite_take_body_per_day;
    let mut one = Fauna::new(c);
    let small = pair(&mut one, &world, 8.0, 0.25, 1.0);
    let large = pair(&mut one, &world, 20.0, 1.0, 2.0);
    stock(&mut one, large.0, 20.0, 1.0, 0.125, 11.0, 64.0);
    let mut four = one.clone();
    let initial = [snapshot(&one, small), snapshot(&one, large)];
    for tick in 1..=64 {
        let before = [snapshot(&one, small), snapshot(&one, large)];
        drain(&mut one, 1);
        drain(&mut four, 4);
        // Compare actual stocks and ledger directly, without pinning a world hash.
        assert_eq!(
            serde_json::to_value(one.animals()).unwrap(),
            serde_json::to_value(four.animals()).unwrap(),
            "body results differ at tick {tick}"
        );
        assert_eq!(
            serde_json::to_value(&one.ledger).unwrap(),
            serde_json::to_value(&four.ledger).unwrap(),
            "ledger results differ at tick {tick}"
        );
        transfer(before[0], snapshot(&one, small), 1.0 / 32.0);
        transfer(before[1], snapshot(&one, large), 2.0 / 32.0);
    }
    transfer(initial[0], snapshot(&one, small), 2.0);
    transfer(initial[1], snapshot(&one, large), 4.0);
    close(
        one.ledger.parasite_taken_organic,
        6.0,
        "both riders' takes booked over 64 ticks",
    );
}

#[test]
fn drop_off_obeys_both_boundaries_and_keeps_supported_small_riders() {
    let world = clock_off(815);
    // Equality in host bearing stays attached. Equality in drop-off size leaves.
    // The explicit lineage maximum is 64, so the size boundary is 64 * 0.25 = 16.
    for (host_body, rider_body, leaves) in [
        (4.0, 1.0, false),
        (3.99, 1.0, true),
        (128.0, 15.99, false),
        (128.0, 16.0, true),
        (128.0, 16.01, true),
    ] {
        let mut f = Fauna::new(config());
        let ids = pair(&mut f, &world, host_body, 0.25, rider_body);
        f.in_stage(|c, b| b.lane(c, |cx| drop_off_grown(cx, &world.view())));
        assert_eq!(
            animal(&f, ids.1).attached.is_none(),
            leaves,
            "host body {host_body}, rider body {rider_body}"
        );
        assert_eq!(
            f.ledger.rider_dropoffs,
            u64::from(leaves),
            "drop-off booked once"
        );
    }
}

#[test]
fn a_partial_rider_meal_splits_the_host_debit_between_tissue_and_egesta() {
    let world = clock_off(818);
    let mut c = config();
    c.parasite_tissue_yield = 0.25;
    let mut f = Fauna::new(c);
    let (host, rider) = pair(&mut f, &world, 8.0, 1.0, 1.0);
    let before = animal(&f, rider);
    drain(&mut f, 2);
    let after = animal(&f, rider);
    let gross = 0.4 * DT;
    close(1.0 - animal(&f, host).reserve, gross, "host debit");
    close(f.ledger.parasite_taken_organic, gross, "raw take");
    for (gain, waste, density) in [
        (after.reserve - before.reserve, after.gut.organic - before.gut.organic, 1.0),
        (after.mineral - before.mineral, after.gut.mineral - before.gut.mineral, 0.375),
        (after.energy - before.energy, after.gut.energy - before.gut.energy, 7.0),
    ] {
        close(gain, gross * density * 0.25, "rider tissue");
        close(waste, gross * density * 0.75, "rider egesta");
    }
}

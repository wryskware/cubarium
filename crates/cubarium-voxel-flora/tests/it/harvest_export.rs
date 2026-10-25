//! **HARVEST-TESTS** (independent pass on HARVEST-PROBE's `Flora::book_export`): what a
//! harvester takes leaves the plant layer's books as **removed**, never as **consumed**,
//! and the books still close.
//!
//! The contract, from the brief and `FloraLedger`'s own docs: `consumed_*_out` is what the
//! animals ate (a `take_*` books there); `book_export(t)` moves exactly `t` — organic,
//! mineral and energy — from the three `consumed_*_out` columns to the three
//! `removed_*_out` columns. The closed identity (`view().organic() ==
//! ledger.expected_organic()`, and mineral and energy alike) holds either way, so it alone
//! cannot tell a correct export from one booked twice or one that forgets a currency: every
//! test here also checks the six columns against hand-worked amounts.
//!
//! Fixtures: a bare `Flora` with one declared log (`Flora::deposit`, no world), and for
//! fruit one full-grown lanternberry at noon on a 12 × 12 × 6 wet plain, its fruit knobs set
//! explicitly (as `tests/stand_fruit.rs` does), stepped 60 ticks.

use cubarium_voxel::weather::DayClock;
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::{
    Command, Deposit, DepositKind, Flora, FloraConfig, FloraLedger, Site, Species, Taken,
};

/// The six booking columns: consumed (organic, mineral, energy), then removed.
fn columns(l: &FloraLedger) -> [f64; 6] {
    [
        l.consumed_organic_out,
        l.consumed_mineral_out,
        l.consumed_energy_out,
        l.removed_organic_out,
        l.removed_mineral_out,
        l.removed_energy_out,
    ]
}

fn cols(flora: &Flora) -> [f64; 6] {
    columns(&flora.view().ledger)
}

/// `got` equals `want` column by column, to rounding of the values involved.
fn assert_columns(got: [f64; 6], want: [f64; 6], when: &str) {
    const NAMES: [&str; 6] = [
        "consumed organic",
        "consumed mineral",
        "consumed energy",
        "removed organic",
        "removed mineral",
        "removed energy",
    ];
    for i in 0..6 {
        assert!(
            (got[i] - want[i]).abs() <= 1e-12 * want[i].abs().max(1e-3),
            "{when}: {} is {} but must be {}",
            NAMES[i],
            got[i],
            want[i]
        );
    }
}

/// The plant layer's closed identity in all three currencies.
fn closes(flora: &Flora, when: &str) {
    let v = flora.view();
    for (name, got, want) in [
        ("organic", v.organic(), v.ledger.expected_organic()),
        ("mineral", v.mineral(), v.ledger.expected_mineral()),
        ("energy", v.energy(), v.ledger.expected_energy()),
    ] {
        assert!(
            got.is_finite() && (got - want).abs() <= 1e-9 * got.abs().max(1.0),
            "{when}: the {name} ledger must close: {got} against {want}"
        );
    }
}

const LOG_SITE: Site = Site { x: 3, y: 1, z: 2 };
/// A log of 2 organic units at 1/16 mineral and 16 energy per unit, all exact in binary.
const LOG: (f64, f64, f64) = (2.0, 0.125, 32.0);

/// A plant layer holding one log at [`LOG_SITE`] and nothing else.
fn one_log() -> Flora {
    let mut flora = Flora::new(FloraConfig::default());
    assert!(flora.deposit(
        LOG_SITE,
        Deposit {
            kind: DepositKind::DeadWood,
            organic: LOG.0,
            mineral: LOG.1,
            energy: LOG.2,
        },
    ));
    let g = flora.view().ground_at(LOG_SITE).expect("the log's ground").clone();
    assert_eq!((g.dead_wood, g.dead_wood_mineral, g.dead_wood_energy), LOG, "fixture: the log");
    closes(&flora, "fixture");
    flora
}

/// **A dead-wood harvest leaves as removed, and the animals' earlier meal stays consumed.**
/// An animal eats 0.25 of the log (booked consumed, not exported); then the harvester takes
/// 0.5 and exports it. The harvester's take carries the log's own densities (hand-worked:
/// 0.5 × 1/16 = 1/32 mineral, 0.5 × 16 = 8 energy); after the export, consumed is exactly
/// the animal's meal and removed is exactly the harvest, and the pool holds 1.25.
/// Catches: an export that books removed but leaves consumed (double counting the take as
/// eaten and exported), one booked twice, one that moves organic but not mineral or energy,
/// or one that zeroes consumed instead of subtracting the take.
#[test]
fn dead_wood_export_moves_exactly_the_take_from_consumed_to_removed() {
    let mut flora = one_log();
    let start = cols(&flora);
    assert_eq!(start, [0.0; 6], "fixture: nothing taken yet");

    let meal = flora.take_dead_wood(LOG_SITE, 0.25).expect("an animal's bite");
    let meal_want = [0.25, 0.25 / 16.0, 0.25 * 16.0];
    assert_columns(
        cols(&flora),
        [meal_want[0], meal_want[1], meal_want[2], 0.0, 0.0, 0.0],
        "after the animal's bite",
    );
    assert_eq!(meal.organic, 0.25);

    let harvest = flora.take_dead_wood(LOG_SITE, 0.5).expect("the harvester's take");
    let h = [0.5, 0.5 / 16.0, 0.5 * 16.0];
    for (got, want, name) in [
        (harvest.organic, h[0], "organic"),
        (harvest.mineral, h[1], "mineral"),
        (harvest.energy, h[2], "energy"),
    ] {
        assert!((got - want).abs() <= 1e-12, "the take's {name}: {got} against {want}");
    }
    flora.book_export(harvest);

    assert_columns(
        cols(&flora),
        [meal_want[0], meal_want[1], meal_want[2], h[0], h[1], h[2]],
        "after the export",
    );
    let g = flora.view().ground_at(LOG_SITE).expect("the log's ground").clone();
    assert!((g.dead_wood - 1.25).abs() <= 1e-12, "the pool lost both takes: {}", g.dead_wood);
    closes(&flora, "after the export");
}

/// A wet soil plain 12 × 12 × 6 at 0.25 m, the day clock at noon (`tests/stand_fruit.rs`).
fn noon_plain() -> World {
    let mut w = World::empty(VoxelConfig {
        width: 12,
        height: 12,
        depth: 6,
        voxel_m: 0.25,
        seed: 3,
        day: DayClock {
            start_hour: 12.0,
            ..DayClock::default()
        },
        ..VoxelConfig::default()
    });
    let m = cubarium_voxel::Materials::DEFAULT;
    let cap = m.pore_capacity(Material::Soil) * w.config().voxel_volume();
    let fc = m.field_capacity(Material::Soil);
    for z in 0..6 {
        for x in 0..12 {
            for y in 1..=2 {
                w.apply(WorldCommand::AddWater { x, y, z, volume_m3: fc * cap });
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    assert!(w.life_daylight() > 0.9, "fixture: noon");
    w
}

/// **A fruit harvest leaves as removed**, with the fruit's mineral and energy.
/// A full-grown lanternberry fruits for 60 noon ticks (explicit knobs: fruit at 1e-3/s up to
/// 2e-3, mineral fraction 1/100, no flowering stage, no seed parcel, nothing drops). An
/// animal eats a quarter of the crop (consumed); the harvester takes half and exports it.
/// The take carries `fruit_mineral_fraction` × organic of mineral and `energy_density` ×
/// organic of energy (the species' rule, hand-applied); after the export, consumed is the
/// animal's quarter and removed rose by the harvest, all three currencies.
#[test]
fn fruit_export_moves_exactly_the_take_from_consumed_to_removed() {
    let mut config = FloraConfig::default();
    config.lanternberry.fruit_per_s = 1e-3;
    config.lanternberry.fruit_cap = 2e-3;
    config.lanternberry.fruit_drop_s = 1e9;
    config.lanternberry.fruit_mineral_fraction = 0.01;
    config.lanternberry.propagule_rate = 0.0;
    config.lanternberry.flower_s = 0.0;
    config.lanternberry.fruit_cost = 1.0;
    let e_v = config.lanternberry.energy_density;
    let wood = config.lanternberry.wood_max;
    let mut world = noon_plain();
    let mut flora = Flora::new(config);
    assert!(flora.apply(&world, Command::Seed { x: 5, z: 3, species: Species::Lanternberry, wood }));
    let site = Site { x: 5, y: 2, z: 3 };
    for _ in 0..60 {
        flora.step(&mut world);
    }
    let crop = flora.view().stand_at(site).expect("the stand").fruit;
    assert!(crop > 0.0, "fixture: fruit at noon");
    let start = cols(&flora);

    let meal = flora.take_stand_fruit(site, 0.25 * crop).expect("an animal's bite");
    let harvest = flora.take_stand_fruit(site, 0.5 * crop).expect("the harvester's take");
    for t in [meal, harvest] {
        assert!(t.organic > 0.0);
        assert!((t.mineral - 0.01 * t.organic).abs() <= 1e-12 * t.organic, "fruit mineral {t:?}");
        assert!((t.energy - e_v * t.organic).abs() <= 1e-12 * t.energy, "fruit energy {t:?}");
    }
    flora.book_export(harvest);

    assert_columns(
        cols(&flora),
        [
            start[0] + meal.organic,
            start[1] + meal.mineral,
            start[2] + meal.energy,
            start[3] + harvest.organic,
            start[4] + harvest.mineral,
            start[5] + harvest.energy,
        ],
        "after the fruit export",
    );
    closes(&flora, "after the fruit export");
}

/// **A zero take exports nothing**: `book_export(Taken::default())` leaves the whole ledger
/// (every field, not just the six columns) exactly as it was.
#[test]
fn exporting_a_zero_take_changes_nothing() {
    let mut flora = one_log();
    flora.take_dead_wood(LOG_SITE, 0.25).expect("a bite, so consumed is not zero");
    let before = flora.view().ledger.clone();
    flora.book_export(Taken::default());
    assert_eq!(*flora.view().ledger, before, "a zero export must not touch the books");
}

/// **Exports add up**: two takes exported one by one book the same six columns as the same
/// two takes exported as one `Taken` of their sum, and the same as the hand-worked totals.
#[test]
fn two_exports_booked_separately_equal_one_of_their_sum() {
    let mut apart = one_log();
    let mut together = one_log();
    let mut takes = Vec::new();
    for want in [0.3, 0.2] {
        let a = apart.take_dead_wood(LOG_SITE, want).expect("a take");
        let b = together.take_dead_wood(LOG_SITE, want).expect("a take");
        assert_eq!(a, b, "twin fixtures take alike");
        apart.book_export(a);
        takes.push(b);
    }
    together.book_export(Taken {
        organic: takes[0].organic + takes[1].organic,
        mineral: takes[0].mineral + takes[1].mineral,
        energy: takes[0].energy + takes[1].energy,
    });
    // Hand-worked: 0.5 of the log at its densities, all of it removed, none consumed.
    let want = [0.0, 0.0, 0.0, 0.5, 0.5 / 16.0, 0.5 * 16.0];
    assert_columns(cols(&apart), want, "exported one by one");
    assert_columns(cols(&together), want, "exported as one sum");
    closes(&apart, "exported one by one");
    closes(&together, "exported as one sum");
}

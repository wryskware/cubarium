//! WATER-FILM (independent tests): free water standing on a floor keeps a film of its
//! floor's retention depth against horizontal flow — rock and bedrock one depth, soil
//! another — and only the excess spreads. Water over void (hanging, falling, a lake's
//! skin over full water) keeps none.
//!
//! Oracles: the rule itself worked by hand on one-substep fixtures, the physics of a
//! retained film (a level film at or under the depth is still; a pool of volume V stops at
//! an area near V/h_r), conservation, sleep on against an awake twin, and the serial driver
//! against the pooled one. Tiny `World::empty` fixtures, `voxel_m` 1 m (one unit of water is
//! one full cell; retention metres are cell fractions). Every knob is set here; depths are
//! powers of two so fills are exact in binary. Row 0 is bedrock in an empty world.

use cubarium_voxel::water::{Parallel, Serial, exchange, exchange_with, fall};
use cubarium_voxel::{Command, Config, Material, WaterSleep, World};

/// The test's deadband, cells of head (2^-20). Not the default.
const DB: f64 = 1.0 / (1u64 << 20) as f64;
const EPS: f64 = 1.0 / 1024.0;
const REST: u32 = 4;
/// Rock retention, cells (1/4), and soil (1/2): far apart so either one shows.
const ROCK: f64 = 0.25;
const SOIL: f64 = 0.5;
/// Sleep on against awake: the same water (the sleeping rule claims ~1e-12).
const SAME: f64 = 1e-12;

fn asleep_ok() -> WaterSleep {
    WaterSleep {
        enabled: true,
        eps: EPS,
        rest_substeps: REST,
        ..WaterSleep::default()
    }
}

fn awake_only() -> WaterSleep {
    WaterSleep {
        enabled: false,
        ..asleep_ok()
    }
}

/// The local exchange alone (PIPES): these oracles hand-work **its** retention rule one
/// substep at a time, and since PIPES that exchange is the law under a roof, where the film
/// rule is unchanged. Over open sky the virtual pipes carry the same depths as dead storage
/// (water below them does not conduct), with no per-substep fixed numbers to work by hand;
/// their film is `tests/pipes.rs`'s.
fn cfg(width: u32, height: u32, rock: f64, soil: f64, sleep: WaterSleep) -> Config {
    Config {
        pipes: cubarium_voxel::Pipes {
            enabled: false,
            ..cubarium_voxel::Pipes::default()
        },
        width,
        height,
        depth: 1,
        voxel_m: 1.0,
        seed: 7,
        water_sleep: sleep,
        free_flow_deadband: DB,
        free_transfer_cap: 0.0,
        film_retention_rock_m: rock,
        film_retention_soil_m: soil,
        ..Config::default()
    }
}

fn set(w: &mut World, x: i64, y: u32, z: u32, material: Material) {
    w.apply(Command::SetMaterial { x, y, z, material });
}

fn wall(w: &mut World, x: i64) {
    for y in 1..w.config().height {
        set(w, x, y, 0, Material::Rock);
    }
}

fn water(w: &mut World, x: i64, y: u32, z: u32, units: f64) {
    let got = w.apply(Command::AddWater {
        x,
        y,
        z,
        volume_m3: units,
    });
    assert_eq!(got, units, "fixture: ({x}, {y}, {z}) refused water");
}

fn at(w: &World, x: i64, y: u32) -> f64 {
    w.view().free_at(x, y, 0)
}

fn total(w: &World) -> f64 {
    w.view().free.iter().sum()
}

fn residual(w: &World) -> f64 {
    w.view().water_residual()
}

fn substep(w: &mut World) {
    fall(w, 1);
    exchange(w, 1);
}

fn bits(w: &World) -> Vec<u64> {
    w.view().free.iter().map(|f| f.to_bits()).collect()
}

fn worst_diff(a: &World, b: &World) -> f64 {
    a.view()
        .free
        .iter()
        .zip(b.view().free)
        .map(|(x, y)| (x - y).abs())
        .fold(0.0, f64::max)
}

#[test]
fn negative_retention_depths_are_rejected_by_config_validation() {
    for (rock, soil, knob) in [
        (-0.25, 0.0, "film_retention_rock_m"),
        (0.0, -0.5, "film_retention_soil_m"),
    ] {
        let err = cfg(4, 6, rock, soil, awake_only())
            .validate()
            .expect_err("negative retention could let a cell offer more than it holds");
        assert!(err.to_string().contains(knob), "{err:#}");
    }
    cfg(4, 6, 0.0, 0.0, awake_only())
        .validate()
        .expect("zero retention is allowed");
}

// --------------------------------------------------------------------- the fixed point

/// Pairs of columns, each a film beside a dry cell on the same floor: over bedrock (row 1),
/// over rock (row 2 on rock at row 1), over soil (row 2 on soil at row 1); rock walls
/// between pairs. Films are `[bedrock, rock, soil]`.
fn film_pairs(films: [f64; 3], rock: f64, soil: f64) -> World {
    let mut w = World::empty(cfg(9, 4, rock, soil, awake_only()));
    for x in [2, 5, 8] {
        wall(&mut w, x);
    }
    water(&mut w, 0, 1, 0, films[0]);
    for x in [3, 4] {
        set(&mut w, x, 1, 0, Material::Rock);
    }
    water(&mut w, 3, 2, 0, films[1]);
    for x in [6, 7] {
        set(&mut w, x, 1, 0, Material::Soil);
    }
    water(&mut w, 6, 2, 0, films[2]);
    w
}

/// A film at its floor's retention depth, or under it, beside a dry cell on the same
/// floor — bedrock, rock, soil — makes no move at all: 300 substeps leave every bit as it
/// was. The soil film of 3/8 is over rock's depth and under soil's, so it holds only if the
/// soil floor is read as soil. Without retention each would spread into its dry neighbour.
#[test]
fn a_film_at_or_under_its_floor_s_retention_is_an_exact_fixed_point() {
    for films in [[ROCK, ROCK, SOIL], [0.125, 0.125, 0.375]] {
        let mut w = film_pairs(films, ROCK, SOIL);
        let start = bits(&w);
        for s in 0..300 {
            substep(&mut w);
            assert!(
                bits(&w) == start,
                "films {films:?}, substep {s}: water moved"
            );
        }
        assert!(residual(&w).abs() < 1e-12, "films {films:?}: ledger");
        // The same fixture with no retention spreads: the fixed point is the retention's.
        let mut loose = film_pairs(films, 0.0, 0.0);
        for _ in 0..10 {
            substep(&mut loose);
        }
        for x in [1, 4, 7] {
            let y = if x == 1 { 1 } else { 2 };
            assert!(
                at(&loose, x, y) > 0.0,
                "fixture: without retention column {x} stays dry"
            );
        }
    }
}

// ------------------------------------------------------------------ a pool spreading

/// A square floor `n` × `n` (depth `n`), the floor's top at row `floor` (bedrock at row 0
/// when `floor` is 0, else soil rows 1..=floor), with `block` × `block` full cells of water
/// in its middle; rock retention `rock`, soil `soil`.
fn square_pool(n: u32, floor: u32, block: u32, rock: f64, soil: f64) -> World {
    let mut w = World::empty(Config {
        depth: n,
        ..cfg(n, floor + 3, rock, soil, awake_only())
    });
    for x in 0..n as i64 {
        for z in 0..n {
            for y in 1..=floor {
                set(&mut w, x, y, z, Material::Soil);
            }
        }
    }
    let lo = (n - block) / 2;
    for x in lo..lo + block {
        for z in lo..lo + block {
            water(&mut w, x as i64, floor + 1, z, 1.0);
        }
    }
    w
}

/// Run a square pool to rest: every substep conserves water, and every floor cell ends no
/// lower than it started or than `keep`, whichever is less (sideways flow never takes it
/// under the retention depth). Returns the wet cell count at rest.
fn spread_to_rest(mut w: World, floor: u32, keep: f64, what: &str) -> (usize, World) {
    let n = w.config().width as i64;
    let y = floor + 1;
    let v = total(&w);
    for s in 0..4000 {
        let before: Vec<f64> = (0..n)
            .flat_map(|x| (0..n as u32).map(move |z| (x, z)))
            .map(|(x, z)| w.view().free_at(x, y, z))
            .collect();
        let start = bits(&w);
        substep(&mut w);
        let after: Vec<f64> = (0..n)
            .flat_map(|x| (0..n as u32).map(move |z| (x, z)))
            .map(|(x, z)| w.view().free_at(x, y, z))
            .collect();
        for (k, (&b, &a)) in before.iter().zip(&after).enumerate() {
            assert!(
                a >= b.min(keep) - 1e-15,
                "{what}, substep {s}: floor cell {k} went from {b} to {a} under the depth {keep}"
            );
        }
        assert!(
            (total(&w) - v).abs() <= 1e-12 * v,
            "{what}, substep {s}: water not conserved"
        );
        assert!(residual(&w).abs() < 1e-11, "{what}, substep {s}: ledger");
        if bits(&w) == start {
            return (after.iter().filter(|&&f| f > 0.0).count(), w);
        }
    }
    panic!("{what}: the pool never came to rest in 4000 substeps");
}

/// A pool of V = 4 cells on a 24 × 24 floor stops spreading at an area near
/// V / h_r: interior cells hold the depth and the rim holds less, so the mean depth over the
/// wet area lies between h_r / 2 and h_r plus a few deadbands (the excess stops moving once
/// its drop is under the deadband). V / h_r is 64 cells on bedrock (1/16) and 32 on soil
/// (1/8, with rock at a different 1/32 to show the soil's depth is the one used). The whole
/// floor would hold V at 0.11 of rock's depth, so a film that keeps spreading fails. With no
/// retention (the old rule) the pool covers the whole floor.
#[test]
fn a_pool_on_a_flat_floor_stops_near_its_volume_over_the_retention_depth() {
    let n = 24u32;
    let v = 4.0;
    for (floor, rock, soil, keep, what) in [
        (0u32, 0.0625, 0.5, 0.0625, "bedrock floor"),
        (1, 0.03125, 0.125, 0.125, "soil floor"),
    ] {
        let (area, w) = spread_to_rest(square_pool(n, floor, 2, rock, soil), floor, keep, what);
        let mean = v / area as f64;
        assert!(
            mean >= keep / 2.0 && mean <= keep + 8.0 * DB,
            "{what}: {area} wet cells, mean depth {mean} against h_r {keep} (V/h_r = {})",
            v / keep
        );
        // The four cells that started full still hold the depth (they gave only excess).
        let lo = (n - 2) / 2;
        for (x, z) in [(lo, lo), (lo + 1, lo), (lo, lo + 1), (lo + 1, lo + 1)] {
            let f = w.view().free_at(x as i64, floor + 1, z);
            assert!(f >= keep - 1e-15, "{what}: a starting cell fell to {f}");
        }
    }
    let (area, _) = spread_to_rest(square_pool(n, 0, 2, 0.0, 0.0), 0, 0.0, "no retention");
    assert_eq!(
        area,
        (n * n) as usize,
        "with no retention the film covers the floor"
    );
}

// --------------------------------------------------- a floor edit changes the depth

/// Column 0: a film of 3/8 on a soil floor at row `floor` (rock under it), column 1 the
/// same floor dry, column 2 a wall. 3/8 is over rock's 1/4 and under soil's 1/2.
fn soil_shelf(height: u32, floor: u32, sleep: WaterSleep) -> World {
    let mut w = World::empty(cfg(3, height, ROCK, SOIL, sleep));
    wall(&mut w, 2);
    for x in [0, 1] {
        for y in 1..floor {
            set(&mut w, x, y, 0, Material::Rock);
        }
        set(&mut w, x, floor, 0, Material::Soil);
    }
    water(&mut w, 0, floor + 1, 0, 0.375);
    w
}

/// Soil → rock under a held film, and back: on soil the 3/8 film holds; with its floor
/// edited to rock it gives its excess over 1/4 to the dry cell in one substep (the offer,
/// 1/2 × 3/8, is more than the excess, so it ends at 1/4 and the neighbour at 1/8) and is
/// still from then on; edited back to soil and topped up to 3/8 again, it holds. Also at the
/// 128-row word boundary: a soil floor in row 127 under a film in row 128 (the floor's bit
/// in the word below the film's), and one in row 128 (the soil bit in the second word).
#[test]
fn a_rock_soil_floor_edit_changes_which_retention_depth_holds_the_film() {
    for (height, floor) in [(6u32, 1u32), (136, 127), (136, 128)] {
        let y = floor + 1;
        let mut w = soil_shelf(height, floor, awake_only());
        let held = bits(&w);
        for _ in 0..50 {
            substep(&mut w);
        }
        assert!(bits(&w) == held, "height {height}: the film moved on soil");

        set(&mut w, 0, floor, 0, Material::Rock);
        substep(&mut w);
        assert!(
            (at(&w, 0, y) - ROCK).abs() <= 1e-15 && (at(&w, 1, y) - 0.125).abs() <= 1e-15,
            "height {height}: on rock the film gave {} (left {}), want 1/8 (left 1/4)",
            at(&w, 1, y),
            at(&w, 0, y)
        );
        let settled = bits(&w);
        for _ in 0..50 {
            substep(&mut w);
        }
        assert!(
            bits(&w) == settled,
            "height {height}: water moved after the excess left"
        );

        set(&mut w, 0, floor, 0, Material::Soil);
        let top_up = 0.375 - at(&w, 0, y);
        water(&mut w, 0, y, 0, top_up);
        let topped = bits(&w);
        for _ in 0..50 {
            substep(&mut w);
        }
        assert!(
            bits(&w) == topped,
            "height {height}: back on soil the film moved"
        );
        assert!(residual(&w).abs() < 1e-12, "height {height}: ledger");
    }
}

// --------------------------------------------- only floor-standing water is retained

/// A lake's skin over full water keeps nothing: one column's 1/8 on top of a full layer
/// beside three columns of a full layer each (bedrock floors, rock retention 1/4) levels
/// out to within deadbands, each skin cell ending at 1/32, under the depth. A floored film
/// of 1/8 would never move.
#[test]
fn a_skin_over_full_water_spreads_below_the_retention_depth() {
    let mut w = World::empty(cfg(5, 5, ROCK, SOIL, awake_only()));
    wall(&mut w, 4);
    for x in 0..4 {
        water(&mut w, x, 1, 0, 1.0);
    }
    water(&mut w, 0, 2, 0, 0.125);
    for _ in 0..400 {
        substep(&mut w);
    }
    let surfaces: Vec<f64> = (0..4).map(|x| 2.0 + at(&w, x, 2)).collect();
    let (lo, hi) = surfaces
        .iter()
        .fold((f64::MAX, f64::MIN), |(l, h), &s| (l.min(s), h.max(s)));
    assert!(hi - lo <= 4.0 * DB, "the skin did not level: {surfaces:?}");
    assert!(
        (lo - 2.03125).abs() <= 4.0 * DB,
        "levelled at {lo}, want 2 + 1/32"
    );
    assert!(residual(&w).abs() < 1e-12);
}

/// Two columns of 1.5 cells (a full bottom cell, a half cell on it) beside a dry bedrock
/// floor and a wall: the full lake-bottom cells push into the dry column.
fn lake_beside_dry_floor(rock: f64, depth: f64) -> World {
    let mut w = World::empty(cfg(4, 6, rock, rock, awake_only()));
    wall(&mut w, 3);
    for x in [0, 1] {
        let mut left = depth;
        let mut y = 1;
        while left > 0.0 {
            water(&mut w, x, y, 0, left.min(1.0));
            left -= 1.0;
            y += 1;
        }
    }
    w
}

/// Retention caps full floor-standing cells too. In a 1.5-deep lake the bottom's raw
/// offer is 3/4 and the top's 1/4, giving a stack face cap of 3/4. The bottom sends 9/16,
/// leaving 7/16, above retention 1/4, so this shallow fixture agrees with zero retention.
#[test]
fn a_full_lake_bottom_cell_pushes_as_without_retention() {
    let mut held = lake_beside_dry_floor(ROCK, 1.5);
    let mut free = lake_beside_dry_floor(0.0, 1.5);
    exchange(&mut held, 1);
    exchange(&mut free, 1);
    assert!(
        bits(&held) == bits(&free),
        "retention changed a lake's push"
    );
    assert!(
        at(&held, 2, 1) > ROCK,
        "fixture: the dry column took a real push"
    );
}

/// Every floor-standing cell keeps h_r against its own sideways flow, full or partial.
/// Here voxel_m = 1, transfer cap = 0 (uncapped), deadband = 2^-20, and depth = 3.5.
/// The four rows offer 7/4, 5/4, 3/4, 1/4: total 4, best 7/4, stack face cap 7/16.
/// The bottom therefore sends 49/64 with zero retention and keeps 15/64. With retention
/// it keeps max(15/64, h_r); water above can refill it on the next fall. Check both a
/// nonbinding h_r = 1/8 and binding h_r = 1/4, 1/2 in exactly one exchange, before refill.
#[test]
fn a_full_bottom_cell_under_a_deep_column_keeps_at_least_its_retention_depth() {
    let mut free = lake_beside_dry_floor(0.0, 3.5);
    exchange(&mut free, 1);
    let zero_retention_left: f64 = 15.0 / 64.0;
    assert_eq!(at(&free, 1, 1), zero_retention_left);
    for h_r in [0.125, 0.25, 0.5] {
        let mut held = lake_beside_dry_floor(h_r, 3.5);
        exchange(&mut held, 1);
        assert_eq!(at(&held, 1, 1), zero_retention_left.max(h_r), "h_r = {h_r}");
        assert!(residual(&held).abs() < 1e-12, "h_r = {h_r}: ledger");
    }
}

// ------------------------------------------------------------------- a stream's fall

/// A stream poured onto a shelf runs off its edge and keeps falling: the shelf holds its
/// films (rock 1/32 here) and passes the rest. Shelf columns 0..=2 (rock rows 1..=3, water
/// in row 4), a drop into a basin of columns 3..=6 on bedrock, a wall at 7. A source adds
/// 1/64 a substep at the shelf's far end. Once the shelf is wet, the lip cell holds more than
/// its depth every substep (it is passing water) and the basin gains at least half of what
/// was poured over the last 200 substeps (in steady flow it gains all of it; half allows
/// the shelf's still-rising films).
#[test]
fn a_stream_off_a_shelf_keeps_falling_past_its_films() {
    let rock = 0.03125;
    let q = 1.0 / 64.0;
    let mut w = World::empty(cfg(8, 8, rock, 0.5, awake_only()));
    wall(&mut w, 7);
    for x in 0..=2 {
        for y in 1..=3 {
            set(&mut w, x, y, 0, Material::Rock);
        }
    }
    let basin = |w: &World| -> f64 {
        (3..=6)
            .flat_map(|x| (1..4).map(move |y| (x, y)))
            .map(|(x, y)| at(w, x, y))
            .sum()
    };
    let mut poured = 0.0;
    let mut window_start = 0.0;
    for s in 0..600 {
        water(&mut w, 0, 4, 0, q);
        poured += q;
        substep(&mut w);
        if s == 400 {
            window_start = basin(&w);
        }
        if s > 400 {
            assert!(
                at(&w, 2, 4) > rock,
                "substep {s}: the lip ran dry ({})",
                at(&w, 2, 4)
            );
        }
        assert!(
            (total(&w) - poured).abs() <= 1e-12,
            "substep {s}: water not conserved"
        );
    }
    let gained = basin(&w) - window_start;
    assert!(
        gained >= 0.5 * 199.0 * q,
        "the basin gained {gained} of {} poured in the window",
        199.0 * q
    );
    for x in 0..=2 {
        assert!(
            at(&w, x, 4) >= rock - 1e-15,
            "shelf column {x} under its film"
        );
    }
}

// ---------------------------------------------------------------------------- sleep

fn substep_asleep(w: &mut World) -> u64 {
    let before = w.water_sleep_stats().asleep;
    fall(w, 1);
    let asleep = w.water_sleep_stats().asleep - before;
    exchange(w, 1);
    asleep
}

fn settle_until_asleep(w: &mut World, want: u64) {
    let start = bits(w);
    for _ in 0..8 * REST {
        if substep_asleep(w) == want {
            assert!(bits(w) == start, "fixture: the films moved while settling");
            return;
        }
    }
    panic!(
        "fixture: {want} columns never all asleep ({:?})",
        w.water_sleep_stats()
    );
}

fn track_exactly(on: &mut World, off: &mut World, substeps: usize, what: &str) {
    for s in 0..substeps {
        substep(on);
        substep(off);
        let d = worst_diff(on, off);
        assert!(
            d <= SAME,
            "{what}, substep {s}: sleep on differs from awake by {d}"
        );
        assert!(residual(on).abs() < 1e-12, "{what}, substep {s}: ledger");
    }
}

/// Two films at rock's depth side by side on bedrock (a dry cell beyond them, then a
/// wall) are at rest and fall asleep without moving. Water poured into the first wakes it;
/// its excess flows into the sleeping second, which wakes and passes its own excess on to
/// the dry cell — exactly as an awake twin does, substep by substep.
#[test]
fn films_at_the_depth_sleep_and_a_neighbour_s_inflow_wakes_them() {
    let mut on = World::empty(cfg(4, 4, ROCK, SOIL, asleep_ok()));
    wall(&mut on, 3);
    water(&mut on, 0, 1, 0, ROCK);
    water(&mut on, 1, 1, 0, ROCK);
    settle_until_asleep(&mut on, 2);
    let mut off = on.clone();
    off.set_water_sleep(awake_only());
    for w in [&mut on, &mut off] {
        water(w, 0, 1, 0, 0.5);
    }
    track_exactly(&mut on, &mut off, 60, "inflow");
    assert!(
        at(&on, 2, 1) > 0.0,
        "the inflow never crossed the sleeping film"
    );
    assert!(
        on.water_sleep_stats().wakes >= 2,
        "{:?}",
        on.water_sleep_stats()
    );
}

/// A sleeping 3/8 film on soil wakes when its floor turns to rock or bedrock, despite
/// unchanged solidity. It gives its 1/8 excess over rock's 1/4 retention exactly as an
/// awake twin does, also with a floor on either side of the soil-mask word boundary.
#[test]
fn a_sleeping_film_wakes_when_its_floor_turns_from_soil_to_rock() {
    for (height, floor) in [(6, 1), (136, 127), (136, 128)] {
        for material in [Material::Rock, Material::Bedrock] {
            let mut on = soil_shelf(height, floor, asleep_ok());
            settle_until_asleep(&mut on, 1);
            let mut off = on.clone();
            off.set_water_sleep(awake_only());
            let solid_version = on.solid_version();
            let wakes = on.water_sleep_stats().wakes;
            for w in [&mut on, &mut off] {
                set(w, 0, floor, 0, material);
            }
            assert_eq!(on.solid_version(), solid_version, "solidity did not change");
            track_exactly(&mut on, &mut off, 20, "floor edit");
            assert_eq!(at(&on, 0, floor + 1), ROCK);
            assert_eq!(at(&on, 1, floor + 1), 0.125);
            assert!(on.water_sleep_stats().wakes > wakes, "the edited film woke");
        }
    }
}

// ------------------------------------------------------------- serial and pooled

/// The serial driver and the pooled one at 2 and 4 threads move the same water to the
/// bit and make the same sleep decisions, over 160 columns (three chunks) of films around
/// both depths, on soil, rock and bedrock, with a top-up and a soil → rock edit mid-run;
/// for a world 6 rows tall (one mask word) and 136 (two, the floors at rows 126–128 so films
/// sit on both sides of the word boundary).
#[test]
fn serial_and_pooled_drivers_agree_to_the_bit_with_films() {
    for height in [6u32, 136] {
        let width = 160u32;
        let mut base = World::empty(cfg(width, height, ROCK, SOIL, asleep_ok()));
        for x in 0..width as i64 {
            let floor = if height > 128 {
                126 + (x % 3) as u32
            } else {
                1 + (x % 2) as u32
            };
            let kind = x % 8;
            if kind == 0 {
                wall(&mut base, x);
                continue;
            }
            for y in 1..floor {
                set(&mut base, x, y, 0, Material::Rock);
            }
            let top = if kind % 2 == 1 {
                Material::Soil
            } else {
                Material::Rock
            };
            set(&mut base, x, floor, 0, top);
            let film = match kind {
                1 => 0.375,  // soil: held
                2 => 0.3125, // rock: excess 1/16
                3 => 0.5625, // soil: excess 1/16
                4 => 0.25,   // rock: at the depth
                5 => 0.0,    // soil: dry
                6 => 1.5,    // rock: deep
                _ => 0.125,  // soil: under the depth
            };
            let mut left = film;
            let mut y = floor + 1;
            while left > 0.0 && y < height {
                water(&mut base, x, y, 0, f64::min(left, 1.0));
                left -= 1.0;
                y += 1;
            }
        }
        let run = |threads: usize| {
            let mut w = base.clone();
            let mut serial = Serial::default();
            let mut pooled = Parallel::new(threads.max(1));
            let mut out = Vec::new();
            for s in 0..120 {
                if s == 40 {
                    for x in [1i64, 63, 130] {
                        let floor = if height > 128 {
                            126 + (x % 3) as u32
                        } else {
                            1 + (x % 2) as u32
                        };
                        // What a cell takes depends only on its water, the same for
                        // both drivers; no fixture assertion on it.
                        w.apply(Command::AddWater {
                            x,
                            y: floor + 1,
                            z: 0,
                            volume_m3: 0.25,
                        });
                    }
                }
                if s == 70 {
                    let x = 97i64; // kind 1, a held soil film
                    let floor = if height > 128 {
                        126 + (x % 3) as u32
                    } else {
                        1 + (x % 2) as u32
                    };
                    set(&mut w, x, floor, 0, Material::Rock);
                }
                fall(&mut w, threads);
                if threads == 1 {
                    exchange_with(&mut w, &mut serial);
                } else {
                    exchange_with(&mut w, &mut pooled);
                }
                out.push((bits(&w), w.water_sleep_stats()));
            }
            assert!(
                residual(&w).abs() < 1e-11,
                "height {height}, {threads} threads: ledger"
            );
            out
        };
        let serial = run(1);
        assert!(
            serial.first().map(|f| &f.0) != serial.last().map(|f| &f.0),
            "height {height}: nothing moved"
        );
        assert!(
            serial.last().expect("ran").1.sleeps > 0,
            "height {height}: nothing slept"
        );
        for threads in [2usize, 4] {
            let pooled = run(threads);
            for (s, (a, b)) in serial.iter().zip(&pooled).enumerate() {
                assert!(
                    a.0 == b.0,
                    "height {height}, {threads} threads, substep {s}: water"
                );
                assert_eq!(
                    a.1, b.1,
                    "height {height}, {threads} threads, substep {s}: sleep"
                );
            }
        }
    }
}

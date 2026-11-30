//! Exchange-level dry-receiver test: do not let the preceding fall refill the
//! receiver and conceal a broken pipe-owned stack skip.
use cubarium_rules::water::host::{ExchangeBackend, Serial};
use cubarium_rules::water::sleep::SleepPass;
use cubarium_rules::water::{Grid, Params};

#[test]
fn rearmed_sleeping_stack_drains_a_dried_receiver() {
    for height in [7, 132] {
        let grid = Grid {
            width: 3,
            depth: 1,
            height,
            wrap_z: false,
        };
        let words = grid.mask_words();
        let plane = grid.plane();
        // Repeat above row 128 to exercise both mask layouts.
        let bed = if height > 128 { 128 } else { 1 };
        let mut free = vec![0.0; grid.cells()];
        let mut wet = vec![0u128; plane * words];
        let mut void = wet.clone();
        for c in 0..2 {
            for y in bed..height {
                void[c * words + y / 128] |= 1 << (y % 128);
            }
        }
        for c in 0..2 {
            for (y, amount) in [(bed, 1.0), (bed + 1, 1.0), (bed + 2, 0.5)] {
                free[y * plane + c] = amount;
                wet[c * words + y / 128] |= 1 << (y % 128);
            }
        }
        let sky = [bed as u32, bed as u32, height as u32];
        let p = Params {
            min_spread: 1e-7,
            transfer_cap: 0.0,
            deadband: 1e-4,
            retain_rock: 0.0,
            retain_soil: 0.0,
        };
        let mut backend = Serial::default();
        let asleep = [1, 1, 0];
        let mut woke = [0; 3];
        let mut gave = [0; 3];
        let mut took = [0; 3];
        // Warm the same backend on supported, sleeping stacks which the shortcut skips.
        backend.exchange_sleeping(
            grid,
            &mut free,
            &void,
            &[],
            &sky,
            &mut wet,
            &p,
            Some(&mut SleepPass {
                columns: None,
                asleep: &asleep,
                heads: &[0; 3],
                woke: &mut woke,
                gave: &mut gave,
                took: &mut took,
            }),
        );
        assert_eq!(free[bed * plane], 1.0);
        assert_eq!(woke, [0; 3]);
        // A sink has dried the bottom receiver; a disturbance has made its sleeping
        // pond eligible for inspection. No terrain changed, and the neighbour remains
        // a supported stack with no local face. Only a downward local offer can fill it.
        free[bed * plane] = 0.0;
        wet[bed / 128] &= !(1 << (bed % 128));
        let total: f64 = free.iter().sum();
        backend.exchange_sleeping(
            grid,
            &mut free,
            &void,
            &[],
            &sky,
            &mut wet,
            &p,
            Some(&mut SleepPass {
                columns: None,
                asleep: &asleep,
                heads: &[1, 1, 0],
                woke: &mut woke,
                gave: &mut gave,
                took: &mut took,
            }),
        );
        assert!(
            free[bed * plane] > 0.0,
            "height {height}: shortcut stranded water above a dried receiver"
        );
        assert_ne!(
            woke[0], 0,
            "height {height}: skipped stack never re-armed its wake"
        );
        assert_ne!(gave[0], 0);
        assert!((free.iter().sum::<f64>() - total).abs() < 1e-12);
        assert!(free.iter().all(|v| (0.0..=1.0).contains(v)));
        // The plain, awake exchange must put the same water in the same cells.
        let mut awake_free = vec![0.0; grid.cells()];
        let mut awake_wet = vec![0u128; plane * words];
        for c in 0..2 {
            for (y, amount) in [
                (bed, if c == 0 { 0.0 } else { 1.0 }),
                (bed + 1, 1.0),
                (bed + 2, 0.5),
            ] {
                awake_free[y * plane + c] = amount;
                if amount > 0.0 {
                    awake_wet[c * words + y / 128] |= 1 << (y % 128);
                }
            }
        }
        Serial::default().exchange_sleeping(
            grid,
            &mut awake_free,
            &void,
            &[],
            &sky,
            &mut awake_wet,
            &p,
            None,
        );
        assert_eq!(
            free, awake_free,
            "height {height}: waking changed the exchange"
        );
        assert_eq!(wet, awake_wet);
    }
}

// ---------------------------------------------------------------- WATER-CPU: the pipes' marks

/// A three-column level pond, one mask word: every column void from row 1, filled to 1.5
/// cells, sky-open from row 1 (so the pipes own every face between them and the local
/// exchange offers nothing there).
fn level_pond() -> (Grid, Vec<f64>, Vec<u128>, Vec<u128>, [u32; 3]) {
    let grid = Grid { width: 3, depth: 1, height: 5, wrap_z: false };
    let plane = grid.plane();
    let mut free = vec![0.0; grid.cells()];
    let mut wet = vec![0u128; plane];
    let mut void = vec![0u128; plane];
    for c in 0..3 {
        for y in 1..5 {
            void[c] |= 1 << y;
        }
        free[plane + c] = 1.0;
        free[2 * plane + c] = 0.5;
        wet[c] |= 0b110;
    }
    (grid, free, wet, void, [1, 1, 1])
}

const POND: Params = Params { min_spread: 1e-7, transfer_cap: 0.0, deadband: 1e-4, retain_rock: 0.0, retain_soil: 0.0 };

/// The local exchange runs after the virtual pipes in a substep and adds its marks to theirs
/// (`Sleep::pass_more`): a column the pipes marked as fed (`took`) or as giving (`gave`) keeps
/// the mark when the local exchange moves nothing into or out of it. Overwriting `took` here
/// let a column fed across a stirring face count as at rest, fall asleep, and be woken by the
/// same inflow a few substeps later (WATER-AWAKE's flicker class).
#[test]
fn the_local_exchange_adds_to_the_pipes_marks_and_never_clears_them() {
    let run = |backend: &mut dyn ExchangeBackend, label: &str| {
        let (grid, mut free, mut wet, void, sky) = level_pond();
        let before = free.clone();
        let asleep = [0u8; 3];
        // As the pipes would leave them: column 1 fed, column 2 giving.
        let (mut woke, mut gave, mut took) = ([0u8; 3], [0u8, 0, 1], [0u8, 1, 0]);
        backend.exchange_sleeping(
            grid,
            &mut free,
            &void,
            &[],
            &sky,
            &mut wet,
            &POND,
            Some(&mut SleepPass { columns: None, asleep: &asleep, heads: &[1; 3], woke: &mut woke, gave: &mut gave, took: &mut took }),
        );
        assert_eq!(free, before, "{label}: fixture: the local exchange moved level sky-open water");
        assert_eq!(took, [0, 1, 0], "{label}: the pipes' `took` must survive the local exchange");
        assert_eq!(gave, [0, 0, 1], "{label}: the pipes' `gave` must survive the local exchange");
        assert_eq!(woke, [0; 3], "{label}");
    };
    run(&mut Serial::default(), "serial");
    #[cfg(feature = "par")]
    run(&mut cubarium_rules::water::host::Parallel::new(2), "parallel");
}

/// The local exchange's own `took` still lands, on top of the pipes' marks: water it moves
/// into a column marks that column. Column 0's water stands over a dry cell of its own, so
/// the local rule's downward offer feeds column 0 itself (no sky, so it owns every face).
#[test]
fn the_local_exchange_still_marks_what_it_feeds() {
    let run = |backend: &mut dyn ExchangeBackend, label: &str| {
        let (grid, mut free, mut wet, void, _) = level_pond();
        let plane = grid.plane();
        // Column 0: its bottom cell emptied, the water above it hanging over room.
        free[plane] = 0.0;
        wet[0] &= !0b10;
        let total: f64 = free.iter().sum();
        let asleep = [0u8; 3];
        let (mut woke, mut gave, mut took) = ([0u8; 3], [0u8; 3], [0u8, 0, 1]);
        backend.exchange_sleeping(
            grid,
            &mut free,
            &void,
            &[],
            &[],
            &mut wet,
            &POND,
            Some(&mut SleepPass { columns: None, asleep: &asleep, heads: &[1; 3], woke: &mut woke, gave: &mut gave, took: &mut took }),
        );
        assert!((free.iter().sum::<f64>() - total).abs() < 1e-12, "{label}: conservation");
        assert_ne!(took[0], 0, "{label}: the column the local exchange fed is marked");
        assert_ne!(took[2], 0, "{label}: and the pipes' mark beside it stands");
    };
    run(&mut Serial::default(), "serial");
    #[cfg(feature = "par")]
    run(&mut cubarium_rules::water::host::Parallel::new(2), "parallel");
}

/// Through the sleep rule: with the pipes marking column 1 as fed every substep (a trickle
/// across a stirring face), columns 0 and 2 (level, unmarked) fall asleep after the rest
/// window and column 1 stays awake for as long as it is fed. Once the feed stops it falls
/// asleep too and stays asleep while nothing touches the pond (settled water stays asleep);
/// a stirring mark from the pipes (`woke`) wakes it again in that substep.
#[test]
fn a_column_fed_across_a_stirring_face_stays_awake_and_settled_water_stays_asleep() {
    use cubarium_rules::water::host::Exec;
    use cubarium_rules::water::sleep::{Sleep, SleepParams};
    use cubarium_rules::water::One;
    let rest = 4u32;
    let sp = SleepParams { eps: 1e-6, rest_substeps: rest, pool_wake: 0.0, edge_head: 0.0 };
    let (grid, mut free, mut wet, void, sky) = level_pond();
    let plane = grid.plane();
    let exec = Exec::serial();
    let mut sleep = Sleep::default();
    let mut backend = Serial::default();
    // One substep: the pipes' marks (`fed`, `stir`), then the local exchange, then the rule.
    let mut substep = |sleep: &mut Sleep, free: &mut Vec<f64>, wet: &mut Vec<u128>, fed: bool, stir: bool| {
        sleep.begin(plane);
        sleep.after_fall(&exec, grid, One, wet, &[], &[]);
        let pass = sleep.pass();
        if fed {
            pass.took[1] = 1;
        }
        if stir && pass.asleep[1] != 0 {
            pass.woke[1] = 1;
            pass.took[1] = 1;
        }
        let mut pass = sleep.pass_more();
        backend.exchange_sleeping(grid, free, &void, &[], &sky, wet, &POND, Some(&mut pass));
        sleep.update(&exec, grid, One, free, wet, &void, &sp);
    };
    for k in 0..4 * rest {
        substep(&mut sleep, &mut free, &mut wet, true, false);
        assert!(!sleep.is_asleep(1), "substep {k}: a fed column fell asleep");
    }
    assert!(sleep.is_asleep(0) && sleep.is_asleep(2), "the level, unfed columns sleep");
    let wakes = sleep.stats.wakes;
    for _ in 0..rest {
        substep(&mut sleep, &mut free, &mut wet, false, false);
    }
    assert!(sleep.is_asleep(1), "once the feed stops, the column sleeps");
    for _ in 0..8 * rest {
        substep(&mut sleep, &mut free, &mut wet, false, false);
    }
    assert!((0..3).all(|c| sleep.is_asleep(c)), "settled water stays asleep");
    assert_eq!(sleep.stats.wakes, wakes, "nothing woke the settled pond");
    substep(&mut sleep, &mut free, &mut wet, false, true);
    assert!(!sleep.is_asleep(1), "a stirring face wakes the sleeper");
}

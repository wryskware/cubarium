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

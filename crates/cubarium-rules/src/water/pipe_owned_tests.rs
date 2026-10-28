//! The shortcut must emit the same offers as the unfiltered offer walk.
use super::*;

#[test]
fn pipe_owned_stacks_preserve_offers_at_caves_gaps_and_word_boundaries() {
    for base in [0, 125, 252] {
        for scenario in 0..9 {
            let grid = Grid {
                width: 3,
                depth: 1,
                height: base + 10,
                wrap_z: false,
            };
            let plane = grid.plane();
            let layout = Stride(grid.mask_words());
            let mut free = vec![0.0; grid.cells()];
            let mut wet = vec![0; plane * layout.words()];
            let mut void = wet.clone();
            let mut sky = vec![(base + 2) as u32, (base + 2) as u32, (base + 7) as u32];
            for col in 0..plane {
                for y in sky[col] as usize..grid.height {
                    void[layout.index(col, y)] |= 1 << (y % MASK_ROWS);
                }
            }
            for col in 0..2 {
                for y in base + 2..=base + 6 {
                    free[y * plane + col] = if y < base + 6 { 1.0 } else { 0.4 };
                }
            }
            match scenario {
                // A cave in the high bank, below its separate sky-open run.
                1 => {
                    for y in base + 3..=base + 5 {
                        void[layout.index(2, y)] |= 1 << (y % MASK_ROWS);
                    }
                }
                // Own roof: local exchange keeps all its horizontal faces.
                2 => {
                    sky[1] = grid.height as u32;
                    for y in base + 4..=base + 6 {
                        free[y * plane] = 0.0;
                    }
                }
                // Falling bottom over a gap, then a near-full internal receiver.
                3 | 8 => {
                    free[(base + 2) * plane + 1] = 0.0;
                }
                4 => {
                    free[(base + 3) * plane + 1] = 1.0 - ROOM_EPS / 2.0;
                }
                // Thin film and a dry pipe receiver.
                5 => {
                    for y in base + 2..=base + 6 {
                        free[y * plane] = 0.0;
                    }
                    free[(base + 2) * plane] = 1e-8;
                }
                6 => {
                    for y in base + 2..=base + 6 {
                        free[y * plane] = 0.0;
                    }
                }
                7 => {
                    sky.clear();
                }
                _ => {}
            }
            for (i, &v) in free.iter().enumerate() {
                if v > 0.0 {
                    wet[layout.index(i % plane, i / plane)] |= 1 << ((i / plane) % MASK_ROWS);
                }
            }
            let mut head = free.clone();
            let mut full = wet.clone();
            for col in 0..plane {
                column_heads_words(
                    grid,
                    layout,
                    col,
                    layout.column(&wet, col),
                    &mut full[col * layout.words()..(col + 1) * layout.words()],
                    &free,
                    |i, h| head[i] = h,
                );
            }
            // A dry receiver's old cached head must not block the falling stack.
            if scenario == 8 {
                head[(base + 2) * plane + 1] = (grid.height + 1) as f64;
            }
            let mut drive = head.clone();
            // Even a nonphysical driver-supplied head must keep a tiny downward offer.
            if scenario == 4 {
                drive[(base + 4) * plane + 1] += 0.5;
            }
            let field = Field {
                grid,
                layout,
                free: &free,
                void: &void,
                soil: &[],
                sky: &sky,
                wet: &wet,
                full: &full,
                head: &head,
                drive: &drive,
            };
            let params = Params {
                min_spread: 1e-7,
                transfer_cap: 0.75,
                deadband: 1e-9,
                retain_rock: 0.01,
                retain_soil: 0.02,
            };
            let mut emitted = [Vec::new(), Vec::new()];
            for (i, enabled) in [false, true].into_iter().enumerate() {
                for col in 0..plane {
                    column_edges_inner(
                        &field,
                        &params,
                        col,
                        |from, n, to, q| emitted[i].push((col, from, n, to, q.to_bits())),
                        enabled,
                    );
                }
            }
            assert_eq!(emitted[0], emitted[1], "base={base}, scenario={scenario}");
            if matches!(scenario, 1 | 2 | 3 | 4 | 8) {
                assert!(
                    !emitted[1].is_empty(),
                    "fixture must exercise a local transfer"
                );
            }
            if scenario == 0 {
                assert!(emitted[1].is_empty());
            }
        }
    }
}

#[path = "pipe_owned_independent_tests.rs"]
mod independent;

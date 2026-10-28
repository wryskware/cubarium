use super::*;

#[test]
fn drying_only_rechecks_adjacent_sleepers_once() {
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(2)
        .build()
        .unwrap();
    for parallel in [false, true] {
        let exec = if parallel {
            Exec::on(&pool)
        } else {
            Exec::serial()
        };
        for y in [0, 128] {
            for sleeping in [false, true] {
                let grid = Grid {
                    width: 5,
                    depth: 1,
                    height: y + 1,
                    wrap_z: false,
                };
                let plane = grid.plane();
                let layout = super::super::Stride(grid.mask_words());
                let mut wet = vec![0; plane * grid.mask_words()];
                let mut free = vec![0.0; grid.cells()];
                for col in 0..plane {
                    wet[grid.mask_index(col, y)] = 1 << (y % 128);
                    free[y * plane + col] = 1.0;
                }
                let void = wet.clone();
                let params = SleepParams {
                    eps: 1e-6,
                    rest_substeps: 1,
                    pool_wake: 0.0,
                    edge_head: 0.0,
                };
                let mut state = Sleep::default();
                state.begin(plane);
                state.after_fall(&exec, grid, layout, &wet, &[], &[]);
                state.update(&exec, grid, layout, &free, &wet, &void, &params);
                assert!((0..plane).all(|col| state.is_asleep(col)));
                if !sleeping {
                    state.wake(2);
                    state.begin(plane);
                }
                // An external loss removes the column from the wet set. The fall reports
                // it as woken only if it was still asleep; both paths must invalidate rest.
                wet[grid.mask_index(2, y)] = 0;
                free[y * plane + 2] = 0.0;
                let woken: &[u32] = if sleeping { &[2] } else { &[] };
                state.after_fall(&exec, grid, layout, &wet, woken, &[]);
                assert_eq!(state.heads, [0, 1, 0, 1, 0]);
                assert_eq!(state.run, [0; 5], "dry columns do not run exchange");
                // With no transfer, only this check is invalidated. Permanently dry ground
                // does not keep the neighbouring lake looking on every substep.
                state.update(&exec, grid, layout, &free, &wet, &void, &params);
                state.after_fall(&exec, grid, layout, &wet, &[], &[]);
                assert_eq!(state.heads, [0; 5]);
            }
        }
    }
}

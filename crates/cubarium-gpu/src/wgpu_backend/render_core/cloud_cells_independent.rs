//! Cloud updates must keep the same weather, sun exposure and visible patch boundaries.
use super::*;

#[test]
fn changing_one_input_at_a_time_matches_filling_from_scratch() {
    let initial = Fill {
        look: CloudLook::Blocky,
        map: [91, 40, 53],
        wrap_z: false,
        base: 7.0,
        thickness: 40.0,
        size: 31.0,
        cell: 8.0,
        cover: 0.0,
        storm: 0.0,
    };
    let cloudy = Fill { cover: 0.5, ..initial };
    let storm = Fill { storm: 0.75, ..cloudy };
    let finer = Fill { size: 16.0, ..storm };
    let torus = Fill { wrap_z: true, ..finer };
    let decks = Fill { look: CloudLook::Decks, ..torus };
    // Same cell counts, different world positions for sampling the field.
    let wider = Fill { map: [90, 40, 55], ..decks };
    let mut live = CloudCells::default();
    for fill in [initial, cloudy, storm, finer, torus, decks, wider, decks, torus, finer, storm, cloudy, initial] {
        live.sync(Some(&fill), None);
        let grid = live.grid().unwrap();
        let fresh = CloudGrid::fill(&fill);
        assert_eq!((grid.frame, grid.wrap_z), (fresh.frame, fresh.wrap_z));
        let [nx, layers, nz] = fresh.frame.n.map(|n| n as i32);
        for z in 0..nz {
            for x in 0..nx {
                let col = (z * nx + x) as usize;
                let [field, count] = grid.columns()[col];
                let [expected, filled] = fresh.columns()[col];
                // Allow rounding in the smooth shadow field. The layer count is discrete.
                assert!((field - expected).abs() < 1e-5, "column {col} in {fill:?}: {field} vs {expected}");
                assert_eq!(count, filled, "column {col} in {fill:?}");
                for y in 0..layers {
                    assert_eq!(grid.at(x, y, z), fresh.at(x, y, z), "({x},{y},{z}) in {fill:?}");
                }
            }
        }
    }
}

#[test]
fn sunlight_crosses_stretched_cells_and_wrapped_seams_from_each_origin() {
    let frame = Frame::of([42, 32, 31], 3.0, 40.0, 8.0);
    let [nx, ny, nz] = frame.n.map(|n| n as i32);
    for wrap in [false, true] {
        let mut grid = CloudGrid::empty(frame, wrap);
        for y in 0..ny {
            for z in 0..nz {
                for x in 0..nx {
                    if (2 * x + y + 3 * z) % 7 != 0 {
                        grid.set(x, y, z, 120);
                    }
                }
            }
        }
        // Directions in cell units. Odd denominators avoid rays hitting a face exactly.
        // Even the low ray leaves these five layers in 50 steps, after several laps.
        for ray in [[4i32, 3, -7], [-11, 1, 3], [2, 5, 1]] {
            let major = ray.map(i32::abs).into_iter().max().unwrap();
            let world: [f32; 3] = std::array::from_fn(|a| ray[a] as f32 * frame.cs[a]);
            let length = world.iter().map(|v| v * v).sum::<f32>().sqrt();
            let depths = sun_depth(&grid, world.map(|v| v / length));
            assert_eq!(depths.len(), (nx * ny * nz) as usize);
            for (n, &actual) in depths.iter().enumerate() {
                let n = n as i32;
                let (x, y, z) = (n % nx, n / (nx * nz), n / nx % nz);
                let mut hits = 0;
                if grid.at(x, y, z) != 0 {
                    for step in 1..=ny * major {
                        // Sample the line directly at a whole number of major-axis cells.
                        let [dx, dy, dz] = ray.map(|d| (d * step + major / 2).div_euclid(major));
                        hits += u8::from(grid.at(x + dx, y + dy, z + dz) != 0);
                    }
                }
                assert_eq!(actual, hits.min(DEPTH_MAX), "ray {ray:?} from ({x},{y},{z}), wrap_z={wrap}");
            }
        }
    }
}

#[test]
fn shaded_faces_belong_to_the_patch_at_their_corner_including_the_far_ring_edge() {
    let side = CHUNK_VOXELS / 2.0; // exactly two cells per patch
    for [nx, ny, nz] in [[1u16, 1, 1], [5, 2, 4]] {
        for wrap in [false, true] {
            let frame = Frame { n: [nx, ny, nz].map(u32::from), cs: [side; 3], floor: 13.0 };
            let mut grid = CloudGrid::empty(frame, wrap);
            let mut from = vec![0; (nx * ny * nz) as usize];
            let mut to = from.clone();
            let mut put = |x: u16, y: u16, z: u16, density, a, b| {
                grid.set(x.into(), y.into(), z.into(), density);
                let n = ((y * nz + z) * nx + x) as usize;
                from[n] = a;
                to[n] = b;
            };
            put(nx - 1, 0, nz - 1, 64, 7, 2);
            if ny > 1 {
                put(4, 1, 3, 224, 3, 6);
                // A flat strip crossing a patch boundary.
                for x in 1..=3 {
                    put(x, 0, 0, 128, 1, 5);
                }
            }
            let (faces, chunks) = chunked(&frame, mesh_with(&grid, Some((&from, &to))));
            let mut remaining = faces.as_slice();
            let mut previous = None;
            for c in chunks {
                assert_eq!(c.first as usize, faces.len() - remaining.len());
                let (run, rest) = remaining.split_at(c.count as usize);
                remaining = rest;
                let patch = |q: &Quad| (q.at[2].min(nz - 1) / 2, q.at[0] / 2);
                let owner = patch(&run[0]);
                assert!(previous < Some(owner), "patch {owner:?} repeated or out of order");
                previous = Some(owner);
                let (mut lo, mut hi) = run[0].bounds(&frame);
                for q in run {
                    assert_eq!(patch(q), owner, "{q:?}");
                    let (a, b) = q.bounds(&frame);
                    for i in 0..3 {
                        lo[i] = lo[i].min(a[i]);
                        hi[i] = hi[i].max(b[i]);
                    }
                }
                assert_eq!((c.lo, c.hi), (lo, hi), "patch {owner:?}");
            }
            assert!(remaining.is_empty());
            let shade = |axis: u8, at: [u16; 3]| faces.iter().find(|q| q.axis == axis && q.at == at).map(|q| (q.sign, q.bucket, q.depth));
            if !wrap || nz > 1 {
                let end = if wrap { 0 } else { nz };
                assert_eq!(shade(2, [nx - 1, 0, end]), Some((1, 2, [7, 2])));
            }
            if ny > 1 {
                assert_eq!(shade(1, [1, 1, 0]), Some((1, 4, [1, 5])));
                // The layer boundary takes the denser cell and the shallower depth at each sun step.
                assert_eq!(shade(1, [4, 1, 3]), Some((0, 7, [3, 2])));
                assert_eq!(shade(0, [0, 1, 3]), Some((1, 7, [3, 6])));
            } else {
                assert_eq!(shade(1, [0, 1, 0]), Some((1, 2, [7, 2])));
            }
        }
    }
}

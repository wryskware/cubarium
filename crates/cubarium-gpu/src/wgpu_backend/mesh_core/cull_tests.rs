use super::super::super::render_core::camera::CoreCamera;
use super::*;

#[test]
fn sun_chunk_list_tracks_receivers_and_nonempty_slots_across_pool_moves() {
    use crate::wgpu_backend::render_core::SunPath;
    // Two chunks on each axis, a vertical sun, only the near-left tile in use.
    let h = 2 * CHUNK;
    let mut frame = SunFrame::new(SunPath::FILTERED_MAP, (h, h, h), true, [0., 1., 0.]).unwrap();
    frame.receiver_axes = Some((vec![true, false], vec![true, false]));
    let centre = frame.laps.iter().position(|&lap| lap == (0, 0)).unwrap();
    let scale = 2. / h as f32;
    let vp = [
        [scale, 0., 0., 0.], [0., 0., 1. / h as f32, 0.],
        [0., -scale, 0., 0.], [-1., 1., 0., 1.],
    ];
    let mut slots = [Slot { quads: 1, ..Slot::default() }; 8];
    let mut cull = SunCull::default();
    let mut check = |f: &SunFrame, slots: &[Slot], top, expected: &[u32]| {
        cull.select([h; 3], [2; 3], slots, f, top, &vp);
        for i in 0..f.laps.len() {
            assert_eq!(cull.lap(i), if i == centre { expected } else { &[] });
        }
    };
    check(&frame, &slots, h, &[0, 1]);
    slots[0].base = 36;
    slots[0].quads = 3;
    check(&frame, &slots, h, &[0, 1]);
    check(&frame, &slots, CHUNK, &[0]);
    slots[0].quads = 0;
    check(&frame, &slots, CHUNK, &[]);
    // The number of nonempty slots stays the same. A different chunk is empty.
    slots[0].quads = 1;
    slots[2].quads = 0;
    check(&frame, &slots, CHUNK, &[0]);
    frame.receiver_axes.as_mut().unwrap().0.reverse();
    check(&frame, &slots, CHUNK, &[]);
    check(&frame, &slots, h, &[3]);
}

fn reference(
    world: [u32; 3],
    c: [u32; 3],
    slots: &[Slot],
    wrap_z: bool,
    view: &CoreView,
    top: u32,
    glyphs: bool,
) -> Draws {
    let [w, _, d] = world;
    let wf = w as f32;
    let levels = top.div_ceil(CHUNK).min(c[1]);
    let mut out = Draws {
        laps: Vec::new(),
        glyph_laps: Vec::new(),
        args: Vec::new(),
        quads: 0,
    };
    let mut gargs: Vec<[u32; 5]> = Vec::new();
    let dims = [wf, top as f32, d as f32];
    // WRAP-RENDER: each lap pair whose copy is in view at all (a ring's: one row of them).
    let laps = laps_2d(view, dims, wrap_z, 0.0);
    for (lap, lz) in laps.in_view(view, dims, 0.0) {
        let dx = lap as f32 * wf;
        let dz = lz as f32 * d as f32;
        let entry = lap_entry(wrap_z, lap, lz);
        let (first, gfirst) = (out.args.len(), gargs.len());
        for cz in 0..c[2] {
            let z0 = dz + (cz * CHUNK) as f32;
            let z1 = dz + ((cz + 1) * CHUNK).min(d) as f32;
            for cx in 0..c[0] {
                let x0 = dx + (cx * CHUNK) as f32;
                let x1 = dx + ((cx + 1) * CHUNK).min(w) as f32;
                if !in_view(&view.view_proj, [x0, 0.0, z0], [x1, top as f32, z1]) {
                    continue;
                }
                for cy in 0..levels {
                    let s = slots[((cz * c[0] + cx) * c[1] + cy) as usize];
                    if s.quads > 0 {
                        out.quads += u64::from(s.quads);
                        push_draw(&mut out.args, first, s.base, s.quads);
                    }
                    if glyphs && s.glyphs > 0 {
                        out.quads += u64::from(s.glyphs);
                        push_draw(&mut gargs, gfirst, s.base + 4 * s.quads, s.glyphs);
                    }
                }
            }
        }
        if out.args.len() > first {
            out.laps
                .push((entry, first as u32, (out.args.len() - first) as u32));
        }
        if gargs.len() > gfirst {
            out.glyph_laps
                .push((entry, gfirst as u32, (gargs.len() - gfirst) as u32));
        }
    }
    let n = out.args.len() as u32;
    for l in &mut out.glyph_laps {
        l.1 += n;
    }
    out.args.extend(gargs);
    out
}

fn fixture(world: [u32; 3]) -> ([u32; 3], Vec<Slot>) {
    let c = world.map(|n| n.div_ceil(CHUNK));
    let mut base = 0;
    let slots = (0..c.iter().product::<u32>())
        .map(|i| {
            // Empty columns, empty individual slots, glyph-only slots, contiguous
            // runs and gaps exercise both draw lists and their merging boundaries.
            let empty = (i / c[1]) % 7 == 0;
            let quads = if empty || i % 5 == 0 { 0 } else { 1 + i % 31 };
            let glyphs = if empty { 0 } else { i % 3 };
            let s = Slot {
                base,
                quads,
                glyphs,
                ..Default::default()
            };
            base += 4 * (quads + glyphs + u32::from(i % 11 == 0));
            s
        })
        .collect();
    (c, slots)
}

fn views() -> Vec<(&'static str, CoreView)> {
    let size = (1920, 1080);
    vec![
        (
            "normal",
            CoreCamera::perspective([256.0, 24.0, 256.0], 30.0, 40.0, 35.0, 600.0).view(size),
        ),
        (
            "far-horizon",
            CoreCamera::perspective([256.0, 24.0, 256.0], 0.0, 5.0, 35.0, 4096.0).view(size),
        ),
        (
            "straight-down",
            CoreCamera::perspective([256.0, 0.0, 256.0], 0.0, 90.0, 35.0, 600.0).view(size),
        ),
        // Left screen edge crosses x=64, a parent's right edge, by a fraction.
        (
            "super-edge",
            CoreCamera::orthographic([95.99, 16.0, 64.0], 0.0, 90.0, 36.0).view(size),
        ),
    ]
}

#[test]
fn hierarchical_draws_equal_reference_in_order() {
    for world in [[512, 64, 512], [83, 33, 69]] {
        let (c, slots) = fixture(world);
        let mut cull = Cull::default();
        for wrap_z in [false, true] {
            for (name, view) in views() {
                for top in [world[1], 17, 0, world[1]] {
                    for glyphs in [false, true] {
                        cull.draws(world, c, &slots, wrap_z, &view, top, glyphs);
                        assert_eq!(
                            cull.out,
                            reference(world, c, &slots, wrap_z, &view, top, glyphs),
                            "{name}, world={world:?}, torus={wrap_z}, top={top}, glyphs={glyphs}"
                        );
                    }
                }
            }
        }
        // An entirely empty mesh still uses the same column boxes.
        let empty = vec![Slot::default(); slots.len()];
        for (_, view) in views() {
            cull.draws(world, c, &empty, true, &view, world[1], true);
            assert_eq!(
                cull.out,
                reference(world, c, &empty, true, &view, world[1], true)
            );
        }
    }
}

#[test]
fn super_edge_view_partially_intersects_a_group() {
    let view = views()
        .into_iter()
        .find(|(name, _)| *name == "super-edge")
        .unwrap()
        .1;
    assert!(in_view(
        &view.view_proj,
        [0.0, 0.0, 64.0],
        [64.0, 64.0, 128.0]
    ));
    assert!(in_view(
        &view.view_proj,
        [48.0, 0.0, 64.0],
        [64.0, 64.0, 80.0]
    ));
    assert!(!in_view(
        &view.view_proj,
        [32.0, 0.0, 64.0],
        [48.0, 64.0, 80.0]
    ));
}

#[test]
fn super_bounds_are_child_unions_and_only_rebuild_on_bound_changes() {
    let world = [83, 33, 69];
    let mut cull = Cull::default();
    cull.bounds(world, 17);
    let before = cull.bounds.as_ptr();
    // The fast path leaves the cached boxes untouched.
    cull.bounds[0].hi[1] = 123.0;
    cull.bounds(world, 17);
    assert_eq!(cull.bounds.as_ptr(), before);
    assert_eq!(cull.bounds[0].hi[1], 123.0);
    cull.bounds(world, 0);
    let nx = world[0].div_ceil(CHUNK);
    let nz = world[2].div_ceil(CHUNK);
    for gz in 0..nz.div_ceil(SIDE) {
        for gx in 0..nx.div_ceil(SIDE) {
            let b = cull.bounds[(gz * nx.div_ceil(SIDE) + gx) as usize];
            let mut lo = [f32::INFINITY; 3];
            let mut hi = [f32::NEG_INFINITY; 3];
            for cz in gz * SIDE..((gz + 1) * SIDE).min(nz) {
                for cx in gx * SIDE..((gx + 1) * SIDE).min(nx) {
                    let child_lo = [(cx * CHUNK) as f32, 0.0, (cz * CHUNK) as f32];
                    let child_hi = [
                        ((cx + 1) * CHUNK).min(world[0]) as f32,
                        0.0,
                        ((cz + 1) * CHUNK).min(world[2]) as f32,
                    ];
                    for axis in 0..3 {
                        lo[axis] = lo[axis].min(child_lo[axis]);
                        hi[axis] = hi[axis].max(child_hi[axis]);
                    }
                }
            }
            assert_eq!(b.lo, lo);
            assert_eq!(b.hi, hi);
        }
    }
}

#[test]
#[ignore = "study: run by name; CPU-only cull micro-benchmark"]
fn cull_cpu_microbenchmark() {
    use std::hint::black_box;
    const ITERATIONS: u32 = 100;
    let world = [512, 64, 512];
    let (c, slots) = fixture(world);
    for wrap_z in [false, true] {
        for (name, view) in views() {
            let mut cull = Cull::default();
            cull.draws(world, c, &slots, wrap_z, &view, world[1], true);
            assert_eq!(
                cull.out,
                reference(world, c, &slots, wrap_z, &view, world[1], true)
            );
            let start = Instant::now();
            for _ in 0..ITERATIONS {
                black_box(reference(
                    world,
                    c,
                    black_box(&slots),
                    wrap_z,
                    black_box(&view),
                    world[1],
                    true,
                ));
            }
            let before = start.elapsed().as_secs_f64() * 1000.0 / f64::from(ITERATIONS);
            let start = Instant::now();
            for _ in 0..ITERATIONS {
                cull.draws(
                    world,
                    c,
                    black_box(&slots),
                    wrap_z,
                    black_box(&view),
                    world[1],
                    true,
                );
                black_box(&cull.out);
            }
            let after = start.elapsed().as_secs_f64() * 1000.0 / f64::from(ITERATIONS);
            let dims = world.map(|n| n as f32);
            let laps = laps_2d(&view, dims, wrap_z, 0.0)
                .in_view(&view, dims, 0.0)
                .count();
            println!(
                "{} {name}: laps={laps} cull_ms {before:.4} -> {after:.4}",
                if wrap_z { "torus" } else { "ring" }
            );
        }
    }
}

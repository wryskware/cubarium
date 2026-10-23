//! WALK-SKIP on a device (labd, the 5090): the walk draws the same bytes with the skip on and
//! off, on hand-built worlds, across the ring's seam and after edits; the map the compute
//! pass keeps is the CPU's map of the same volume.
use super::*;
use crate::target::Headless;
use crate::voxel::*;
use crate::wgpu_backend::voxel::VoxelRenderer;

fn params(lit: bool) -> VoxelParams {
    VoxelParams {
        width: 40,
        height: 24,
        depth: 20,
        base: 150,
        raster_w: 160,
        raster_h: 150,
        lit,
        haze: 0.3,
        rock: [0.3, 0.25, 0.2],
        soil: [0.35, 0.2, 0.1],
        water_deep: [0.05, 0.1, 0.3],
        water_surface: [0.2, 0.5, 0.7],
        sky: [0.2, 0.3, 0.5],
        sky_horizon: [0.5, 0.6, 0.7],
        sun: [-0.4, 0.8, -0.4],
        ..crate::voxel::tests::params()
    }
}

fn rock() -> VoxelTexel {
    VoxelTexel::pack(2, 0, 0.0, true, 0.0, 0)
}

/// Ground rising to the back, an overhang, an arch, a pool and a fall, a trunk and a crown in
/// open air, a vine cell, and a ridge across the ring's seam (x = 39 and 0).
fn world(p: &VoxelParams) -> Vec<VoxelTexel> {
    let (w, h) = (p.width, p.height);
    let mut cells = vec![VoxelTexel::default(); p.voxel_count()];
    let mut set = |x: u32, y: u32, z: u32, t: VoxelTexel| cells[VoxelStaging::index(w, h, x, y, z)] = t;
    for x in 0..w {
        for z in 0..p.depth {
            let top = 1 + (z / 2 + x * 7 % 4).min(h - 3);
            for y in 0..top {
                set(x, y, z, VoxelTexel::pack(if y + 1 == top { 3 } else { 2 }, 0, 0.0, true, 0.3, 0));
            }
        }
    }
    for x in 4..10 {
        for z in 3..7 {
            set(x, 16, z, rock());
            set(x, 17, z, rock());
        }
    }
    for y in 0..13 {
        set(14, y, 5, rock());
        set(18, y, 5, rock());
    }
    for x in 14..19 {
        set(x, 13, 5, rock());
    }
    for x in 15..18 {
        for y in 0..13 {
            set(x, y, 5, VoxelTexel::default());
        }
    }
    for x in 20..27 {
        for y in 1..4 {
            set(x, y, 1, VoxelTexel::pack(0, 0, 0.7, false, 0.0, 0));
        }
    }
    for y in 4..18 {
        set(24, y, 0, VoxelTexel::pack(0, 0, 0.5, false, 0.0, 0));
    }
    for y in 8..16 {
        set(30, y, 2, VoxelTexel::pack(0, PART_TRUNK, 0.0, true, 0.0, 1));
    }
    for x in 29..32 {
        set(x, 16, 2, VoxelTexel::pack(0, PART_CROWN, 0.0, true, 0.0, 1));
    }
    set(33, 12, 1, VoxelTexel([1 << 5, 0x21, 0x07, 0]));
    for x in [38, 39, 0, 1] {
        for y in 0..15 {
            set(x, y, 3, rock());
        }
    }
    cells
}

/// Stage `cells`: the whole volume (`full`), or only the bricks that differ from `before`.
fn stage(r: &mut VoxelRenderer, cells: &[VoxelTexel], before: Option<&[VoxelTexel]>) {
    let p = r.params();
    assert!(r.stage([1; SLOW_PLANES], |st| {
        match before {
            None => st.owed.mark_full(),
            Some(before) => {
                for (i, (a, b)) in before.iter().zip(cells).enumerate() {
                    if a != b {
                        let i = i as u32;
                        let (x, y, z) = (i % p.width, (i / p.width) % p.height, i / (p.width * p.height));
                        st.owed.mark(brick_of(p.width, p.height, x, y, z));
                    }
                }
            }
        }
        write_upload(cells, p.width, p.height, p.depth, st.owed, st.voxels, st.carried);
        if before.is_some() {
            assert!(!st.carried.full, "the edit goes up as bricks");
        }
        st.roof.fill(0);
        st.glyphs.fill(0);
        st.sky.fill(255);
        st.canopy.fill(0);
        st.glow.fill(0);
        st.styles[1] = VoxelStyle::new([0.4, 0.25, 0.1], [0.2, 0.6, 0.2], [0.3, 0.7, 0.3]);
    }));
}

fn draw(gpu: &Gpu, r: &mut VoxelRenderer, target: &mut Headless, skip: bool) -> Vec<u8> {
    r.set_walk_skip(skip);
    target.draw(gpu, r, ()).unwrap();
    r.read_raster(gpu).unwrap()
}

fn open() -> Option<Gpu> {
    if env_override().is_some() {
        eprintln!("skipped: CUBARIUM_WALK_SKIP overrides the switch");
        return None;
    }
    match Gpu::open() {
        Ok(gpu) => Some(gpu),
        Err(_) => {
            eprintln!("skipped: no GPU device");
            None
        }
    }
}

/// **The skip changes no byte**, in both tiers, at the strip's own framing and turned half
/// way round the ring (the seam mid-raster), and after an edit that raises a pillar out of
/// open air, digs a column and drops water in: the map must follow the edit, or the pillar's
/// slabs are skipped and the pictures differ.
#[test]
fn the_walk_draws_the_same_bytes_with_the_skip_on_and_off() {
    let Some(gpu) = open() else { return };
    for lit in [false, true] {
        let p = params(lit);
        let mut r = VoxelRenderer::new(&gpu, p, &VoxelTextures::empty(p.s, p.rise)).unwrap();
        let mut target = Headless::new(&gpu, &r).unwrap();
        let cells = world(&p);
        stage(&mut r, &cells, None);
        for view in [0, (p.width * p.s / 2) as i32] {
            r.set_view_x(view);
            let off = draw(&gpu, &mut r, &mut target, false);
            let on = draw(&gpu, &mut r, &mut target, true);
            assert!(off == on, "lit {lit} view {view}: the skip changed the picture");
        }
        r.set_view_x(0);
        let unedited = draw(&gpu, &mut r, &mut target, true);
        let mut edited = cells.clone();
        for y in 0..20 {
            edited[VoxelStaging::index(p.width, p.height, 35, y, 1)] = rock();
        }
        for y in 0..p.height {
            edited[VoxelStaging::index(p.width, p.height, 9, y, 12)] = VoxelTexel::default();
        }
        edited[VoxelStaging::index(p.width, p.height, 12, 18, 2)] = VoxelTexel::pack(0, 0, 0.8, false, 0.0, 0);
        stage(&mut r, &edited, Some(&cells));
        let on = draw(&gpu, &mut r, &mut target, true);
        let off = draw(&gpu, &mut r, &mut target, false);
        assert!(on != unedited, "lit {lit}: the edit shows");
        assert!(off == on, "lit {lit}: the skip changed the edited picture");
        target.destroy(&gpu);
        r.destroy(&gpu);
    }
}

/// **The map on the device is the CPU's map of the volume**: after the first, whole upload,
/// and after a brick upload of an edit.
#[test]
fn the_compute_pass_keeps_the_cpu_map() {
    let Some(gpu) = open() else { return };
    let p = params(false);
    let mut r = VoxelRenderer::new(&gpu, p, &VoxelTextures::empty(p.s, p.rise)).unwrap();
    let mut target = Headless::new(&gpu, &r).unwrap();
    let cells = world(&p);
    stage(&mut r, &cells, None);
    target.draw(&gpu, &mut r, ()).unwrap();
    assert_eq!(r.read_walk_skip_map(&gpu).unwrap(), build_map(&cells, p.width, p.height, p.depth));
    let mut edited = cells.clone();
    for y in 0..22 {
        edited[VoxelStaging::index(p.width, p.height, 39, y, 19)] = rock();
    }
    for y in 0..p.height {
        edited[VoxelStaging::index(p.width, p.height, 3, y, 0)] = VoxelTexel::default();
    }
    stage(&mut r, &edited, Some(&cells));
    target.draw(&gpu, &mut r, ()).unwrap();
    assert_eq!(r.read_walk_skip_map(&gpu).unwrap(), build_map(&edited, p.width, p.height, p.depth));
    target.destroy(&gpu);
    r.destroy(&gpu);
}

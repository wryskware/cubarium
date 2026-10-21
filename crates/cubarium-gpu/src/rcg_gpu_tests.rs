//! RCG-TESTS: the free camera's hooks on a real headless device (RC-GODOT).
//! - `VoxelRenderer::set_upload_only`: an upload-only frame carries the world into the volume
//!   the render core reads and leaves the walk's raster as it was; turned off, the walk
//!   redraws once and then rests.
//! - `RenderCore::read_surface_at` is the same texel as `read_surface`, and the surface
//!   output is packed as `shaders/rcore.wgsl`'s header documents it.
//! Each test passes (with a note) where no GPU device opens.
use super::*;
use crate::target::Headless;
use crate::wgpu_backend::render_core::{CoreCamera, CoreLook, CoreView, RenderCore};

const FLOOR: u8 = 3;
const BLOCK: u8 = 2;
const A: (u32, u32, u32) = (8, 3, 2);
const B: (u32, u32, u32) = (20, 3, 2);

/// A 32×24×16 lit world at 4 px a voxel, rise 2, raster 128×128 (base 128), no effects.
fn params() -> VoxelParams {
    VoxelParams {
        width: 32,
        height: 24,
        depth: 16,
        base: 128,
        raster_w: 128,
        raster_h: 128,
        lit: true,
        haze: 0.0,
        rock: [0.08, 0.12, 0.3],
        soil: [0.3, 0.2, 0.1],
        ambient_gain: 1.0,
        light_levels: 0,
        ao_strength: 0.0,
        effects: crate::sunvis::Effects {
            shadows: false,
            reflections: false,
            glow: false,
            ao: false,
            ..Default::default()
        },
        plants: None,
        ..super::tests::params()
    }
}

/// A floor (level 0) and one block cell.
fn stage(r: &mut VoxelRenderer, block: (u32, u32, u32)) {
    let p = r.params();
    let mut cells = vec![VoxelTexel::default(); p.voxel_count()];
    for x in 0..p.width {
        for z in 0..p.depth {
            cells[VoxelStaging::index(p.width, p.height, x, 0, z)] = VoxelTexel::pack(FLOOR, 0, 0.0, true, 0.0, 0);
        }
    }
    cells[VoxelStaging::index(p.width, p.height, block.0, block.1, block.2)] = VoxelTexel::pack(BLOCK, 0, 0.0, true, 0.0, 0);
    assert!(r.stage([1; SLOW_PLANES], |st| {
        st.owed.mark_full();
        write_upload(&cells, p.width, p.height, p.depth, st.owed, st.voxels, st.carried);
        st.roof.fill(0);
        st.glyphs.fill(0);
        st.sky.fill(255);
        st.canopy.fill(0);
        st.glow.fill(0);
    }));
}

fn renderer(gpu: &Gpu) -> VoxelRenderer {
    let p = params();
    let mut r = VoxelRenderer::new(gpu, p.clone(), &VoxelTextures::empty(p.s, p.rise)).unwrap();
    let mut look = crate::weather::noon(&p);
    look.fog = 0.0;
    r.force_look_for_test(look);
    r
}

/// The raster pixel at the middle of cell `c`'s front face in today's projection: column
/// `x·s`, rows from `base - (y + 1)·s - z·rise`, a face `s` square.
fn front_centre(p: &VoxelParams, c: (u32, u32, u32)) -> (u32, u32) {
    let col = c.0 * p.s + p.s / 2;
    let row = p.base as u32 - (c.1 + 1) * p.s - c.2 * p.rise + p.s / 2;
    (col, row)
}

/// The surface texel's cell, face, kind and material, decoded as the shader header says.
fn decode(t: [u32; 4]) -> ((u32, u32, u32), u32, u32, u32) {
    ((t[0] & 0xFFF, (t[0] >> 12) & 0x1FF, t[0] >> 21), t[1] & 7, (t[1] >> 11) & 3, (t[1] >> 13) & 3)
}

fn texel_at(gpu: &Gpu, core: &RenderCore, at: (u32, u32)) -> [u32; 4] {
    core.read_surface_at(gpu, at.0, at.1).unwrap().expect("on the picture")
}

#[test]
fn an_upload_only_frame_feeds_the_core_and_leaves_the_walks_raster_until_turned_off() {
    let Ok(gpu) = Gpu::open() else {
        eprintln!("skipped: no GPU device");
        return;
    };
    let p = params();
    // The walk's picture of B, drawn the ordinary way, for reference.
    let raster_b = {
        let mut r = renderer(&gpu);
        stage(&mut r, B);
        let mut t = Headless::new(&gpu, &r).unwrap();
        t.draw(&gpu, &mut r, ()).unwrap();
        let out = r.read_raster(&gpu).unwrap();
        t.destroy(&gpu);
        r.destroy(&gpu);
        out
    };

    let mut r = renderer(&gpu);
    let mut target = Headless::new(&gpu, &r).unwrap();
    stage(&mut r, A);
    target.draw(&gpu, &mut r, ()).unwrap();
    assert!(r.redrew_last());
    let raster_a = r.read_raster(&gpu).unwrap();
    assert_ne!(raster_a, raster_b, "the fixture: A and B draw differently");

    // The core over A: A's front face is under A's pixel.
    let size = (p.raster_w, p.raster_h);
    let today = CoreView::oblique(p.s, p.rise, p.base, 0.0, 0.0, 1.0, size);
    let mut core = RenderCore::new(&gpu, &r).unwrap();
    core.render(&gpu, &r, &today, CoreLook::default(), size).unwrap();
    let (pa, pb) = (front_centre(&p, A), front_centre(&p, B));
    assert_eq!(decode(texel_at(&gpu, &core, pa)), (A, 0, 1, u32::from(BLOCK)), "A's front face, terrain, its material");
    assert_ne!(decode(texel_at(&gpu, &core, pb)).0, B, "no B yet");

    // B, through upload-only frames: nothing drawn, the raster is A's to the byte.
    stage(&mut r, B);
    r.set_upload_only(true);
    target.draw(&gpu, &mut r, ()).unwrap();
    assert!(!r.redrew_last(), "an upload-only frame draws nothing");
    target.draw(&gpu, &mut r, ()).unwrap();
    assert!(!r.redrew_last(), "nor does a second one");
    assert_eq!(r.read_raster(&gpu).unwrap(), raster_a, "the walk's raster is left as it was");

    // ... but the volume holds B: the core, its bricks rebuilt, sees B and not A.
    core.rebuild_bricks(&gpu).unwrap();
    core.render(&gpu, &r, &today, CoreLook::default(), size).unwrap();
    assert_eq!(decode(texel_at(&gpu, &core, pb)), (B, 0, 1, u32::from(BLOCK)), "the core sees B after an upload-only frame");
    assert_ne!(decode(texel_at(&gpu, &core, pa)).0, A, "and A is gone");

    // Off again: the next frame redraws the walk (nothing new staged), as B; then it rests.
    r.set_upload_only(false);
    target.draw(&gpu, &mut r, ()).unwrap();
    assert!(r.redrew_last(), "turned off, the walk redraws its stale raster");
    assert_eq!(r.read_raster(&gpu).unwrap(), raster_b, "and draws the world it now holds");
    target.draw(&gpu, &mut r, ()).unwrap();
    assert!(!r.redrew_last(), "a frame after that, with nothing changed, does not redraw");

    target.destroy(&gpu);
    r.destroy(&gpu);
}

/// An odd picture width (75 px: surface rows of 1200 bytes, padded to 1280 for the copy) so
/// a row-pitch slip in either readback shows.
#[test]
fn a_surface_texel_read_alone_is_the_same_texel_of_the_whole_readback() {
    let Ok(gpu) = Gpu::open() else {
        eprintln!("skipped: no GPU device");
        return;
    };
    let mut r = renderer(&gpu);
    let mut target = Headless::new(&gpu, &r).unwrap();
    stage(&mut r, B);
    target.draw(&gpu, &mut r, ()).unwrap();
    let mut core = RenderCore::new(&gpu, &r).unwrap();
    let size = (75u32, 61u32);
    let cam = CoreCamera::framing([16.0, 1.0, 8.0], 30.0, 25.0, 35.0, 40.0, size);
    core.render(&gpu, &r, &cam.view(size), CoreLook::default(), size).unwrap();
    let all = core.read_surface(&gpu).unwrap();
    assert_eq!(all.len(), (size.0 * size.1) as usize);

    let (w, h) = size;
    let mut probes = vec![(0, 0), (w - 1, 0), (0, h - 1), (w - 1, h - 1), (w / 2, h / 2)];
    probes.extend((0..w).map(|x| (x, h / 3)));
    probes.extend((0..h).map(|y| (w / 3, y)));
    probes.extend((0..w.min(h)).map(|i| (i, i)));
    let (mut sky, mut ground) = (0, 0);
    for &(x, y) in &probes {
        let one = texel_at(&gpu, &core, (x, y));
        assert_eq!(one, all[(y * w + x) as usize], "texel ({x}, {y})");
        if one[1] & 7 == 7 { sky += 1 } else { ground += 1 }
    }
    assert!(sky > 0 && ground > 0, "the probes meet both sky ({sky}) and ground ({ground})");
    assert_eq!(core.read_surface_at(&gpu, w, 0).unwrap(), None, "off the right edge");
    assert_eq!(core.read_surface_at(&gpu, 0, h).unwrap(), None, "off the bottom");
    target.destroy(&gpu);
    r.destroy(&gpu);
}

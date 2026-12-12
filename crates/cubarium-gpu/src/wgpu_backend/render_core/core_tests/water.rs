//! WATER-TESTS: independent checks of RC-WATER, today's lit water in the render core
//! (`shaders/rcore_water.wgsl`, drawn by WATER-RASTER's water layer: `shaders/mesh_water.wgsl`,
//! `shaders/rcore_water_pass.wgsl`; the water brick bit in `rcore_bricks.wgsl`, the hooks in
//! `rcore.wgsl` and `render_core.rs`). With one ray a pixel the layer rasters one sample a
//! pixel, the centre ray's, so these per-pixel expectations hold unchanged. Expectations come
//! from the documented rules worked by hand: Beer-Lambert over the path a CPU box model of the
//! water gives (each wet open cell a box up to its fill rows), the flat tier's per-cell
//! opacity, Schlick's Fresnel on a flat surface and the reflection's cap in cell crossings,
//! and a 3x3 reference drawn at three times the size. Never from recorded pictures. The
//! water's numbers here are the tests' own (explicit, not the tuned defaults), and colours
//! are read in linear light from the core's half-float outputs. A child of `core_tests`,
//! sharing its rig; the GPU tests skip without an adapter. All pictures are at most 144 x 90.
#![forbid(unsafe_code)]

use super::*;
use crate::voxel::VoxelStyle;
use crate::wgpu_backend::render_core::{MESH_4X, Primary, StreamLook};

// --- the tests' water and palette ---------------------------------------------------------------

const DEEP: [f32; 3] = [0.2, 0.3, 0.5];
const SURF: [f32; 3] = [0.5, 0.6, 0.7];
const ABSORB: f32 = 0.25;
const ALPHA: f32 = 0.4;
const GAIN: f32 = 1.5;
const CAP: u32 = 10;
/// The two floor materials the colour-swap tests use: bedrock (dark) and rock (pale).
const DARK: u8 = 1;
const PALE: u8 = 2;
const NONE: f32 = 1e29;

fn wparams(reflections: bool) -> VoxelParams {
    let mut p = params();
    p.haze = 0.0;
    p.bedrock = [0.08, 0.08, 0.08];
    p.rock = [0.7, 0.7, 0.7];
    p.water_deep = DEEP;
    p.water_surface = SURF;
    p.water_absorb = ABSORB;
    p.water_alpha = ALPHA;
    p.skin_alpha_gain = 1.7;
    p.water_top_alpha = 0.8;
    p.reflect_gain = GAIN;
    // A flat surface: the ripple's tilt is 0, so the normal is straight up everywhere.
    p.ripple = 0.0;
    p.reflect_cells = CAP;
    p.foam = 0.0;
    p.glint = 0.0;
    p.rain_rings = 0.0;
    p.effects.reflections = reflections;
    p
}

fn wrig(p: VoxelParams) -> Option<Rig> {
    let gpu = match Gpu::open() {
        Ok(gpu) => gpu,
        Err(e) => {
            eprintln!("skipped: no GPU device ({e})");
            return None;
        }
    };
    let r = VoxelRenderer::new(&gpu, p.clone(), &VoxelTextures::empty(p.s, p.rise)).expect("renderer");
    let target = Headless::new(&gpu, &r).expect("headless target");
    Some(Rig { gpu, r, target, key: 0 })
}

thread_local! {
    /// WATER-TESTS-2: the primary the picture tests draw with. Each runs on the ray primary
    /// (the reference) and again on the mesh primary at one sample a pixel, whose sample is
    /// the centre ray's, so their per-pixel expectations hold unchanged.
    static PRIMARY: std::cell::Cell<Primary> = const { std::cell::Cell::new(Primary::Ray) };
}

/// Run `body` with the picture tests' primary set to `primary`.
fn on_primary(primary: Primary, body: fn()) {
    PRIMARY.set(primary);
    body();
}

/// The core alone, unhazed, one ray a pixel unless a test says otherwise.
fn wlook(water: bool) -> CoreLook {
    CoreLook { primary: PRIMARY.get(), aa: Antialias::None, haze: false, life: false, water, ..CoreLook::default() }
}

fn grey() -> VoxelStyle {
    VoxelStyle::new([0.3, 0.3, 0.3], [0.3, 0.3, 0.3], [0.3, 0.3, 0.3])
}

fn glowing(e: [f32; 3]) -> VoxelStyle {
    grey().with_emit(Some(e)).emit_whole(true)
}

impl Rig {
    /// Stage `scene` with style 1 = `style` at noon, draw a walk frame (which uploads it),
    /// and rebuild `core`'s bricks for it.
    fn load_wet(&mut self, core: &mut RenderCore, scene: &Scene, styles: &[VoxelStyle]) {
        self.stage_wet(scene, styles);
        core.rebuild_bricks(&self.gpu).expect("bricks");
    }
    /// Stage `scene` with styles 1, 2, ... = `styles` and draw a walk frame, leaving the
    /// core's bricks as they were. (A style changed on a later stage is not uploaded by this
    /// harness, so a test's styles are all staged with its first frame.)
    fn stage_wet(&mut self, scene: &Scene, styles: &[VoxelStyle]) {
        self.key += 1;
        let p = self.r.params();
        let ok = self.r.stage([self.key; SLOW_PLANES], |st| {
            st.owed.mark_full();
            write_upload(&scene.cells, p.width, p.height, p.depth, st.owed, st.voxels, st.carried);
            st.roof.fill(0);
            st.glyphs.fill(0);
            st.sky.copy_from_slice(&scene.sky);
            st.canopy.fill(0);
            st.glow.fill(0);
            for (i, style) in styles.iter().enumerate() {
                st.styles[1 + i] = style.clone();
            }
        });
        assert!(ok, "no staging slot free");
        self.r.force_look_for_test(crate::weather::noon(&p));
        self.target.draw(&self.gpu, &mut self.r, ()).expect("walk frame");
    }
}

fn unlit(p: &VoxelParams) -> f32 {
    crate::weather::noon(p).unlit
}

// --- scenes ---------------------------------------------------------------------------------------

/// Free water in an open cell: fill byte `g` (any water is at least 1).
fn water(s: &mut Scene, x: u32, y: u32, z: u32, g: u8) {
    s.cells[idx(x, y, z)] = VoxelTexel([0, g, 0, 0]);
    s.sky[idx(x, y, z)] = 255;
}

/// Bedrock at y 0 and material `m` at y 1, everywhere.
fn ground(m: u8) -> Scene {
    let mut s = Scene::empty();
    for z in 0..D {
        for x in 0..W {
            s.solid(x, 0, z, 1);
            s.solid(x, 1, z, m);
        }
    }
    s
}

/// A pool on ground `m`: x 12..28, z 6..18, full from y 2 to 5 (surface at y 6). In it a
/// column of `m` at y 3 alone (x 16..18, z 9..11: water under it at y 2, over it at y 4..5),
/// a pillar of `m` up to the surface (x 22..24, z 9..11), a top cell 3 rows of 4 full (fill
/// 221; x 13..15, z 14..16) and one 1 row full (fill 1, at least one row; x 24..26, z 14..16).
fn pool(m: u8) -> Scene {
    let mut s = ground(m);
    for z in 6..18 {
        for x in 12..28 {
            for y in 2..6 {
                water(&mut s, x, y, z, 255);
            }
        }
    }
    for z in 9..11 {
        for x in 16..18 {
            s.solid(x, 3, z, m);
        }
        for x in 22..24 {
            for y in 2..6 {
                s.solid(x, y, z, m);
            }
        }
    }
    for z in 14..16 {
        for x in 13..15 {
            water(&mut s, x, 5, z, 221);
        }
        for x in 24..26 {
            water(&mut s, x, 5, z, 1);
        }
    }
    s
}

/// `scene` with every open cell's free water taken away.
fn dried(scene: &Scene) -> Scene {
    let mut s = scene.clone();
    for c in &mut s.cells {
        if c.material() == 0 {
            c.0[1] = 0;
        }
    }
    s
}

// --- the CPU water model ----------------------------------------------------------------------------

/// Rows of S a fill byte draws (`present::fill_px`: the fraction's rows rounded, at least one).
fn rows(g: u8) -> u32 {
    let s = params().s;
    if g == 0 {
        return 0;
    }
    (((f64::from(g) / 255.0).powi(2) * f64::from(s) + 0.5).floor() as u32).clamp(1, s)
}

/// Each wet open cell's water: its box from the floor up to its fill rows.
fn boxes(scene: &Scene) -> Vec<([f64; 3], f64)> {
    let s = f64::from(params().s);
    let mut out = Vec::new();
    for z in 0..D {
        for y in 0..H {
            for x in 0..W {
                let v = scene.cells[idx(x, y, z)];
                if v.material() == 0 && v.0[1] != 0 {
                    out.push(([f64::from(x), f64::from(y), f64::from(z)], f64::from(rows(v.0[1])) / s));
                }
            }
        }
    }
    out
}

/// Where a ray is inside the box `lo..hi`: (t in, t out, the axis it came in across).
fn slab(o: [f64; 3], d: [f64; 3], lo: [f64; 3], hi: [f64; 3]) -> Option<(f64, f64, usize)> {
    let (mut t0, mut t1, mut axis) = (f64::NEG_INFINITY, f64::INFINITY, 0);
    for a in 0..3 {
        if d[a].abs() < 1e-12 {
            if o[a] < lo[a] || o[a] > hi[a] {
                return None;
            }
            continue;
        }
        let (u, v) = ((lo[a] - o[a]) / d[a], (hi[a] - o[a]) / d[a]);
        if u.min(v) > t0 {
            t0 = u.min(v);
            axis = a;
        }
        t1 = t1.min(u.max(v));
    }
    (t0 < t1).then_some((t0, t1, axis))
}

/// The water a ray passes before `t_end`.
#[derive(Debug, Default)]
struct Path {
    /// Total length through water.
    len: f64,
    /// Cells (boxes) it has a piece of.
    cells: usize,
    /// Its shortest piece (a graze when tiny).
    shortest: f64,
    /// Where it first meets water, the axis it came in across, and that box's top.
    entry: Option<(f64, usize, f64)>,
    /// A box within 0.02 of the ray but not crossed (a graze: either answer is right).
    grazed: bool,
}

fn path(o: [f64; 3], d: [f64; 3], t_end: f64, boxes: &[([f64; 3], f64)]) -> Path {
    let mut p = Path { shortest: f64::INFINITY, ..Path::default() };
    // The world is a ring in x: the water a lap either way too.
    let laps = boxes.iter().flat_map(|&(lo, h)| (-2..=2).map(move |k| ([lo[0] + f64::from(k * W as i32), lo[1], lo[2]], h)));
    for (lo, h) in laps {
        let hi = [lo[0] + 1.0, lo[1] + h, lo[2] + 1.0];
        let piece = slab(o, d, lo, hi).map(|(t0, t1, axis)| (t0.max(0.0), t1.min(t_end), axis));
        match piece {
            Some((a, b, axis)) if b > a => {
                p.len += b - a;
                p.cells += 1;
                p.shortest = p.shortest.min(b - a);
                if p.entry.is_none_or(|e| a < e.0) {
                    p.entry = Some((a, axis, hi[1]));
                }
            }
            _ => {
                let e = 0.02;
                let grown = slab(o, d, lo.map(|c| c - e), [hi[0] + e, hi[1] + e, hi[2] + e]);
                if grown.is_some_and(|(t0, _, _)| t0 < t_end + e) {
                    p.grazed = true;
                }
            }
        }
    }
    p
}

/// Pixel `p`'s centre ray (f64) and the t along it of the core's surface hit (the first
/// solid; infinite for none).
fn ray(view: &CoreView, size: (u32, u32), p: usize, s: [u32; 4]) -> ([f64; 3], [f64; 3], f64) {
    let q = [(p % size.0 as usize) as f32 + 0.5, (p / size.0 as usize) as f32 + 0.5];
    let (o, d) = view.rays.at(q);
    let depth = f32::from_bits(s[2]);
    let along = f64::from(dot(view.forward, d));
    let t = if depth >= NONE { f64::INFINITY } else { f64::from(depth) / along };
    (o.map(f64::from), d.map(f64::from), t)
}

// --- readback in linear light -------------------------------------------------------------------

fn half(bits: u16) -> f32 {
    let sign = if bits & 0x8000 != 0 { -1.0 } else { 1.0 };
    let exp = i32::from((bits >> 10) & 0x1F);
    let man = f32::from(bits & 0x3FF);
    match exp {
        0 => sign * man * 2f32.powi(-24),
        31 => f32::NAN,
        e => sign * (1.0 + man / 1024.0) * 2f32.powi(e - 15),
    }
}

fn rgba16(gpu: &Gpu, texture: &wgpu::Texture) -> Vec<[f32; 4]> {
    read_raw(gpu, texture, 8)
        .chunks_exact(8)
        .map(|t| std::array::from_fn(|c| half(u16::from_le_bytes([t[2 * c], t[2 * c + 1]]))))
        .collect()
}

fn r32(gpu: &Gpu, texture: &wgpu::Texture) -> Vec<f32> {
    read_raw(gpu, texture, 4).chunks_exact(4).map(|t| f32::from_le_bytes(t.try_into().unwrap())).collect()
}

/// One frame's outputs: the surface, the colour before the water (`dry`), after it (`wet`),
/// and the water's view depth.
struct Wet {
    rgba: Vec<u8>,
    surface: Vec<[u32; 4]>,
    dry: Vec<[f32; 4]>,
    wet: Vec<[f32; 4]>,
    depth: Vec<f32>,
}

fn frame(rig: &Rig, core: &mut RenderCore, view: &CoreView, look: CoreLook, size: (u32, u32)) -> Wet {
    core.set_water_centre(true);
    let (rgba, _) = core.render(&rig.gpu, &rig.r, view, look, size).expect("core frame");
    let surface = core.read_surface(&rig.gpu).expect("surface");
    let t = core.targets.as_ref().unwrap();
    Wet {
        rgba,
        surface,
        dry: rgba16(&rig.gpu, &t.colour.texture),
        wet: rgba16(&rig.gpu, &t.wet.texture),
        depth: r32(&rig.gpu, &t.water.texture),
    }
}

/// A live frame needs no extra wet centre image. Turning the diagnostic on
/// and off must rebind the right target without changing the displayed water.
#[test]
fn wet_centre_is_optional_and_does_not_change_the_picture() {
    let Some(mut rig) = wrig(wparams(true)) else { return };
    let scene = pool(DARK);
    rig.stage_wet(&scene, &[grey()]);
    let mut core = rig.core();
    rig.load_wet(&mut core, &scene, &[grey()]);
    let view = CoreCamera::perspective([14., 4., 10.], 25., 40., 40., 40.).view(PIC);
    for look in [wlook(true), CoreLook { primary: MESH_4X, ..wlook(true) }] {
        let draw = |core: &mut RenderCore| core.render(&rig.gpu, &rig.r, &view, look, PIC).unwrap().0;
        let before = draw(&mut core);
        assert!(core.outputs().unwrap().centre.is_none());
        let target = &core.targets.as_ref().unwrap().wet.texture;
        assert_eq!((target.width(), target.height()), (1, 1));
        core.set_water_centre(true);
        assert!(draw(&mut core) == before, "centre output changed the picture");
        let target = core.outputs().unwrap().centre.unwrap().texture();
        assert_eq!((target.width(), target.height()), PIC);
        assert!(r32(&rig.gpu, &core.targets.as_ref().unwrap().water.texture).iter().any(|&z| z < NONE));
        core.set_water_centre(false);
        assert!(draw(&mut core) == before, "disabling the centre changed the picture");
        assert!(core.outputs().unwrap().centre.is_none());
    }
    rig.no_errors();
}

/// Two surface words name the same hit: cell, face, texel, kind, bands and depth, the material
/// aside (the colour-swap tests change only the material).
fn same_hit(a: [u32; 4], b: [u32; 4]) -> bool {
    let m = !(3u32 << 13);
    a[0] == b[0] && a[1] & m == b[1] & m && a[2] == b[2]
}

/// What is left of the light behind, per channel, from two frames whose behind colours differ
/// and whose water does not: `(wet a - wet b) / (dry a - dry b)` (the water adds the same
/// in-scatter over either). `None` where the behind colours are too close to divide by.
fn transmission(a: &Wet, b: &Wet, p: usize) -> Option<[f32; 3]> {
    let dd: [f32; 3] = std::array::from_fn(|c| a.dry[p][c] - b.dry[p][c]);
    if dd.iter().any(|x| x.abs() < 0.03) {
        return None;
    }
    Some(std::array::from_fn(|c| (a.wet[p][c] - b.wet[p][c]) / dd[c]))
}

// --- the brick bit --------------------------------------------------------------------------------

/// Brick bit 8 is set exactly over the wet open cells: any free water (fill 1 included), on
/// either side of the ring's seam, in the top layer and in a stamped sprout's open cell; never
/// for a solid holding a free-water byte or an open cell with only pore water. A dirty tile
/// that dries a brick's only wet cell clears its bit and one that wets a cell sets it, at
/// both levels. Rejects a bit from the raw fill of solids, a bit lost for small fills, and a
/// stale bit after `update_tiles`.
#[test]
fn the_water_brick_bit_marks_exactly_the_bricks_holding_free_water_in_open_cells() {
    let Some(mut rig) = wrig(wparams(false)) else { return };
    rig.stage_wet(&ground(DARK), &[grey()]);
    let mut core = rig.core();
    let mut before = ground(DARK);
    let wet = [(3, 3, 3, 255), (8, 8, 8, 1), (39, 5, 5, 128), (0, 6, 6, 40), (20, 23, 10, 255)];
    for (x, y, z, g) in wet {
        water(&mut before, x, y, z, g);
    }
    before.cells[idx(25, 2, 20)] = VoxelTexel::pack(0, PART_SPROUT, 0.4, false, 0.0, 1);
    // Not water: a solid holding a free-water byte, and an open cell with only pore water.
    before.solid(30, 8, 8, 2);
    before.cells[idx(30, 8, 8)].0[1] = 200;
    before.cells[idx(13, 13, 13)] = VoxelTexel([0, 0, 200, 0]);

    let b1 = |x: u32, y: u32, z: u32| ((z / 4 * B1.1 + y / 4) * B1.0 + x / 4) as usize;
    let b2 = |x: u32, y: u32, z: u32| ((z / 16 * B2.1 + y / 16) * B2.0 + x / 16) as usize;
    let expect = |cells: &[(u32, u32, u32)]| {
        let (mut e1, mut e2) = (vec![false; (B1.0 * B1.1 * B1.2) as usize], vec![false; (B2.0 * B2.1 * B2.2) as usize]);
        for &(x, y, z) in cells {
            e1[b1(x, y, z)] = true;
            e2[b2(x, y, z)] = true;
        }
        (e1, e2)
    };
    let check = |gpu: &Gpu, core: &RenderCore, cells: &[(u32, u32, u32)], what: &str| {
        let (e1, e2) = expect(cells);
        let (l1, l2) = core.bricks();
        let (g1, g2) = (read_bricks(gpu, l1, B1), read_bricks(gpu, l2, B2));
        let wrong1: Vec<_> = (0..e1.len()).filter(|&i| (g1[i] & 8 != 0) != e1[i]).collect();
        let wrong2: Vec<_> = (0..e2.len()).filter(|&i| (g2[i] & 8 != 0) != e2[i]).collect();
        assert!(wrong1.is_empty(), "{what}: 4^3 bricks with the wrong water bit: {wrong1:?}");
        assert!(wrong2.is_empty(), "{what}: 16^3 bricks with the wrong water bit: {wrong2:?}");
    };
    let mut cells: Vec<_> = wet.iter().map(|&(x, y, z, _)| (x, y, z)).collect();
    cells.push((25, 2, 20));
    rig.load_wet(&mut core, &before, &[grey()]);
    check(&rig.gpu, &core, &cells, "first build");

    // Dry the seam cell's brick (its only water) and wet a new cell, both under one tile.
    let mut after = before.clone();
    after.cells[idx(39, 5, 5)].0[1] = 0;
    water(&mut after, 37, 2, 6, 255);
    rig.stage_wet(&after, &[grey()]);
    core.update_tiles(&rig.gpu, &[TileBox { x: 36..40, z: 4..8 }]).unwrap();
    cells.retain(|&c| c != (39, 5, 5));
    cells.push((37, 2, 6));
    check(&rig.gpu, &core, &cells, "after update_tiles");
    rig.no_errors();
}

// --- water on and off ---------------------------------------------------------------------------------

/// The floor, a 3^3 block of whole-emitting stamped cells (x 18..21, y 2..5, z 10..13) and,
/// with `wet`, a pool one cell deep in front of it (x 12..26, z 6..10), sharing its 4^3 bricks.
fn lit_block(wet: bool) -> Scene {
    let mut s = ground(DARK);
    for x in 18..21 {
        for y in 2..5 {
            for z in 10..13 {
                s.part(x, y, z, PART_TRUNK);
            }
        }
    }
    for x in 30..32 {
        for y in 2..7 {
            s.solid(x, y, 16, 2);
        }
    }
    if wet {
        for x in 12..26 {
            for z in 6..10 {
                water(&mut s, x, 2, z, 255);
            }
        }
    }
    s
}

fn lit_views(size: (u32, u32)) -> Vec<CoreView> {
    vec![
        CoreCamera::perspective([19.5, 3.0, 11.5], 20.0, 35.0, 60.0, 30.0).view(size),
        CoreCamera::orthographic([20.0, 3.0, 12.0], 0.0, 90.0, 20.0).view(size),
        CoreCamera::perspective([25.0, 3.0, 12.0], 160.0, 25.0, 50.0, 30.0).view(size),
    ]
}

/// The water changes only what it is drawn over. With no water in the world, the water on
/// draws exactly the picture and surface it draws off (adaptive refine included). With a pool:
/// the surface's cell, face, texel and depth and its low three bytes of `w` (RC-SKY's emitter
/// light) are the same on and off; the high byte is 0 off and 0 or 255 on, and 255 on every
/// pixel whose ray passes water before what it met (so the water pass looks there); every
/// pixel whose ray met no water is exactly the dry picture; and some emitter pixels carry both
/// the light and the flag. Rejects the flag spilling into the emitter bytes, a pass that
/// touches dry pixels, and water missed because the primary did not flag it. (WATER-RASTER: an
/// emitter seen through water sends the bloom its light through the water, so its low bytes
/// are compared only where no water was met.)
#[test]
fn water_on_changes_only_pixels_whose_ray_met_water_and_keeps_the_emitter_bytes() {
    on_primary(Primary::Ray, check_water_on_changes_only_pixels_whose_ray_met_water_and_keeps_the_emitter_bytes);
}
#[test]
fn water_on_changes_only_pixels_whose_ray_met_water_and_keeps_the_emitter_bytes_on_mesh() {
    on_primary(Primary::Mesh { samples: 1 }, check_water_on_changes_only_pixels_whose_ray_met_water_and_keeps_the_emitter_bytes);
}
fn check_water_on_changes_only_pixels_whose_ray_met_water_and_keeps_the_emitter_bytes() {
    let Some(mut rig) = wrig(wparams(false)) else { return };
    let glow = glowing([0.8, 0.4, 0.1]);
    rig.stage_wet(&lit_block(false), &[glow]);
    let mut core = rig.core();

    rig.load_wet(&mut core, &lit_block(false), &[glow]);
    for (i, view) in lit_views(PIC).iter().enumerate() {
        let look = CoreLook { aa: Antialias::default(), ..wlook(true) };
        let on = frame(&rig, &mut core, view, look, PIC);
        let off = frame(&rig, &mut core, view, CoreLook { water: false, ..look }, PIC);
        assert_eq!(on.rgba, off.rgba, "dry world, view {i}: water on changes the picture");
        assert_eq!(on.surface, off.surface, "dry world, view {i}: water on changes the surface");
        assert!(on.depth.iter().all(|&d| d >= NONE), "dry world, view {i}: water met in a dry world");
    }

    let scene = lit_block(true);
    let water_boxes = boxes(&scene);
    rig.load_wet(&mut core, &scene, &[glow]);
    let mut both = 0;
    for (i, view) in lit_views(PIC).iter().enumerate() {
        let on = frame(&rig, &mut core, view, wlook(true), PIC);
        let off = frame(&rig, &mut core, view, wlook(false), PIC);
        let mut wrong = Vec::new();
        let mut wet_pixels = 0;
        for p in 0..on.surface.len() {
            let (a, b) = (on.surface[p], off.surface[p]);
            if a[..3] != b[..3] || (on.depth[p] >= NONE && a[3] & 0xFF_FFFF != b[3] & 0xFF_FFFF) {
                wrong.push((p, "surface differs", a, b));
            }
            if b[3] >> 24 != 0 || !matches!(a[3] >> 24, 0 | 255) {
                wrong.push((p, "high byte", a, b));
            }
            let (o, d, t) = ray(view, PIC, p, a);
            let w = path(o, d, t, &water_boxes);
            if w.len > 0.02 && !w.grazed && w.shortest > 0.02 {
                wet_pixels += 1;
                if a[3] >> 24 != 255 || on.depth[p] >= NONE {
                    wrong.push((p, "water on the ray not drawn", a, b));
                }
            }
            if on.depth[p] >= NONE && on.wet[p] != on.dry[p] {
                wrong.push((p, "no water met but the colour changed", a, b));
            }
            if on.depth[p] >= NONE && on.rgba[4 * p..4 * p + 4] != off.rgba[4 * p..4 * p + 4] {
                wrong.push((p, "no water met but not the dry picture", a, b));
            }
            both += usize::from(a[3] & 0xFF_FFFF != 0 && a[3] >> 24 == 255);

        }
        assert!(wrong.is_empty(), "view {i}: {} wrong, e.g. {:?}", wrong.len(), &wrong[..wrong.len().min(4)]);
        assert!(wet_pixels >= 50, "view {i}: only {wet_pixels} pixels see the pool");
    }
    // 9 on the mesh primary, where only pixels whose samples meet water carry the flag (the
    // ray primary also flags rays its own walk saw water on): the fixture's coverage bound.
    assert!(both >= 8, "only {both} emitter pixels carry the water flag: the fixture misses the case");
    rig.no_errors();
}

/// `water: false` is the dry core: a world with a pool drawn with the water off is exactly
/// the same world with its free water taken away (picture and surface, adaptive refine on),
/// and meets no water. Rejects ground under water still darkened or tinted by the water's
/// data with the water off, and a water depth output left over.
#[test]
fn water_off_draws_the_world_as_if_it_held_no_free_water() {
    on_primary(Primary::Ray, check_water_off_draws_the_world_as_if_it_held_no_free_water);
}
#[test]
fn water_off_draws_the_world_as_if_it_held_no_free_water_on_mesh() {
    on_primary(Primary::Mesh { samples: 1 }, check_water_off_draws_the_world_as_if_it_held_no_free_water);
}
#[test]
fn water_off_draws_the_world_as_if_it_held_no_free_water_on_mesh_4x() {
    on_primary(MESH_4X, check_water_off_draws_the_world_as_if_it_held_no_free_water);
}
fn check_water_off_draws_the_world_as_if_it_held_no_free_water() {
    let Some(mut rig) = wrig(wparams(false)) else { return };
    rig.stage_wet(&ground(DARK), &[grey()]);
    let mut core = rig.core();
    let wet = pool(PALE);
    let views = [
        CoreCamera::perspective([20.0, 4.0, 12.0], 20.0, 40.0, 40.0, 40.0).view(PIC),
        CoreCamera::orthographic([20.0, 4.0, 12.0], 200.0, 60.0, 24.0).view(PIC),
    ];
    let look = CoreLook { aa: Antialias::default(), ..wlook(false) };
    rig.load_wet(&mut core, &wet, &[grey()]);
    let off: Vec<_> = views.iter().map(|v| frame(&rig, &mut core, v, look, PIC)).collect();
    let on: Vec<_> = views.iter().map(|v| frame(&rig, &mut core, v, wlook(true), PIC)).collect();
    rig.load_wet(&mut core, &dried(&wet), &[grey()]);
    for (i, view) in views.iter().enumerate() {
        let dry = frame(&rig, &mut core, view, CoreLook { water: true, ..look }, PIC);
        // The fixture shows water when it is on.
        assert!(on[i].depth.iter().filter(|&&d| d < NONE).count() > 500, "view {i}: the pool is not in view");
        assert!(off[i].depth.iter().all(|&d| d >= NONE), "view {i}: water met with the water off");
        assert_eq!(off[i].surface, dry.surface, "view {i}: the surface with the water off is not the dry world's");
        let differ = (0..dry.surface.len()).filter(|&p| off[i].rgba[4 * p..4 * p + 4] != dry.rgba[4 * p..4 * p + 4]).count();
        assert_eq!(differ, 0, "view {i}: {differ} pixels with the water off differ from the dry world");
    }
    rig.no_errors();
}

// --- depth: Beer-Lambert to the first solid -------------------------------------------------------

/// Seeing through lit water darkens by Beer-Lambert over the ray's path through it: what is
/// left of the light behind is exp(-sigma L) with sigma = absorb x -ln(deep colour) per
/// channel (this test's palette), L the path through the cells' fill boxes up to the first
/// solid. Straight down that is 4 voxels of open pool, 2 over the column at y 3 (not the
/// water under it), 3.75 and 3.25 under the part-full top cells, and none over the pillar;
/// from a slant L is worked per pixel. The water's depth output is the view depth of where
/// the ray first meets water. Rejects a linear or per-cell (not per-length) absorption, a
/// walk that runs past the first solid, fill rows off by one, and a depth output taken at
/// the floor.
#[test]
fn seeing_through_water_absorbs_by_beer_lambert_along_the_path_to_the_first_solid() {
    on_primary(Primary::Ray, check_seeing_through_water_absorbs_by_beer_lambert_along_the_path_to_the_first_solid);
}
#[test]
fn seeing_through_water_absorbs_by_beer_lambert_along_the_path_to_the_first_solid_on_mesh() {
    on_primary(Primary::Mesh { samples: 1 }, check_seeing_through_water_absorbs_by_beer_lambert_along_the_path_to_the_first_solid);
}
fn check_seeing_through_water_absorbs_by_beer_lambert_along_the_path_to_the_first_solid() {
    let Some(mut rig) = wrig(wparams(false)) else { return };
    rig.stage_wet(&ground(DARK), &[grey()]);
    let mut core = rig.core();
    let water_boxes = boxes(&pool(DARK));
    let sigma = DEEP.map(|c| -f64::from(c.max(1.0 / 4096.0)).ln() * f64::from(ABSORB));
    let views = [
        CoreCamera::orthographic([20.0, 4.0, 12.0], 0.0, 90.0, 16.0).view(PIC),
        CoreCamera::perspective([20.0, 4.0, 12.0], 20.0, 50.0, 40.0, 40.0).view(PIC),
    ];
    for (i, view) in views.iter().enumerate() {
        let mut shots = Vec::new();
        for m in [DARK, PALE] {
            rig.load_wet(&mut core, &pool(m), &[grey()]);
            shots.push(frame(&rig, &mut core, view, wlook(true), PIC));
        }
        let (a, b) = (&shots[0], &shots[1]);
        let mut wrong = Vec::new();
        let mut lengths: Vec<f64> = Vec::new();
        for p in 0..a.surface.len() {
            if !same_hit(a.surface[p], b.surface[p]) {
                continue;
            }
            let (o, d, t) = ray(view, PIC, p, a.surface[p]);
            let w = path(o, d, t, &water_boxes);
            if w.grazed || (w.cells > 0 && w.shortest < 0.02) {
                continue;
            }
            let Some((te, axis, _)) = w.entry else {
                if a.depth[p] < NONE || a.wet[p] != a.dry[p] {
                    wrong.push((p, "no water on the ray, yet some met", 0.0, a.depth[p] as f64));
                }
                continue;
            };
            let want_depth = te * f64::from(dot(view.forward, view.rays.at([(p % PIC.0 as usize) as f32 + 0.5, (p / PIC.0 as usize) as f32 + 0.5]).1));
            if (f64::from(a.depth[p]) - want_depth).abs() > 1e-3 + 1e-4 * want_depth {
                wrong.push((p, "water depth", want_depth, f64::from(a.depth[p])));
            }
            if axis != 1 {
                continue; // in through a side: the skin line's rule, not checked here
            }
            let Some(tr) = transmission(a, b, p) else { continue };
            lengths.push(w.len);
            for c in 0..3 {
                let want = (-sigma[c] * w.len).exp();
                if (f64::from(tr[c]) - want).abs() > 0.01 {
                    wrong.push((p, "transmission", want, f64::from(tr[c])));
                }
            }
        }
        assert!(wrong.is_empty(), "view {i}: {} wrong (pixel, what, want, got), e.g. {:?}", wrong.len(), &wrong[..wrong.len().min(6)]);
        if i == 0 {
            for l in [4.0, 2.0, 3.75, 3.25] {
                let n = lengths.iter().filter(|&&x| (x - l).abs() < 1e-3).count();
                assert!(n >= 10, "straight down: only {n} pixels see {l} voxels of water");
            }
        }
        let spread = lengths.iter().cloned().fold(f64::NEG_INFINITY, f64::max) - lengths.iter().cloned().fold(f64::INFINITY, f64::min);
        assert!(lengths.len() >= 300 && spread > 1.5, "view {i}: {} pixels, path spread {spread}", lengths.len());
    }
    rig.no_errors();
}

// --- the flat rule ---------------------------------------------------------------------------------

/// On ground `m`: the lake's cut face (full cells x 6..16 at y 2 against the world's near edge
/// z 0, a wall of `m` behind them at z 1), and a fall (half-full cells, fill 180: the byte is
/// sqrt-encoded since WATER-FADE, so 2 rows of 4; x 22..26, y 3..8, z 10 over air, so every
/// one is falling; a wall of `m` behind at z 11).
fn edges(m: u8) -> Scene {
    let mut s = ground(m);
    for x in 6..16 {
        water(&mut s, x, 2, 0, 255);
        for y in 2..5 {
            s.solid(x, y, 1, m);
        }
    }
    for x in 22..26 {
        for y in 3..8 {
            water(&mut s, x, y, 10, 180);
        }
    }
    for x in 20..28 {
        for y in 2..10 {
            s.solid(x, y, 11, m);
        }
    }
    s
}

/// The lake's cut face and falling water take the flat tier's rule: each cell of water the
/// ray crosses lets 1 - alpha of the light behind through, however long its piece, and adds
/// alpha of the deep colour at the unlit level (off the ladder): `behind (1 - alpha)^n + deep
/// unlit (1 - (1 - alpha)^n)`. Rays coming in below the skin row; the fall's streaks are its
/// surface colour at the unlit level, whatever is behind, and the cut face has none. Rejects
/// Beer-Lambert (path-length) absorption on these faces, the ladder's light on them, and
/// streaks on the cut face.
#[test]
fn the_cut_face_and_falling_water_take_the_flat_rule() {
    on_primary(Primary::Ray, check_the_cut_face_and_falling_water_take_the_flat_rule);
}
#[test]
fn the_cut_face_and_falling_water_take_the_flat_rule_on_mesh() {
    on_primary(Primary::Mesh { samples: 1 }, check_the_cut_face_and_falling_water_take_the_flat_rule);
}
fn check_the_cut_face_and_falling_water_take_the_flat_rule() {
    let Some(mut rig) = wrig(wparams(false)) else { return };
    // RC-WATER's flat rule is the falling-water look's toggle (the soft sheet is the default).
    let wlook = |water: bool| CoreLook { stream: StreamLook::Flat, ..wlook(water) };
    rig.stage_wet(&ground(DARK), &[grey()]);
    let mut core = rig.core();
    let unlit = unlit(&rig.r.params());
    let s = f64::from(params().s);
    let water_boxes = boxes(&edges(DARK));
    let alpha = f64::from(ALPHA);
    for (i, (view, falls)) in [
        (CoreCamera::orthographic([11.0, 2.5, 0.5], 0.0, 20.0, 5.0).view(PIC), false),
        (CoreCamera::orthographic([24.0, 5.5, 10.0], 0.0, 20.0, 8.0).view(PIC), true),
    ]
    .iter()
    .enumerate()
    {
        let mut shots = Vec::new();
        for m in [DARK, PALE] {
            rig.load_wet(&mut core, &edges(m), &[grey()]);
            shots.push(frame(&rig, &mut core, view, wlook(true), PIC));
        }
        let (a, b) = (&shots[0], &shots[1]);
        let (mut flat, mut streaks, mut wrong) = (Vec::new(), 0, Vec::new());
        for p in 0..a.surface.len() {
            if !same_hit(a.surface[p], b.surface[p]) {
                continue;
            }
            let (o, d, t) = ray(view, PIC, p, a.surface[p]);
            let w = path(o, d, t, &water_boxes);
            let Some((te, axis, top)) = w.entry else { continue };
            let ye = o[1] + d[1] * te;
            // In through the face toward the camera, below the skin row, no grazes.
            if axis != 2 || w.grazed || w.shortest < 0.02 || ye > top - 1.0 / s - 0.02 {
                continue;
            }
            let streak = (0..3).all(|c| (a.wet[p][c] - SURF[c] * unlit).abs() < 2e-3 && (a.wet[p][c] - b.wet[p][c]).abs() < 1e-3);
            if streak {
                streaks += 1;
                continue;
            }
            let Some(tr) = transmission(a, b, p) else { continue };
            let want = (1.0 - alpha).powi(w.cells as i32);
            for c in 0..3 {
                let colour = f64::from(a.dry[p][c]) * want + f64::from(DEEP[c] * unlit) * (1.0 - want);
                if (f64::from(tr[c]) - want).abs() > 0.01 || (f64::from(a.wet[p][c]) - colour).abs() > 3e-3 {
                    wrong.push((p, w.cells, w.len, want, tr[c], colour, a.wet[p][c]));
                }
            }
            flat.push(w.len);
        }
        assert!(wrong.is_empty(), "view {i}: {} pixels off the flat rule (pixel, cells, path, want T, got T, want colour, got), e.g. {:?}", wrong.len(), &wrong[..wrong.len().min(4)]);
        let spread = flat.iter().cloned().fold(f64::NEG_INFINITY, f64::max) - flat.iter().cloned().fold(f64::INFINITY, f64::min);
        assert!(flat.len() >= 30 && spread > 0.3, "view {i}: {} flat pixels, path spread {spread}", flat.len());
        if *falls {
            assert!(streaks >= 3, "the fall shows {streaks} streak pixels");
        } else {
            assert_eq!(streaks, 0, "the cut face shows streaks");
        }
    }
    rig.no_errors();
}

// --- the mirror ------------------------------------------------------------------------------------

/// A pool one cell deep (x 12..28, z 2..12, surface y 3) facing a wall of whole-emitting
/// stamped cells of style `style` (x 6..34, y 2..17, z 14).
fn mirror_scene(style: u8) -> Scene {
    let mut s = ground(DARK);
    for x in 12..28 {
        for z in 2..12 {
            water(&mut s, x, 2, z, 255);
        }
    }
    for x in 6..34 {
        for y in 2..17 {
            s.cells[idx(x, y, 14)] = VoxelTexel::pack(0, PART_TRUNK, 0.0, true, 0.0, style);
        }
    }
    s
}

/// The flat surface mirrors by Schlick's Fresnel and only as far as the cap. With two wall
/// colours e1, e2 the water over a pixel differs by f (e1 - e2), so f is read per channel;
/// it is `clamp(gain (0.02 + 0.98 (1 - cos i)^5))` with cos i = -d.y (the normal straight
/// up), where the reflected ray from the entry texel's centre reaches the wall within the cap
/// (in cell crossings, |r|_1 t; 1.5 cells either side left out for how crossings are
/// counted), and 0 beyond it. Rejects a constant or missing Fresnel term, a mirror that
/// ignores the cap, and one that stops short of it.
#[test]
fn the_mirror_is_weighted_by_fresnel_and_stops_at_the_cell_cap() {
    on_primary(Primary::Ray, check_the_mirror_is_weighted_by_fresnel_and_stops_at_the_cell_cap);
}
#[test]
fn the_mirror_is_weighted_by_fresnel_and_stops_at_the_cell_cap_on_mesh() {
    on_primary(Primary::Mesh { samples: 1 }, check_the_mirror_is_weighted_by_fresnel_and_stops_at_the_cell_cap);
}
fn check_the_mirror_is_weighted_by_fresnel_and_stops_at_the_cell_cap() {
    let Some(mut rig) = wrig(wparams(true)) else { return };
    let (e1, e2) = ([0.9f32, 0.8, 0.7], [0.1f32, 0.2, 0.3]);
    let styles = [glowing(e1), glowing(e2)];
    rig.stage_wet(&mirror_scene(1), &styles);
    let mut core = rig.core();
    let water_boxes = boxes(&mirror_scene(1));
    let s = f64::from(params().s);
    let cap = f64::from(CAP);
    for (i, (pitch, height)) in [(10.0f32, 6.0f32), (30.0, 10.0)].into_iter().enumerate() {
        let view = CoreCamera::orthographic([20.0, 3.0, 7.0], 0.0, pitch, height).view(PIC);
        let mut shots = Vec::new();
        for style in [1, 2] {
            rig.load_wet(&mut core, &mirror_scene(style), &styles);
            shots.push(frame(&rig, &mut core, &view, wlook(true), PIC));
        }
        let (a, b) = (&shots[0], &shots[1]);
        let (mut within, mut beyond, mut wrong) = (0, 0, Vec::new());
        for p in 0..a.surface.len() {
            if a.surface[p] != b.surface[p] {
                continue;
            }
            let (o, d, t) = ray(&view, PIC, p, a.surface[p]);
            let w = path(o, d, t, &water_boxes);
            let Some((te, axis, _)) = w.entry else { continue };
            if axis != 1 || w.grazed {
                continue;
            }
            let pe = [o[0] + d[0] * te, o[1] + d[1] * te, o[2] + d[2] * te];
            let pc = [((pe[0] * s).floor() + 0.5) / s, pe[1], ((pe[2] * s).floor() + 0.5) / s];
            let r = [d[0], (-d[1]).max(0.05), d[2]];
            let rn = (r[0] * r[0] + r[1] * r[1] + r[2] * r[2]).sqrt();
            let r = r.map(|x| x / rn);
            let tw = (14.0 - pc[2]) / r[2];
            let hit = [pc[0] + r[0] * tw, pc[1] + r[1] * tw];
            if !(6.5..33.5).contains(&hit[0]) || !(2.5..16.5).contains(&hit[1]) {
                continue;
            }
            let crossings = tw * (r[0].abs() + r[1].abs() + r[2].abs());
            let cosi = (-d[1]).clamp(0.0, 1.0);
            let want = (f64::from(GAIN) * (0.02 + 0.98 * (1.0 - cosi).powi(5))).clamp(0.0, 1.0);
            let f: [f64; 3] = std::array::from_fn(|c| f64::from((a.wet[p][c] - b.wet[p][c]) / (e1[c] - e2[c])));
            if crossings <= cap - 1.5 {
                within += 1;
                if f.iter().any(|&x| (x - want).abs() > 0.004) {
                    wrong.push((p, "within the cap", crossings, want, f));
                }
            } else if crossings >= cap + 1.5 {
                beyond += 1;
                if f.iter().any(|&x| x.abs() > 1e-3) {
                    wrong.push((p, "beyond the cap", crossings, 0.0, f));
                }
            }
        }
        assert!(wrong.is_empty(), "pitch {pitch}: {} wrong (pixel, where, crossings, want f, got f), e.g. {:?}", wrong.len(), &wrong[..wrong.len().min(4)]);
        assert!(within >= 20 && beyond >= 20, "pitch {pitch}: {within} pixels within the cap, {beyond} beyond (view {i})");
    }
    rig.no_errors();
}

// --- the refine where water is near -----------------------------------------------------------------

// RC-WATER's 3x3 refine of pixels near water (`refineWater`) is gone with WATER-RASTER: water
// edges take the raster's coverage (WATER-TESTS-2: coverage antialiasing at a water edge).

// WATER-TESTS-2: WATER-RASTER's surfaces, coverage, life, mirror sky, bloom and water depth.
#[path = "water_raster.rs"]
mod raster;

// FREE-WATER: W-TILES (the shade over the wet tiles alone) and W-GREEDY (merged water quads).
#[path = "water_free.rs"]
mod free_water;


/// The fixed-view film assertions, exercised on both free-camera paths. The depth is
/// below the surface ramp but inside the wet ramp; rounded geometry still spans a row.
#[test]
fn water_film_in_the_free_camera() {
    use crate::voxel::WaterFilm;
    use crate::wgpu_backend::render_core::screen_water::ScreenWater;
    const SIZE: (u32, u32) = (144, 90);
    for screen in [None, Some(ScreenWater::calm()), Some(ScreenWater::lively())] {
        let ramps = WaterFilm { wet_from: 0.0, wet_full: 0.004, skin_from: 0.5, full: 0.6, darken: 0.0 };
        let mut p = wparams(false);
        p.raster_w = SIZE.0;
        p.raster_h = SIZE.1;
        p.film = ramps;
        let Some(mut rig) = wrig(p) else { return };
        // The pale floor clips to white under this rig's top gain, hiding the traced
        // water's shallow absorption/scatter in the final sRGB picture. Keep headroom.
        let bare = ground(DARK);
        rig.stage_wet(&bare, &[grey()]);
        let mut core = rig.core();
        let view = CoreCamera::orthographic([20.0, 2.0, 12.0], 25.0, 60.0, 15.0).view(SIZE);
        let look = CoreLook { primary: MESH_4X, water_screen: screen, aa: Antialias::None,
            water: true, haze: false, life: false, ..CoreLook::default() };
        let floor = frame(&rig, &mut core, &view, look, SIZE);
        let mut film = bare.clone();
        for z in 6..18 {
            for x in 12..28 { water(&mut film, x, 2, z, 11); }
        }
        rig.load_wet(&mut core, &film, &[grey()]);
        let hidden = frame(&rig, &mut core, &view, look, SIZE);
        assert_eq!(floor.rgba, hidden.rgba, "surfaceless film must be bare floor, screen={screen:?}");
        let mut draw = |knobs: WaterFilm| {
            p.film = knobs;
            rig.r.set_params(p).unwrap();
            rig.load_wet(&mut core, &film, &[grey()]);
            frame(&rig, &mut core, &view, look, SIZE)
        };
        let half = draw(WaterFilm { darken: 0.6, ..ramps });
        let full = draw(WaterFilm { darken: 0.6, wet_full: 0.0, ..ramps });
        let off = draw(WaterFilm::OFF);
        let restored = draw(ramps);
        let sum = |w: &Wet| w.rgba.chunks_exact(4).map(|c| c[..3].iter().map(|&v| u64::from(v)).sum::<u64>()).sum::<u64>();
        assert!(sum(&full) < sum(&half) && sum(&half) < sum(&hidden), "wet darkening is graded, screen={screen:?}");
        assert_ne!(off.rgba, hidden.rgba, "the fixture must see the full water, screen={screen:?}");
        assert_eq!(restored.rgba, hidden.rgba, "restoring the film must hide the surface again, screen={screen:?}");
        rig.no_errors();
    }
}

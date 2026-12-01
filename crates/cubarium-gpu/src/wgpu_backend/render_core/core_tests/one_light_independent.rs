//! ONE-LIGHT-TESTS: independent checks of ONE-LIGHT, "one lit square a pixel" for terrain
//! whose texels are smaller than a pixel (the owner, 2026-12-01: "yes one lit square a pixel
//! is fine", on the condition that the speckled ground neither bands nor sparkles).
//!
//! The requirement, as these tests read it: where a texel spans a pixel or more the light is
//! exactly the old rule's; under `[light] one_light_full_px` a pixel may take ONE light, but
//! each sample keeps its own material, so a bright sub-pixel speck counts by its coverage and
//! never makes rows or bands; between the two the rules blend with no seam; the pick surface
//! never changes; a frame owes nothing to the frame before; and the old rule is one switch
//! away.
//!
//! Oracles, never the new code's output:
//! - coverage worked by hand: each MSAA sample's world point on the floor's top (the view's
//!   own rays at the standard Vulkan sample positions), its texel by `rcFrame`'s documented
//!   numbering, its material from the hand-made atlas, and each material's colour under the
//!   floor's uniform light read from a close view (texels four pixels wide) where every rule
//!   is the exact one;
//! - the old rule (`shade_cap_texels` 3: the pinned class-aware cap) or the exact one
//!   (`ShadeCap::OFF`) drawn in the same test where the requirement says "as before";
//! - translation by whole pixels: a parallel camera moved by a whole number of pixels must
//!   move the picture with it, as the old rule's does (checked in the same test), so nothing
//!   may depend on where the screen's 8 x 8 thread groups or its edges fall.
//!
//! GPU tests skip without an adapter, as the crate's other GPU tests do. Set
//! `CUBARIUM_ONE_LIGHT_PICS=<dir>` to have a failing comparison write its two pictures (PPM).
//!
//! A child of `core_tests`, sharing its rig and readbacks.
#![forbid(unsafe_code)]

use super::*;
use crate::voxel::{TEX_VARIANTS, TEXTURE_SLOTS};
use crate::wgpu_backend::mesh_core::ShadeCap;
use crate::wgpu_backend::render_core::{RayMap, EdgeRules, Primary, SunPath, WorkCounts};

/// The floor's top plane: soil at y 1, open above.
const FLOOR_TOP: f64 = 2.0;

/// Violet ground and cyan specks, as in the owner's still (sRGB).
const VIOLET: [u8; 4] = [48, 12, 86, 255];
const CYAN: [u8; 4] = [24, 246, 252, 255];

/// Standard Vulkan sample positions (origin at the pixel's top-left corner, y down).
const MS1: [[f64; 2]; 1] = [[0.5, 0.5]];
const MS4: [[f64; 2]; 4] = [[0.375, 0.125], [0.875, 0.375], [0.125, 0.625], [0.625, 0.875]];
const MS8: [[f64; 2]; 8] = [
    [0.5625, 0.3125], [0.4375, 0.6875], [0.8125, 0.5625], [0.3125, 0.1875],
    [0.1875, 0.8125], [0.0625, 0.4375], [0.6875, 0.9375], [0.9375, 0.0625],
];

fn sample_positions(samples: u32) -> &'static [[f64; 2]] {
    match samples {
        1 => &MS1,
        4 => &MS4,
        8 => &MS8,
        n => panic!("no standard positions for {n} samples"),
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Rule {
    /// The configured rule: `shade_cap_texels` 1, one light under a pixel.
    New,
    /// `shade_cap_texels` 3's cap, pinned: the old rule.
    Old,
    /// Every texel shaded.
    Exact,
}

fn look(samples: u32, sun: SunPath) -> CoreLook {
    CoreLook {
        primary: Primary::Mesh { samples },
        stamped: false,
        life: false,
        haze: false,
        water: false,
        aa: Antialias::None,
        sun,
        ..CoreLook::default()
    }
}

/// The core tests' world with one light on, every number it depends on stated here.
fn one_light_params(full_px: f32) -> VoxelParams {
    VoxelParams { shade_cap_texels: 1, shade_cap_under_px: 1.0, one_light_full_px: full_px, ..params() }
}

fn open_rig_on(gpu: Gpu, p: VoxelParams, atlas: &VoxelTextures) -> Rig {
    assert_eq!((p.s, p.rise), (4, 2), "the hand mapping assumes 4 texels a side and 2 texture rows a top");
    let r = VoxelRenderer::new(&gpu, p, atlas).expect("renderer");
    let target = Headless::new(&gpu, &r).expect("headless target");
    Rig { gpu, r, target, key: 0 }
}

fn open_rig(p: VoxelParams, atlas: &VoxelTextures) -> Option<Rig> {
    match Gpu::open() {
        Ok(gpu) => {
            let info = gpu.adapter.get_info();
            eprintln!("ONE-LIGHT-TESTS GPU: {} ({:04x}:{:04x})", info.name, info.vendor, info.device);
            Some(open_rig_on(gpu, p, atlas))
        }
        Err(e) => {
            eprintln!("skipped: no GPU device ({e})");
            None
        }
    }
}

/// The soil top's tile: violet, with cyan where `bright` (every variant the same, so the
/// pattern is the texel's alone).
fn speck_atlas(p: &VoxelParams) -> VoxelTextures {
    let mut atlas = VoxelTextures::empty(p.s, p.rise);
    let slot = TEXTURE_SLOTS.iter().position(|s| s.0 == "soil-top").expect("soil-top slot");
    let (w, h) = atlas.face_size(slot);
    assert_eq!((w, h), (4, 2));
    let tile: Vec<u8> = (0..h).flat_map(|row| (0..w).flat_map(move |du| if bright_texture(du, row) { CYAN } else { VIOLET })).collect();
    for v in 0..TEX_VARIANTS {
        atlas.put(slot, v, &tile).expect("put the speck tile");
    }
    atlas
}

/// The tile: a checkerboard of texture texels (four columns, two rows).
fn bright_texture(du: u32, row: u32) -> bool {
    (du + row) % 2 == 1
}

/// A floor-top texel: (cell x, cell z, du, dv) as `rcFrame` numbers a top face: `du` along
/// +x, `dv` from the cell's +z edge toward -z; a top slot holds `RISE` rows, `dv * RISE / S`.
type Texel = [i64; 4];

fn texel_bright(t: Texel) -> bool {
    bright_texture(t[2] as u32, (t[3] * 2 / 4) as u32)
}

/// The floor-top texel the ray of picture point `q` meets, or `None` when the point lies
/// within a thousandth of a texel of a texel edge (a sample there is a coin toss).
fn floor_texel(view: &CoreView, q: [f64; 2]) -> Option<Texel> {
    let (o, d) = view.rays.at([q[0] as f32, q[1] as f32]);
    let (o, d) = (o.map(f64::from), d.map(f64::from));
    let t = (FLOOR_TOP - o[1]) / d[1];
    let (x, z) = (o[0] + t * d[0], o[2] + t * d[2]);
    let (tx, tz) = (x * 4.0, z * 4.0);
    let near_edge = |v: f64| {
        let f = v - v.floor();
        !(1e-3..=1.0 - 1e-3).contains(&f)
    };
    if near_edge(tx) || near_edge(tz) {
        return None;
    }
    let (cx, cz) = (x.floor() as i64, z.floor() as i64);
    let du = tx.floor() as i64 - 4 * cx;
    let dv = 3 - (tz.floor() as i64 - 4 * cz);
    Some([cx, cz, du, dv])
}

/// Each sample's floor texel for pixel `(x, y)`, or `None` if any is near a texel edge.
fn pixel_texels(view: &CoreView, samples: u32, x: u32, y: u32) -> Option<Vec<Texel>> {
    sample_positions(samples).iter().map(|s| floor_texel(view, [f64::from(x) + s[0], f64::from(y) + s[1]])).collect()
}

struct Pic {
    rgba: Vec<u8>,
    /// The final colour, linear (rgba16f).
    lin: Vec<[f32; 4]>,
    surface: Vec<[u32; 4]>,
    counts: WorkCounts,
    size: (u32, u32),
}

fn half(bits: u16) -> f32 {
    let (s, e, m) = (bits >> 15, (bits >> 10) & 31, f32::from(bits & 1023));
    let v = match e {
        0 => m * 2f32.powi(-24),
        31 => if m == 0.0 { f32::INFINITY } else { f32::NAN },
        _ => (1.0 + m / 1024.0) * 2f32.powi(i32::from(e) - 15),
    };
    if s == 1 { -v } else { v }
}

fn draw(rig: &Rig, core: &mut RenderCore, view: &CoreView, look: CoreLook, size: (u32, u32), rule: Rule) -> Pic {
    match rule {
        Rule::New => core.use_configured_shade_cap(),
        Rule::Old => core.set_shade_cap(ShadeCap::default().for_height(size.1)),
        Rule::Exact => core.set_shade_cap(ShadeCap::OFF),
    }
    let (rgba, _) = core.render(&rig.gpu, &rig.r, view, look, size).expect("core frame");
    if matches!(look.sun, SunPath::Hardware) {
        assert!(core.hardware_sun_drawn(), "a hardware-sun frame did not trace its sun");
    }
    let surface = core.read_surface(&rig.gpu).expect("surface");
    let t = core.targets.as_ref().unwrap();
    let lin: Vec<[f32; 4]> = read_raw(&rig.gpu, &t.final_.texture, 8)
        .chunks_exact(8)
        .map(|c| std::array::from_fn(|i| half(u16::from_le_bytes([c[2 * i], c[2 * i + 1]]))))
        .collect();
    let n = (size.0 * size.1) as usize;
    assert_eq!((rgba.len(), lin.len(), surface.len()), (4 * n, n, n), "the frame's outputs are not {size:?}");
    let counts = core.work_counts(&rig.gpu).expect("work counts");
    Pic { rgba, lin, surface, counts, size }
}

/// Write `a` and `b` as PPM under `$CUBARIUM_ONE_LIGHT_PICS` (when set) for a failure report.
fn save_pair(name: &str, a: (&str, &Pic), b: (&str, &Pic)) {
    let Ok(dir) = std::env::var("CUBARIUM_ONE_LIGHT_PICS") else { return };
    let _ = std::fs::create_dir_all(&dir);
    for (what, pic) in [a, b] {
        let mut out = format!("P6\n{} {}\n255\n", pic.size.0, pic.size.1).into_bytes();
        for px in pic.rgba.chunks_exact(4) {
            out.extend_from_slice(&px[..3]);
        }
        let path = format!("{dir}/{name}-{what}.ppm");
        match std::fs::write(&path, out) {
            Ok(()) => eprintln!("saved {path}"),
            Err(e) => eprintln!("could not save {path}: {e}"),
        }
    }
}

/// A parallel camera straight down, `texel_px` pixels a texel on `size`, its focus moved by
/// `shift` pixels (x right, y down) of its own picture.
fn down(focus: Vec3, texel_px: f32, size: (u32, u32), shift: [f32; 2]) -> CoreView {
    // Yaw 90: the picture's rows run along x (the ring), its columns along -z (24 deep).
    parallel(focus, 90.0, 90.0, size.1 as f32 / (4.0 * texel_px), size, shift)
}

fn parallel(focus: Vec3, yaw: f32, pitch: f32, height: f32, size: (u32, u32), shift: [f32; 2]) -> CoreView {
    let base = CoreCamera::orthographic(focus, yaw, pitch, height).view(size);
    let (ox, oy) = (base.rays.origin_x, base.rays.origin_y);
    let moved = std::array::from_fn(|i| focus[i] + shift[0] * ox[i] + shift[1] * oy[i]);
    CoreCamera::orthographic(moved, yaw, pitch, height).view(size)
}

fn max_abs_rgb(a: [f32; 4], b: [f64; 3]) -> f64 {
    (0..3).map(|c| (f64::from(a[c]) - b[c]).abs()).fold(0.0, f64::max)
}

// --- coverage: the speckled ground ----------------------------------------------------------

/// The linear colour of the violet and the cyan texel under the floor's light, from a close
/// view (texels four pixels wide: every rule is the exact one there) at 4x: the pixels whose
/// samples all met one material. The light is uniform, so every such pixel of a material
/// agrees (checked: a speck pattern under a varying light would make the oracle meaningless).
fn material_colours(rig: &Rig, core: &mut RenderCore, sun: SunPath) -> [[f64; 3]; 2] {
    let size = (40, 64);
    let view = down([20.0, 2.0, 12.0], 4.0, size, [0.0; 2]);
    let pic = draw(rig, core, &view, look(4, sun), size, Rule::Exact);
    let mut seen: [Vec<[f32; 4]>; 2] = [Vec::new(), Vec::new()];
    for y in 0..size.1 {
        for x in 0..size.0 {
            let Some(ts) = pixel_texels(&view, 4, x, y) else { continue };
            if !ts.iter().all(|t| (2..=21).contains(&t[1])) {
                continue;
            }
            let m = texel_bright(ts[0]);
            if ts.iter().all(|t| texel_bright(*t) == m) {
                seen[usize::from(m)].push(pic.lin[(y * size.0 + x) as usize]);
            }
        }
    }
    std::array::from_fn(|m| {
        let v = &seen[m];
        assert!(v.len() >= 50, "material {m}: only {} close pixels met it alone", v.len());
        let mean: [f64; 3] = std::array::from_fn(|c| v.iter().map(|p| f64::from(p[c])).sum::<f64>() / v.len() as f64);
        let spread = v.iter().map(|p| max_abs_rgb(*p, mean)).fold(0.0, f64::max);
        assert!(spread < 2e-3, "material {m}: the floor's light is not uniform (spread {spread})");
        mean
    })
}

/// Pixel colour = the mean over its samples of (its texel's material under the one light),
/// by hand, at every pixel of flat speckled ground, for each rule, at 1x, 4x and 8x MSAA, at
/// 0.5 px a texel (one light, with the neighbour exchange at full strength), 0.78 px (one
/// light, the exchange about half on), 0.9 px (the blend) and 1.25 px (the exact zone), and with the
/// camera moved by fractions of a pixel. A pointwise bound at every pixel also bounds every
/// row's and column's periodic component and the change under motion beyond what coverage
/// itself does (both rules must follow it). Tolerance 3e-3 linear: f16 rounding of the
/// colours read and stored (2^-11 of values under 1.2, three of them, and the blend's f16
/// shared light) is under 2e-3; one sample's share at 8x is (0.92 - 0.004) / 8 = 0.11 green.
/// Rejects a relaxed pixel that takes its material (or the cyan's brightness) from one texel,
/// a pixel weighted by texels rather than samples, a dropped or doubled sample, a blend that
/// loses or repeats a pixel, and a sky or stale colour mixed in.
fn speck_coverage_case(rig: &mut Rig, sun: SunPath, sample_counts: &[u32], make: &dyn Fn(&Rig) -> RenderCore) {
    rig.load(&Scene::empty().floor());
    let mut core = make(rig);
    core.set_counting(&rig.gpu, true);
    let colours = material_colours(rig, &mut core, sun);
    assert!(colours[1][1] - colours[0][1] > 0.5, "the specks are not bright against the ground: {colours:?}");
    let size = (40, 64);
    let mut bad = Vec::new();
    let mut checked = 0usize;
    for &samples in sample_counts {
        for texel_px in [0.5f32, 0.78, 0.9, 1.25] {
            for shift in [[0.0, 0.0], [0.3, 0.0], [0.0, 0.55], [0.37, 0.81]] {
                let view = down([20.0, 2.0, 12.0], texel_px, size, shift);
                let exact = draw(rig, &mut core, &view, look(samples, sun), size, Rule::Exact);
                let new = draw(rig, &mut core, &view, look(samples, sun), size, Rule::New);
                let tag = format!("{samples}x, {texel_px} px a texel, shifted {shift:?}");
                let c = new.counts;
                if samples > 1 && texel_px < 0.8 {
                    assert!(c.one_light_pixels > 0, "{tag}: no pixel took one light: {c:?}");
                    // The package's cost rule: a pixel under one light lists no extra job.
                    assert_eq!(c.listed, 0, "{tag}: pixels under one light were listed for the extra pass: {c:?}");
                } else if samples > 1 && texel_px == 0.9 {
                    assert!(c.one_light_blend > 0, "{tag}: no blend pixel: {c:?}");
                } else {
                    assert_eq!((c.one_light_pixels, c.one_light_blend), (0, 0), "{tag}: one light where texels cover a pixel or there is one sample");
                }
                assert!(new.surface == exact.surface, "{tag}: the pick surface changed");
                let mut first = None;
                for y in 0..size.1 {
                    for x in 0..size.0 {
                        let Some(ts) = pixel_texels(&view, samples, x, y) else { continue };
                        if !ts.iter().all(|t| (2..=21).contains(&t[1])) {
                            continue;
                        }
                        let want: [f64; 3] = std::array::from_fn(|ch| ts.iter().map(|t| colours[usize::from(texel_bright(*t))][ch]).sum::<f64>() / ts.len() as f64);
                        let bright = ts.iter().filter(|t| texel_bright(**t)).count();
                        for (rule, pic) in [("exact", &exact), ("new", &new)] {
                            let got = pic.lin[(y * size.0 + x) as usize];
                            let err = max_abs_rgb(got, want);
                            checked += 1;
                            if err > 3e-3 {
                                first.get_or_insert(rule);
                                bad.push(format!("{tag}: {rule} ({x},{y}) {bright}/{} cyan samples: got {:?} want {want:?}", ts.len(), &got[..3]));
                            }
                        }
                    }
                }
                if first.is_some() {
                    save_pair(&format!("speck-{samples}x-{texel_px}px-{}-{}", shift[0], shift[1]), ("exact", &exact), ("new", &new));
                }
            }
        }
    }
    assert!(checked > 20_000, "only {checked} pixel checks: the fixture is mostly off the floor");
    assert!(bad.is_empty(), "{} of {checked} pixel colours are not the hand-worked coverage mix, e.g.\n{}", bad.len(), bad[..bad.len().min(8)].join("\n"));
    rig.no_errors();
}

#[test]
fn a_subpixel_speck_counts_by_its_sample_coverage_never_at_full_brightness() {
    let p = one_light_params(0.8);
    let Some(mut rig) = open_rig(p.clone(), &speck_atlas(&p)) else { return };
    speck_coverage_case(&mut rig, SunPath::March, &[1, 4, 8], &|r: &Rig| r.core());
}

// --- shadow edges, faces and thread groups -----------------------------------------------------

/// The floor and a wall right round the ring at z 12, y 2..4: its top (y 5) throws a straight
/// shadow edge along x across the middle of the floor cells at z 14 (the sun leans 0.41 in -z
/// per 0.79 up: 3 x 0.52 = 1.56 past the wall's back face), so those faces are half lit.
fn wall_scene() -> Scene {
    let mut s = Scene::empty().floor();
    for x in 0..W {
        for y in 2..5 {
            s.solid(x, y, 12, 2);
        }
    }
    s
}

/// `wall_scene` with a pillar, a low block and a step, for diagonal shadow edges, side faces
/// toward and away from the sun, and creases.
fn busy_scene() -> Scene {
    let mut s = wall_scene();
    for y in 2..7 {
        s.solid(8, y, 5, 2);
    }
    for (x, z) in [(20, 17), (21, 17), (20, 18)] {
        for y in 2..4 {
            s.solid(x, y, z, 2);
        }
    }
    for y in 2..3 {
        for z in 4..9 {
            s.solid(30, y, z, 3);
            s.solid(31, y, z, 3);
        }
    }
    s
}

/// Non-identical RGBA pixels in the common rectangle inset by `margin`.
/// Margin one retains every pixel with all eight neighbours in both frames.
fn untranslated(base: &Pic, moved: &Pic, k: u32, m: u32, margin: u32) -> Vec<(u32, u32, u8)> {
    let (w, h) = base.size;
    let mut out = Vec::new();
    for y in margin..h - m - margin {
        for x in margin..w - k - margin {
            let a = (4 * (y * w + x)) as usize;
            let b = (4 * ((y + m) * w + x + k)) as usize;
            let d = (0..4).map(|c| moved.rgba[a+c].abs_diff(base.rgba[b+c])).max().unwrap();
            if d != 0 { out.push((x, y, d)); }
        }
    }
    out
}

/// A parallel camera moved by whole pixels draws the same picture moved by those pixels, at
/// `texel_px` pixels a texel (one light everywhere: 0.8 px, where the neighbour exchange is
/// exactly off, so the anchors' shared lights alone are judged; or 0.5 px, the exchange at
/// full strength), straight down and
/// oblique from either side (top faces, side faces toward and away from the sun, the wall's
/// shadow edge along the rows and the pillar's diagonal one), at 4x and 8x, on a 99 x 61
/// picture (not a multiple of 8: its last thread groups are partial). The old rule's picture
/// is checked to move exactly so (the fixture's control), so any difference is the new rule
/// depending on where the 8 x 8 groups or the screen's edges fall: an anchor light shared
/// with the wrong pixels of a group, a group-edge seam in the shared light or the exchange
/// across shadow edges (a band every eight pixels along every shadow edge, standing still on
/// the screen while the ground moves under it). Also, for every view: the pick surface is the
/// old rule's word for word, and the first view drawn again at the end is the same picture,
/// surface and counts.
fn translation_case(rig: &mut Rig, sun: SunPath, make: &dyn Fn(&Rig) -> RenderCore, texel_px: f32) {
    rig.load(&busy_scene());
    let mut core = make(rig);
    core.set_counting(&rig.gpu, true);
    let size = (99u32, 61u32);
    // At 0.8 px a pixel is exactly 0.3125 voxels and the
    // footprint exactly 1 (the exchange's weight smoothstep(1, 1.25, 1) = 0).
    let step = 1.0 / (4.0 * texel_px);
    let mut problems = Vec::new();
    let mut first: Option<(CoreView, CoreLook, Pic)> = None;
    for (what, tilt) in [("straight down", 0.0), ("oblique", 0.5), ("oblique, the far side", -0.5)] {
        // A local ray plane with dyadic steps. Whole-pixel shifts are exact in
        // world space, including along the slanted rays on either side of a wall.
        let moved_view = |k: u32, m: u32| {
            let rays = RayMap {
                origin: [20.03125 + (m as f32 - 30.0) * step - 14.0 * tilt, 16.0,
                         12.046875 + (49.0 - k as f32) * step],
                origin_x: [0.0, 0.0, -step], origin_y: [step, 0.0, 0.0],
                dir: [tilt, -1.0, 0.0], dir_x: [0.0; 3], dir_y: [0.0; 3], reach: 64.0,
            };
            CoreView::parallel(rays, None, size)
        };
        for samples in [4u32, 8] {
            let look = look(samples, sun);
            let view0 = moved_view(0, 0);
            let old0 = draw(rig, &mut core, &view0, look, size, Rule::Old);
            let new0 = draw(rig, &mut core, &view0, look, size, Rule::New);
            let tag = format!("{what}, {samples}x, {texel_px} px a texel");
            assert!(new0.counts.one_light_pixels > 0, "{tag}: the rule did not engage: {:?}", new0.counts);
            if new0.surface != old0.surface {
                problems.push(format!("{tag}: pick surface differs from the old rule at {} pixels", (0..old0.surface.len()).filter(|&p| old0.surface[p] != new0.surface[p]).count()));
            }
            if texel_px == 0.5 {
                assert!(new0.counts.one_light_mixed > 0, "{tag}: no exchange across the fixture's shadows");
            }
            for (k, m) in [(1u32, 0u32), (0, 1), (3, 5), (7, 2)] {
                let view = moved_view(k, m);
                let old = draw(rig, &mut core, &view, look, size, Rule::Old);
                // Every overlapping pixel with its eight neighbours in both pictures.
                let control = untranslated(&old0, &old, k, m, 1);
                assert!(control.is_empty(), "{tag} ({k},{m}): exact control differs at {} pixels, e.g. {:?}", control.len(), control.first());
                let new = draw(rig, &mut core, &view, look, size, Rule::New);
                assert!(new.surface == old.surface, "{tag}: moved pick words changed");
                let off = untranslated(&new0, &new, k, m, 1);
                if texel_px == 0.5 && tilt == 0.0 && samples == 4 && (k, m) == (3, 5) {
                    // Quantify what the border ruling excludes in one reproducible view.
                    let all = untranslated(&new0, &new, k, m, 0);
                    let rim: Vec<_> = all.into_iter().filter(|&(x,y,_)|
                        x == 0 || y == 0 || x+k+1 == size.0 || y+m+1 == size.1
                    ).collect();
                    eprintln!("3x5 translation: {} changed rim pixels, largest RGBA step {}",
                        rim.len(), rim.iter().map(|f| f.2).max().unwrap_or(0));
                }
                if !off.is_empty() {
                    let worst = off.iter().map(|o| o.2).max().unwrap();
                    let by_column: std::collections::BTreeMap<u32, usize> = off.iter().fold(Default::default(), |mut a, o| {
                        *a.entry((o.0 + k) % 8).or_default() += 1;
                        a
                    });
                    save_pair(&format!("moved-{tilt}-{samples}x-{texel_px}px-{k}-{m}"), ("base", &new0), ("moved", &new));
                    problems.push(format!("{tag} moved ({k},{m}): {} pixels do not move with the camera (worst {worst} codes; by base column mod 8 {by_column:?}), e.g. {:?}", off.len(), &off[..off.len().min(4)]));
                }
            }
            if first.is_none() {
                first = Some((view0, look, new0));
            }
        }
    }
    let (view, look, before) = first.unwrap();
    let again = draw(rig, &mut core, &view, look, size, Rule::New);
    assert!(again.rgba == before.rgba && again.surface == before.surface, "the first view drawn again after others differs");
    assert_eq!(rule_counts(&again.counts), rule_counts(&before.counts), "the first view's work counts differ the second time");
    assert!(problems.is_empty(), "{}", problems.join("\n"));
    rig.no_errors();
}

#[test]
fn moving_the_camera_by_whole_pixels_moves_the_shared_lights_with_it() {
    let p = one_light_params(0.8);
    let Some(mut rig) = open_rig(p.clone(), &VoxelTextures::empty(p.s, p.rise)) else { return };
    translation_case(&mut rig, SunPath::March, &|r: &Rig| r.core(), 0.8);
}

/// The same at 0.5 px a texel, where nearby one-light pixels also exchange light across
/// shadow edges: the exchange must not depend on the screen's 8 x 8 groups either (a dashed
/// band every eight pixels along a shadow edge that stands still while the ground moves).
#[test]
fn moving_the_camera_by_whole_pixels_moves_the_shadow_edge_exchange_with_it() {
    let p = one_light_params(0.8);
    let Some(mut rig) = open_rig(p.clone(), &VoxelTextures::empty(p.s, p.rise)) else { return };
    translation_case(&mut rig, SunPath::March, &|r: &Rig| r.core(), 0.5);
}

/// Bilinear linear-light intensity at screen coordinates measured from pixel centres.
fn shadow_green(pic: &Pic, x: f32, y: f32) -> f32 {
    let (i, j) = (x.floor() as u32, y.floor() as u32);
    let read = |u, v| pic.lin[(v * pic.size.0 + u) as usize][1];
    let row = |v| read(i, v) + x.fract() * (read(i + 1, v) - read(i, v));
    row(j) + y.fract() * (row(j + 1) - row(j))
}

/// A wall of height six above a flat floor casts one straight shadow. Its outer
/// edge is the top of the wall projected along the sun ray onto the floor. Use
/// that construction to select a strip of uniform soil, and the exact picture's
/// dark and bright plateaus to locate its half-intensity crossing in each row.
///
/// The bound is half the projected face plus half a pixel (the parent's ruling, 2026-12-01,
/// replacing its own half-face bound). One light a face, taken at the face's centre, can
/// move an edge by half the face. One light a PIXEL, which is what the owner accepted ("one
/// lit square a pixel is fine"), then places that edge on the pixel grid, where the exact
/// rule placed it by sample coverage inside the pixel: up to half a pixel more. The case
/// that set this: 4x, 0.5 px a texel, yaw 245, pitch 60 moved 1.1091 px where half the
/// face is 0.9715 px; straight views stayed inside half a face.
#[test]
fn shadow_edges_move_at_most_half_the_projected_face_and_half_a_pixel() {
    let mut failures = Vec::new();
    for slope in [-0.72f32, 0.78] {
        let mut p = one_light_params(0.8);
        p.sun = [0.0, 1.0, -slope];
        p.effects.ao = false;
        let Some(mut rig) = open_rig(p.clone(), &VoxelTextures::empty(p.s, p.rise)) else { return };
        let mut wall = Scene::empty().floor();
        for x in 0..W {
            for y in 2..8 { wall.solid(x, y, 12, 2); }
        }
        rig.load(&wall);
        let mut core = rig.core();
        core.set_counting(&rig.gpu, true);
        let edge_z = (if slope > 0.0 { 13.0 } else { 12.0 }) + 6.0 * slope;
        for (yaw, pitch) in [(90.0, 90.0), (270.0, 90.0), (65.0, 60.0), (245.0, 60.0)] {
            for px in [0.5f32, 0.8, 1.25] {
                // The orbit camera clamps its height to four world cells.
                let size = (23, 11u32.max((16.0 * px).ceil() as u32));
                let view = parallel([20.0, 2.0, edge_z], yaw, pitch, size.1 as f32 / (4.0 * px), size, [0.1875, 0.3125]);
                let floor_z = |x, y| {
                    let (o, d) = view.rays.at([x, y]);
                    o[2] + (2.0 - o[1]) * d[2] / d[1]
                };
                // Gradient of floor z per screen pixel. The perpendicular distance
                // between the two projected z-edges of a unit floor face is 1/|grad|.
                let z0 = floor_z(0.5, 0.5);
                let dx = floor_z(1.5, 0.5) - z0;
                let dy = floor_z(0.5, 1.5) - z0;
                let grad = dx.hypot(dy);
                let normal = [slope.signum() * dx / grad, slope.signum() * dy / grad];
                let half_face_px = 0.5 / grad;
                for samples in [4, 8] {
                    let mut look = look(samples, SunPath::March);
                    look.edges = EdgeRules::Off;
                    let old = draw(&rig, &mut core, &view, look, size, Rule::Old);
                    let new = draw(&rig, &mut core, &view, look, size, Rule::New);
                    assert!(old.surface == new.surface, "pick words at {px} px");
                    if px >= 1.0 {
                        assert_eq!(new.counts.one_light_pixels + new.counts.one_light_blend, 0, "close fixture");
                        assert!(new.rgba == old.rgba && new.lin == old.lin, "{samples}x close {yaw}/{pitch}: {} pixels changed", differing_px(&new, &old));
                        continue;
                    }
                    let mut worst = (0.0, 0);
                    let mut profiles = 0;
                    for y in 0..size.1 {
                        // Follow the screen normal through the geometric edge. A
                        // horizontal scan scaled by an angle can mistake stair steps
                        // in the sampled contour for displacement along this normal.
                        let x = (edge_z - floor_z(0.5, y as f32 + 0.5)) / dx;
                        let at = |t: f32| [x + t * normal[0], y as f32 + t * normal[1]];
                        let reach = 1.75 / grad;
                        if [-reach, reach].iter().any(|&t| {
                            let [x, y] = at(t);
                            x < 0.0 || y < 0.0 || x >= (size.0-1) as f32 || y >= (size.1-1) as f32
                        }) { continue; } // Both plateaus must be on the picture.
                        profiles += 1;
                        let green = |pic: &Pic, t| {
                            let [x, y] = at(t);
                            shadow_green(pic, x, y)
                        };
                        let dark = green(&old, -reach);
                        let light = green(&old, reach);
                        assert!(light-dark > 0.03, "missing exact plateaus, {yaw}/{pitch}, row {y}");
                        let half = (dark + light) * 0.5;
                        let crossing = |pic: &Pic| {
                            let (mut lo, mut hi) = (-reach, reach);
                            assert!(green(pic, lo) < half && green(pic, hi) > half, "missing shadow");
                            for _ in 0..20 {
                                let mid = (lo + hi) * 0.5;
                                if green(pic, mid) < half { lo = mid; } else { hi = mid; }
                            }
                            (hi + lo) * 0.5
                        };
                        let shift = (crossing(&new) - crossing(&old)).abs();
                        if shift > worst.0 { worst = (shift, y); }
                    }
                    assert!(profiles >= 3, "too little of the edge on screen");
                    if worst.0 > half_face_px + 0.5 {
                        save_pair(&format!("edge-{slope}-{yaw}-{px}-{samples}"), ("exact", &old), ("face", &new));
                        failures.push(format!("{samples}x, slope {slope}, yaw {yaw}, pitch {pitch}, {px} px, row {}: edge moved {:.4} px, bound {:.4} px", worst.1, worst.0, half_face_px + 0.5));
                    }
                }
            }
        }
        rig.no_errors();
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn texel_anchor_keeps_close_views_exact_and_far_picks_intact() {
    let mut p = one_light_params(0.8);
    p.one_light_anchor = crate::voxel::OneLightAnchor::Texel;
    let Some(mut rig) = open_rig(p.clone(), &speck_atlas(&p)) else { return };
    rig.load(&busy_scene());
    let mut core = rig.core();
    core.set_counting(&rig.gpu, true);
    let size = (33, 25);
    for samples in [1, 4, 8] {
        for px in [0.5, 1.0, 1.5] {
            let view = down([20.03125, 2.0, 14.046875], px, size, [0.0; 2]);
            let l = look(samples, SunPath::March);
            let old = draw(&rig, &mut core, &view, l, size, Rule::Old);
            let new = draw(&rig, &mut core, &view, l, size, Rule::New);
            assert!(new.surface == old.surface);
            if px >= 1.0 {
                assert!(new.rgba == old.rgba && new.lin == old.lin);
            } else if samples > 1 {
                assert!(new.counts.one_light_pixels > 0);
            }
        }
    }
    rig.no_errors();
}

/// One light per face, steady under sub-pixel motion: straight down at 0.8 px a texel (one
/// light, the exchange exactly off) over `wall_scene`, whose shadow edge crosses the middle of
/// the floor faces at z 14, the camera moved by quarter pixels across the edge and along it.
/// Every pixel whose samples (by hand) all lie on one floor face, one material, shows that
/// face under one light: the same colour at every such pixel of the face and every camera
/// position (f16 tolerance). The exact rule's picture is checked to differ across the z 14
/// face (the fixture's control: its texels are not lit alike). Rejects a pixel lit from its
/// first sample's texel, or any light that follows the sample positions rather than the face
/// (a shadow edge that crawls across a face as the camera moves), and a relaxed pixel listed
/// and relit texel by texel. (Faces by the wall's foot, z 13, keep their own edge bands and
/// are left out.)
#[test]
fn one_light_is_one_per_face_and_steady_under_subpixel_motion() {
    let p = one_light_params(0.8);
    let Some(mut rig) = open_rig(p.clone(), &VoxelTextures::empty(p.s, p.rise)) else { return };
    rig.load(&wall_scene());
    let mut core = rig.core();
    core.set_counting(&rig.gpu, true);
    let size = (64u32, 64u32);
    for samples in [4u32, 8] {
        let look = look(samples, SunPath::March);
        let mut faces: std::collections::BTreeMap<(i64, i64), Vec<(f32, [f32; 4])>> = Default::default();
        let mut exact_faces: std::collections::BTreeMap<(i64, i64), Vec<[f32; 4]>> = Default::default();
        for shift in [[0.0f32, 0.0], [0.25, 0.0], [0.5, 0.0], [0.75, 0.0], [0.0, 0.25], [0.0, 0.5], [0.4, 0.65]] {
            let view = down([20.0, 2.0, 16.0], 0.8, size, shift);
            let exact = draw(&rig, &mut core, &view, look, size, Rule::Exact);
            let new = draw(&rig, &mut core, &view, look, size, Rule::New);
            assert!(new.counts.one_light_pixels > 0 && new.counts.one_light_blend == 0, "{samples}x: not all one light at 0.8 px: {:?}", new.counts);
            for y in 0..size.1 {
                for x in 0..size.0 {
                    let Some(ts) = pixel_texels(&view, samples, x, y) else { continue };
                    let (cx, cz) = (ts[0][0], ts[0][1]);
                    if !(14..=20).contains(&cz) || !ts.iter().all(|t| t[0] == cx && t[1] == cz) {
                        continue;
                    }
                    let i = (y * size.0 + x) as usize;
                    faces.entry((cx, cz)).or_default().push((shift[0] + shift[1], new.lin[i]));
                    exact_faces.entry((cx, cz)).or_default().push(exact.lin[i]);
                }
            }
        }
        let spread = |v: &[[f32; 4]]| (0..3).map(|c| v.iter().map(|p| p[c]).fold(f32::MIN, f32::max) - v.iter().map(|p| p[c]).fold(f32::MAX, f32::min)).fold(0.0f32, f32::max);
        let control = exact_faces.iter().filter(|(k, _)| k.1 == 14).map(|(_, v)| spread(v)).fold(0.0f32, f32::max);
        assert!(control > 0.05, "{samples}x: the exact rule lights the z 14 faces alike (spread {control}): no shadow edge across them");
        let mut bad = Vec::new();
        for (face, v) in &faces {
            let colours: Vec<[f32; 4]> = v.iter().map(|p| p.1).collect();
            let s = spread(&colours);
            if s > 3e-3 {
                bad.push(format!("face {face:?}: {} pixels, spread {s:.4} linear", v.len()));
            }
        }
        assert!(faces.len() >= 20, "{samples}x: only {} faces seen whole by a pixel", faces.len());
        assert!(bad.is_empty(), "{samples}x: {} faces not under one steady light (exact z 14 spread {control:.3}):\n{}", bad.len(), bad.join("\n"));
    }
    rig.no_errors();
}

// --- the blend: its band, its list and its ends --------------------------------------------------

/// The worst case for the blend's list: every pixel of the picture a blend pixel (flat soil
/// filling the frame at 2/3 px a texel, full point 0.6), at 4x and 8x, on a frame-sized
/// picture and an odd one; the frame before drew other ground (rock tops and their edges), so
/// a pixel dropped from the list, or lit from another's entry, keeps a wrong colour. The
/// floor is one material on one face plane under one light, so every pixel's exact light and
/// its shared light are the same: each pixel must equal the exact rule's (f16 tolerance, as
/// above), every pixel is counted a blend pixel (the fixture's worst case), and the surface
/// is the exact rule's. At 1x nothing is blended or listed. Rejects a stash smaller than two
/// words an entry (entries overwritten past two thirds of the frame), a stash read at another
/// entry's place, and a list that drops pixels when it fills.
fn full_screen_blend_case(rig: &mut Rig, sun: SunPath, make: &dyn Fn(&Rig) -> RenderCore) {
    let mut before = Scene::empty().floor();
    for x in 0..W {
        for z in 0..D {
            if (x + z) % 2 == 0 {
                before.solid(x, 2, z, 2);
            }
        }
    }
    rig.load(&Scene::empty().floor());
    let mut core = make(rig);
    core.set_counting(&rig.gpu, true);
    for &size in &[(48u32, 96u32), (37, 53), (51, 75)] {
        for samples in [1u32, 4, 8] {
            let look = look(samples, sun);
            let tag = format!("{samples}x on {size:?}");
            let view = down([20.0, 2.0, 12.0], 2.0 / 3.0, size, [0.03125, 0.03125]);
            // Sample x span is 3/4 px (4x) or 7/8 px (8x), both wider than a texel.
            let mut expected_other = 0;
            for y in 0..size.1 {
                for x in 0..size.0 {
                    let mut ts = pixel_texels(&view, samples, x, y).expect("fixture sample on a grid edge");
                    ts.sort_unstable();
                    ts.dedup();
                    assert_eq!(ts.len() > 1, samples > 1, "{tag} at {x},{y}");
                    expected_other += ts.len() as u32 - 1;
                }
            }
            rig.load(&Scene::empty().floor());
            core.rebuild_bricks(&rig.gpu).unwrap();
            let exact = draw(rig, &mut core, &view, look, size, Rule::Exact);
            let p0 = exact.lin[0];
            let spread = exact.lin.iter().map(|p| max_abs_rgb(*p, [f64::from(p0[0]), f64::from(p0[1]), f64::from(p0[2])])).fold(0.0, f64::max);
            assert!(spread < 1e-3, "{tag}: the exact picture is not one colour (spread {spread}): the fixture is not flat ground");
            rig.load(&before);
            core.rebuild_bricks(&rig.gpu).unwrap();
            draw(rig, &mut core, &down([20.0, 2.0, 12.0], 2.0, size, [0.0; 2]), look, size, Rule::New);
            rig.load(&Scene::empty().floor());
            core.rebuild_bricks(&rig.gpu).unwrap();
            let new = draw(rig, &mut core, &view, look, size, Rule::New);
            let n = size.0 * size.1;
            // A missing invocation leaves only the main sample in the pixel's
            // radiance. With every pixel complete, any double invocation must add
            // at least one surplus other texel to the independently counted total.
            assert_eq!(new.counts.other, expected_other, "{tag}: executed extra texels");
            if samples > 1 {
                assert_eq!(new.counts.listed, n, "{tag}: list length");
                let list = core.mesh.as_ref().unwrap().test_extra_list();
                let words = crate::wgpu_backend::life_feed::read_words(&rig.gpu, list, 16 + 4 * u64::from(n)).unwrap();
                assert_eq!(words[3], n, "{tag}: indirect list count");
                let mut seen = vec![false; n as usize];
                for &entry in &words[4..] {
                    let pixel = if samples == 8 { entry & 0x0fff_ffff } else {
                        let (x, y) = (entry & 0xffff, entry >> 16);
                        assert!(x < size.0 && y < size.1, "{tag}: invalid entry ({x},{y})");
                        y * size.0 + x
                    };
                    assert!(!std::mem::replace(&mut seen[pixel as usize], true), "{tag}: double entry {pixel}");
                }
                assert!(seen.into_iter().all(|hit| hit), "{tag}: missing pixel");
                assert_eq!(new.counts.one_light_blend, n, "{tag}: not every pixel was a blend pixel: {:?}", new.counts);
            } else {
                assert_eq!((new.counts.one_light_blend, new.counts.listed), (0, 0), "{tag}: one sample blended or listed");
            }
            let wrong: Vec<_> = (0..n as usize).filter(|&p| max_abs_rgb(new.lin[p], [f64::from(exact.lin[p][0]), f64::from(exact.lin[p][1]), f64::from(exact.lin[p][2])]) > 3e-3).collect();
            if !wrong.is_empty() {
                save_pair(&format!("full-blend-{samples}x-{}x{}", size.0, size.1), ("exact", &exact), ("new", &new));
            }
            assert!(wrong.is_empty(), "{tag}: {} of {n} pixels differ from the exact light, e.g. pixels {:?}", wrong.len(), &wrong[..wrong.len().min(8)]);
            assert!(new.surface == exact.surface, "{tag}: the pick surface changed");
            rig.no_errors();
        }
    }
}

#[test]
fn every_pixel_a_blend_pixel_fits_the_list_and_takes_the_exact_light() {
    let p = one_light_params(0.6);
    let Some(mut rig) = open_rig(p.clone(), &VoxelTextures::empty(p.s, p.rise)) else { return };
    full_screen_blend_case(&mut rig, SunPath::March, &|r: &Rig| r.core());
}

/// Near one pixel a texel the blend is nearly all exact light, and a pixel whose samples all
/// met one texel is lit exactly. `wall_scene`'s shadow edge runs along x through the middle
/// of the floor faces at z 14, so there a face's texels do not share one light, and the
/// floor by the wall's foot has a crease. Straight down at 4x and 8x:
/// - 0.99 px a texel: the blend's weight is smoothstep(4 (1 / 0.99 - 1)) = 0.005, so every
///   pixel is within 3 % of the shadow's contrast (plus f16) of the exact rule's. Rejects an
///   inverted blend weight (one light at the 1 px end: a seam where texels cross one pixel)
///   and a band that starts above one pixel.
/// - 0.9 px: every pixel whose samples all met ONE texel (by hand) is that texel's exact
///   colour: one texel is already one light, and taking another texel's light for it moves
///   the shadow edge for nothing. (The brief's requirement; the implementer's claim is that
///   the extra pass "makes only their exact texels".)
#[test]
fn near_one_pixel_the_blend_is_nearly_the_exact_light() {
    near_one_case(&[0.99]);
}

#[test]
fn a_blend_pixel_whose_samples_met_one_texel_is_lit_exactly() {
    near_one_case(&[0.9]);
}

fn near_one_case(texel_sizes: &[f32]) {
    let p = one_light_params(0.8);
    let Some(mut rig) = open_rig(p.clone(), &VoxelTextures::empty(p.s, p.rise)) else { return };
    rig.load(&wall_scene());
    let mut core = rig.core();
    core.set_counting(&rig.gpu, true);
    let size = (64u32, 64u32);
    let mut problems = Vec::new();
    for samples in [4u32, 8] {
        let look = look(samples, SunPath::March);
        // Columns over z 13..22 at 0.9 px (3.6 px a voxel, 64 px = 17.8 voxels).
        let focus = [20.0, 2.0, 17.5];
        for &texel_px in texel_sizes {
            let view = down(focus, texel_px, size, [0.0; 2]);
            let exact = draw(&rig, &mut core, &view, look, size, Rule::Exact);
            let new = draw(&rig, &mut core, &view, look, size, Rule::New);
            let tag = format!("{samples}x, {texel_px} px a texel");
            assert!(new.surface == exact.surface, "{tag}: the pick surface changed");
            // The floor beyond the wall, by hand: every sample on a floor cell at z 13..=21.
            let floor: Vec<(u32, u32, Vec<Texel>)> = (0..size.1)
                .flat_map(|y| (0..size.0).map(move |x| (x, y)))
                .filter_map(|(x, y)| pixel_texels(&view, samples, x, y).map(|t| (x, y, t)))
                .filter(|(_, _, t)| t.iter().all(|t| (13..=21).contains(&t[1])))
                .collect();
            assert!(floor.len() > 1000, "{tag}: only {} floor pixels", floor.len());
            let greens: Vec<f32> = floor.iter().map(|(x, y, _)| exact.lin[(y * size.0 + x) as usize][1]).collect();
            let contrast = f64::from(greens.iter().cloned().fold(f32::MIN, f32::max) - greens.iter().cloned().fold(f32::MAX, f32::min));
            assert!(contrast > 0.05, "{tag}: no shadow on the floor (green range {contrast})");
            let mut wrong = Vec::new();
            let mut one_texel = 0;
            for (x, y, ts) in &floor {
                let p = (y * size.0 + x) as usize;
                let e = exact.lin[p];
                let err = max_abs_rgb(new.lin[p], [f64::from(e[0]), f64::from(e[1]), f64::from(e[2])]);
                if texel_px > 0.95 {
                    if err > 0.03 * contrast + 2e-3 {
                        wrong.push((*x, *y, err));
                    }
                } else if ts.iter().all(|t| *t == ts[0]) {
                    one_texel += 1;
                    if err > 3e-3 {
                        wrong.push((*x, *y, err));
                    }
                }
            }
            if texel_px < 0.95 {
                // At 8x the samples span 7/8 of a pixel, so a 0.9 px texel rarely holds them all.
                assert!(samples == 8 || one_texel > 20, "{tag}: only {one_texel} one-texel pixels");
                assert!(new.counts.one_light_blend > 0, "{tag}: no blend pixel: {:?}", new.counts);
            }
            if !wrong.is_empty() {
                save_pair(&format!("near-one-{samples}x-{texel_px}px"), ("exact", &exact), ("new", &new));
                let worst = wrong.iter().map(|w| w.2).fold(0.0, f64::max);
                problems.push(format!("{tag}: {} pixels off the exact light (worst {worst:.4} linear, contrast {contrast:.3}; one-texel pixels {one_texel}), e.g. {:?}", wrong.len(), &wrong[..wrong.len().min(6)]));
            }
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
    rig.no_errors();
}

/// `[light] one_light_full_px` at 0, 0.8, 1 and (the raw parameter, past the registry's
/// range) 1.5, in one perspective view whose texels run from about 1.4 px to under 0.6 px
/// over `busy_scene`. Each is defined behaviour: every final colour finite, no device error,
/// the pick surface the old rule's, and every pixel whose main texel spans 1.02 px or more
/// (worked by hand from its depth) the old rule's byte for byte. And each does what it says:
/// 0 is one light nowhere (the old picture whole); 0.8 has pixels under one light and in the
/// blend; 1 and above leave the blend empty (its band is a ten-thousandth of a texel a pixel
/// wide: at most three pixels may fall in it) and draw the same picture as each other.
#[test]
fn the_full_point_knob_is_defined_at_0_08_1_and_above() {
    let size = (96u32, 64u32);
    let fov = 40.0f32;
    let view = CoreCamera::perspective([20.0, 4.0, 12.0], 200.0, 30.0, fov, 24.0).view(size);
    let mut pictures = Vec::new();
    for full in [0.0f32, 0.8, 1.0, 1.5] {
        let p = one_light_params(full);
        let Some(mut rig) = open_rig(p.clone(), &VoxelTextures::empty(p.s, p.rise)) else { return };
        rig.load(&busy_scene());
        let mut core = rig.core();
        core.set_counting(&rig.gpu, true);
        let look = look(4, SunPath::March);
        let old = draw(&rig, &mut core, &view, look, size, Rule::Old);
        let new = draw(&rig, &mut core, &view, look, size, Rule::New);
        let tag = format!("full {full}");
        assert!(new.lin.iter().all(|p| p.iter().all(|c| c.is_finite())), "{tag}: a final colour is not finite");
        assert!(new.surface == old.surface, "{tag}: the pick surface changed");
        let (mut wide, mut narrow) = (0, 0);
        let mut changed_wide = Vec::new();
        for p in 0..new.surface.len() {
            let k = old.surface[p];
            if kind(k) != 1 {
                continue;
            }
            let depth = f32::from_bits(k[2]);
            let px = size.1 as f32 / (4.0 * 2.0 * depth * (fov.to_radians() * 0.5).tan());
            if px >= 1.02 {
                wide += 1;
                if old.rgba[4 * p..4 * p + 3] != new.rgba[4 * p..4 * p + 3] {
                    changed_wide.push((p as u32 % size.0, p as u32 / size.0, px));
                }
            } else if px < 0.98 {
                narrow += 1;
            }
        }
        assert!(wide >= 200 && narrow >= 200, "{tag}: the view does not span the sizes: {wide} wide, {narrow} under 0.98 px");
        assert!(changed_wide.is_empty(), "{tag}: {} pixels whose texel spans >= 1.02 px changed, e.g. {:?}", changed_wide.len(), &changed_wide[..changed_wide.len().min(6)]);
        let c = new.counts;
        match full {
            f if f == 0.0 => {
                assert_eq!((c.one_light_pixels, c.one_light_blend), (0, 0), "{tag}: {c:?}");
                assert!(new.rgba == old.rgba, "{tag}: one light nowhere, yet the picture is not the old one");
            }
            f if f < 1.0 => assert!(c.one_light_pixels > 0 && c.one_light_blend > 0, "{tag}: {c:?}"),
            _ => assert!(c.one_light_pixels > 0 && c.one_light_blend <= 3, "{tag}: {c:?}"),
        }
        rig.no_errors();
        pictures.push((full, new));
    }
    let (_, one) = &pictures[2];
    let (_, above) = &pictures[3];
    assert!(one.rgba == above.rgba, "full 1.5 draws other than full 1");
}

/// The configured switch: a renderer configured with `shade_cap_texels` 3 draws the pinned
/// old rule's picture and surface, and one with 0 the exact rule's, at a close, a blend and
/// a far view of `busy_scene` (the config path itself turns the rule off, not a test pin).
#[test]
fn the_config_switch_gives_the_old_rule_and_no_cap_exactly() {
    let size = (96u32, 64u32);
    for (texels, against) in [(3u32, Rule::Old), (0, Rule::Exact)] {
        let p = VoxelParams { shade_cap_texels: texels, ..one_light_params(0.8) };
        let Some(mut rig) = open_rig(p.clone(), &VoxelTextures::empty(p.s, p.rise)) else { return };
        rig.load(&busy_scene());
        let mut core = rig.core();
        core.set_counting(&rig.gpu, true);
        for texel_px in [2.0f32, 0.9, 0.5] {
            let view = parallel([20.0, 3.0, 12.0], 30.0, 45.0, size.1 as f32 / (4.0 * texel_px), size, [0.0; 2]);
            let look = look(4, SunPath::March);
            let pinned = draw(&rig, &mut core, &view, look, size, against);
            let configured = draw(&rig, &mut core, &view, look, size, Rule::New);
            let tag = format!("shade_cap_texels {texels}, {texel_px} px a texel");
            assert_eq!((configured.counts.one_light_pixels, configured.counts.one_light_blend), (0, 0), "{tag}: one light with the rule off");
            assert!(configured.rgba == pinned.rgba, "{tag}: {} pixels differ from {against:?}", differing_px(&configured, &pinned));
            assert!(configured.surface == pinned.surface, "{tag}: the surface differs");
        }
        rig.no_errors();
    }
}

/// The counts the rule decides, frame by frame (main texels, listed pixels, pixels under one
/// light, blend pixels): deterministic for a frame, unlike counts of reuse between threads.
fn rule_counts(c: &WorkCounts) -> [u32; 4] {
    [c.main, c.listed, c.one_light_pixels, c.one_light_blend]
}

fn differing_px(a: &Pic, b: &Pic) -> usize {
    (0..a.surface.len()).filter(|&p| a.rgba[4 * p..4 * p + 4] != b.rgba[4 * p..4 * p + 4]).count()
}

/// Nothing carries from one frame into the next: under the new rule, a close view (2 px a
/// texel), a blend view (0.9 px) and a far view (0.5 px) of `busy_scene` each draw the same
/// picture, surface and work counts whichever of them (or the old rule's frame) came before.
/// Rejects marks, a stash or a list left from a frame of another zoom: a close frame after a
/// far one taking its pixels for one light, or listing pixels for the blend.
#[test]
fn a_frame_owes_nothing_to_the_frame_before_it() {
    let p = one_light_params(0.8);
    let Some(mut rig) = open_rig(p.clone(), &VoxelTextures::empty(p.s, p.rise)) else { return };
    rig.load(&busy_scene());
    let mut core = rig.core();
    core.set_counting(&rig.gpu, true);
    let size = (96u32, 64u32);
    let look = look(4, SunPath::March);
    let views: Vec<(&str, CoreView)> = [("close", 2.0f32), ("blend", 0.9), ("far", 0.5)]
        .into_iter()
        .map(|(what, texel_px)| (what, parallel([20.0, 3.0, 12.0], 30.0, 45.0, size.1 as f32 / (4.0 * texel_px), size, [0.0; 2])))
        .collect();
    // Each view after itself: the reference.
    let reference: Vec<Pic> = views
        .iter()
        .map(|(_, v)| {
            draw(&rig, &mut core, v, look, size, Rule::New);
            draw(&rig, &mut core, v, look, size, Rule::New)
        })
        .collect();
    let mut problems = Vec::new();
    for (i, (what, v)) in views.iter().enumerate() {
        for (j, (prev, pv)) in views.iter().enumerate() {
            for prev_rule in [Rule::New, Rule::Old] {
                if i == j && prev_rule == Rule::New {
                    continue;
                }
                draw(&rig, &mut core, pv, look, size, prev_rule);
                let after = draw(&rig, &mut core, v, look, size, Rule::New);
                let r = &reference[i];
                if after.rgba != r.rgba || after.surface != r.surface || rule_counts(&after.counts) != rule_counts(&r.counts) {
                    save_pair(&format!("carried-{what}-after-{prev}-{prev_rule:?}"), ("alone", r), ("after", &after));
                    problems.push(format!("{what} after {prev} ({prev_rule:?}): {} pixels, surface same {}, counts {:?} against {:?}",
                        differing_px(&after, r), after.surface == r.surface, rule_counts(&after.counts), rule_counts(&r.counts)));
                }
            }
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
    rig.no_errors();
}

/// From almost level with a wall, its thin top strip catches the sun while its
/// near side faces away. Count the samples on those two planes independently.
#[test]
fn a_grazing_sunlit_top_keeps_its_light_beside_a_majority_unlit_side() {
    let mut p = one_light_params(0.8);
    p.effects.ao = false;
    let Some(mut rig) = open_rig(p.clone(), &VoxelTextures::empty(p.s, p.rise)) else { return };
    rig.load(&wall_scene());
    let size = (35, 27);
    let mut core = rig.core();
    core.set_counting(&rig.gpu, true);
    for samples in [4, 8] {
        let mut look = look(samples, SunPath::March);
        look.edges = EdgeRules::Off;
        let mut one_sample_tops = 0;
        for eighth in 0..8 {
            // 0.8 px/texel in the image plane. Seen at 8 degrees, a whole
            // top face is only 4 * 0.8 * sin(8 degrees) = 0.445 px high.
            let view = parallel([20.03125, 5.0, 13.0], 180.0, 8.0, size.1 as f32 / 3.2,
                size, [0.03125, eighth as f32 / 8.0]);
            let old = draw(&rig, &mut core, &view, look, size, Rule::Exact);
            let new = draw(&rig, &mut core, &view, look, size, Rule::New);
            assert!(old.surface == new.surface);
            assert!(new.counts.one_light_pixels > 0);
            for y in 0..size.1 {
                for x in 0..size.0 {
                    let mut top = 0;
                    let mut side = 0;
                    let mut cell = None;
                    for pos in sample_positions(samples) {
                        let (o, d) = view.rays.at([x as f32 + pos[0] as f32, y as f32 + pos[1] as f32]);
                        let t_top = (5.0 - o[1]) / d[1];
                        let t_side = (13.0 - o[2]) / d[2];
                        let z = o[2] + t_top * d[2];
                        let height = o[1] + t_side * d[1];
                        let t = if (12.001..12.999).contains(&z) {
                            top += 1;
                            t_top
                        } else if (4.001..4.999).contains(&height) {
                            side += 1;
                            t_side
                        } else { break };
                        let cx = (o[0] + t * d[0]).floor() as i32;
                        if *cell.get_or_insert(cx) != cx { top = 0; break; }
                    }
                    if top != 1 || top + side != samples { continue; }
                    one_sample_tops += 1;
                    let i = (y * size.0 + x) as usize;
                    // Every top texel here sees the sun, and every side texel has
                    // zero direct incidence. The selected light therefore gives
                    // exactly the old per-texel mixture, up to half-float storage.
                    let err = max_abs_rgb(new.lin[i], std::array::from_fn(|c| f64::from(old.lin[i][c])));
                    assert!(err <= 0.002, "{samples}x ({x},{y}), 1 sunlit sample beside {side} unlit: linear error {err}");
                }
            }
        }
        assert!(one_sample_tops > 0, "{samples}x: no 1-sample top beside a majority side");
    }
    rig.no_errors();
}

/// A half-flooded uniformly lit floor at a blend zoom. Water changes the
/// picture across the shoreline, while both ways of lighting the floor agree.
#[test]
fn blending_keeps_the_wet_floor_and_the_waterline() {
    let p = one_light_params(0.8);
    let Some(mut rig) = open_rig(p.clone(), &speck_atlas(&p)) else { return };
    let mut scene = Scene::empty().floor();
    for x in 0..W {
        for z in 0..12 {
            scene.cells[idx(x, 2, z)] = VoxelTexel([0, 180, 0, 0]);
        }
    }
    rig.load(&scene);
    let mut core = rig.core();
    core.set_counting(&rig.gpu, true);
    let size = (39, 31);
    let view = down([20.03125, 2.0, 12.046875], 0.9, size, [0.1875, 0.3125]);
    for samples in [1, 4, 8] {
        let dry = look(samples, SunPath::March);
        let wet = CoreLook { water: true, ..dry };
        let no_water = draw(&rig, &mut core, &view, dry, size, Rule::Exact);
        let exact = draw(&rig, &mut core, &view, wet, size, Rule::Exact);
        let new = draw(&rig, &mut core, &view, wet, size, Rule::New);
        let covered = differing_px(&no_water, &exact);
        assert!(covered > 0 && covered < new.surface.len(), "fixture must show wet and dry terrain");
        assert!(new.surface == exact.surface);
        if samples > 1 { assert!(new.counts.one_light_blend > 0); }
        // Stashed radiance is half precision; allow one output quantization step.
        let errors = new.rgba.iter().zip(&exact.rgba).filter(|(a,b)| a.abs_diff(**b) > 1).count();
        if errors != 0 { save_pair(&format!("shore-{samples}"), ("exact", &exact), ("face", &new)); }
        assert_eq!(errors, 0, "{samples}x shoreline channels differing by more than one code");
    }
    rig.no_errors();
}

/// A first draw after reattachment must equal the same draw on unused targets.
#[test]
fn resizing_and_replacing_the_ground_keeps_only_current_exchange_inputs() {
    let p = one_light_params(0.8);
    let Some(mut rig) = open_rig(p.clone(), &speck_atlas(&p)) else { return };
    rig.load(&Scene::empty().floor());
    let mut core = rig.core();
    core.set_counting(&rig.gpu, true);
    for samples in [1, 4, 8] {
        for (size, scene, px) in [
            ((61, 43), busy_scene(), 0.5),
            ((35, 27), wall_scene(), 0.72),
            ((35, 27), busy_scene(), 0.5),
            ((61, 43), Scene::empty().floor(), 1.25),
            ((61, 43), wall_scene(), 0.5),
        ] {
            rig.load(&scene);
            core.rebuild_bricks(&rig.gpu).unwrap();
            let look = look(samples, SunPath::March);
            let view = down([20.03125, 2.0, 14.046875], px, size, [0.0; 2]);
            let first = draw(&rig, &mut core, &view, look, size, Rule::New);
            let mut unused = rig.core();
            unused.set_counting(&rig.gpu, true);
            let fresh = draw(&rig, &mut unused, &view, look, size, Rule::New);
            let old = draw(&rig, &mut unused, &view, look, size, Rule::Old);
            assert!(first.surface == old.surface && first.surface == fresh.surface);
            if first.rgba != fresh.rgba || first.lin != fresh.lin {
                save_pair(&format!("resize-{samples}-{}x{}-{px}", size.0, size.1), ("reused", &first), ("fresh", &fresh));
                panic!("{samples}x {size:?}, {px} px: {} changed pixels", differing_px(&first, &fresh));
            }
            assert_eq!(first.counts.one_light_blend, 0);
            assert_eq!(first.counts.one_light_mixed, fresh.counts.one_light_mixed);
            if samples > 1 && px < 0.8 {
                assert!(first.counts.one_light_mixed > 0, "shadow exchange was not exercised");
            }
            if samples == 1 || px >= 1.0 { assert!(old.rgba == first.rgba); }
        }
    }
    rig.no_errors();
}

// --- the hardware sun -------------------------------------------------------------------------

/// The same coverage, translation and full-screen cases with the sun traced in hardware
/// (`SunPath::Hardware` with its pipelines handed in), where the device has ray queries:
/// the one light's own pass and its blend must work on the hardware sun's pipelines too.
#[cfg(feature = "rtx")]
mod hardware {
    use super::*;
    use crate::wgpu_backend::allow_ray_queries;
    use crate::wgpu_backend::mesh_core::rtx::RtxPipelines;

    fn hw_rig(p: VoxelParams, atlas: &VoxelTextures) -> Option<Rig> {
        allow_ray_queries(true);
        let opened = Gpu::open();
        allow_ray_queries(false);
        let gpu = match opened {
            Ok(gpu) => gpu,
            Err(e) => {
                eprintln!("skipped: no GPU device ({e})");
                return None;
            }
        };
        if !gpu.ray_queries() {
            eprintln!("skipped: the device has no ray queries");
            return None;
        }
        Some(open_rig_on(gpu, p, atlas))
    }

    /// `rig.core()` with the hardware sun handed in.
    fn hw_core(rig: &Rig) -> RenderCore {
        let mut core = rig.core();
        let pipes = RtxPipelines::build(&rig.gpu, core.mesh_pipelines()).expect("hardware sun pipelines");
        core.set_hardware_sun(&rig.gpu, pipes).expect("hand in the hardware sun");
        core
    }

    #[test]
    fn hardware_sun_one_light_keeps_coverage_translation_and_the_full_list() {
        let p = one_light_params(0.8);
        let Some(mut rig) = hw_rig(p.clone(), &speck_atlas(&p)) else { return };
        speck_coverage_case(&mut rig, SunPath::Hardware, &[4, 8], &hw_core);
        let Some(mut rig) = hw_rig(p.clone(), &VoxelTextures::empty(p.s, p.rise)) else { return };
        translation_case(&mut rig, SunPath::Hardware, &hw_core, 0.8);
        translation_case(&mut rig, SunPath::Hardware, &hw_core, 0.5);
        let p = one_light_params(0.6);
        let Some(mut rig) = hw_rig(p.clone(), &VoxelTextures::empty(p.s, p.rise)) else { return };
        full_screen_blend_case(&mut rig, SunPath::Hardware, &hw_core);
    }
}

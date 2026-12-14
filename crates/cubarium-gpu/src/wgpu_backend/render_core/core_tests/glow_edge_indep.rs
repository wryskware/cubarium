//! GLOW-EDGE-TESTS (independent pass, 2026-12-13) over GLOW-EDGE's two fixes.
//!
//! Fix 1, the dark band beside glowing parts (Wrysk: "dark outlines around the glowing
//! section"): a glowing texel is its lit surface plus its glow, never darker than the same
//! texel with its emission off; what it sends the bloom (`surface.w`, RC_EMIT) is its glow
//! alone; a wholly lit emitter still draws where its texture has a hole. Paths here: the
//! coarse glyphs (`rcore.wgsl` `rcGlyphFace`, on the ray and on the mesh primary), animals'
//! figures (`rcore_figure.wgsl`) and fine models (`rcore_fine.wgsl`); the grown fine plants
//! (`rcore_plant_fine.wgsl`) are in `plant_visibility/glow_edge_plant_indep.rs`.
//!
//! Fix 2, the glow's flicker under Smooth: the bloom's emission source (the sky pass's
//! `outBloom`, read back here) settles on a still camera under the own resolve and FSR,
//! where the frame's jittered sample (the old source, read from the surface each frame as a
//! control) keeps moving; its alpha (one less the pixel's emitter share) is partial at an
//! emitter's edge; a cut or a reset leaves no ghost glow; without a resolve (four samples,
//! the plain upscale) the bloom takes the surface's sample and keeps its own crisp test.
//!
//! Oracles: the same frame with the emission off (the style without an emissive colour), sRGB
//! worked on the CPU, the surface word's documented encoding, twin cores through the same
//! frames, and the jittered surface itself. Never recorded pictures; explicit settings
//! ([`TAA`]) and explicit colours. A child of `core_tests` (its 40 x 24 x 24 rig, 96 x 64
//! picture); GPU tests skip without an adapter.
#![forbid(unsafe_code)]

use super::*;
use crate::figures::{CLASS_NONE, FigureFrame, FigureInstance, FigureTile, FigureVoxel, PaletteEntry};
use crate::fine::{Colour, Fill, Grid, Model, ModelSpec};
use crate::voxel::{ROLE_LEAF, TexFace};
use crate::weather::LightModel;
use crate::wgpu_backend::render_core::temporal::{FsrSettings, Settings};
use crate::wgpu_backend::render_core::{FineInstance, FinePlace, FineScene, Primary};

// --- small helpers ------------------------------------------------------------------------------

fn srgb8(c: f32) -> u8 {
    let c = c.clamp(0.0, 1.0);
    let s = if c <= 0.003_130_8 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 };
    (s * 255.0).round() as u8
}

fn linear(b: u8) -> f32 {
    let s = f32::from(b) / 255.0;
    if s <= 0.040_45 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }
}

fn half(bits: u16) -> f32 {
    let (exp, man) = (i32::from((bits >> 10) & 0x1F), f32::from(bits & 0x3FF));
    let v = match exp {
        0 => man * 2f32.powi(-24),
        31 => if man == 0.0 { f32::INFINITY } else { f32::NAN },
        e => (1.0 + man / 1024.0) * 2f32.powi(e - 15),
    };
    if bits & 0x8000 != 0 { -v } else { v }
}

/// The emitter light a dry surface word carries (its low three bytes, sRGB), linear.
fn light(w: u32) -> [f32; 3] {
    [0, 1, 2].map(|c| linear(((w >> (8 * c)) & 0xFF) as u8))
}

fn rgb(rgba: &[u8], p: usize) -> [u8; 3] {
    [rgba[4 * p], rgba[4 * p + 1], rgba[4 * p + 2]]
}

/// The bloom's emission source the last frame's sky pass wrote (`outBloom`), rgba a pixel.
fn bloom_source(gpu: &Gpu, core: &RenderCore) -> Vec<[f32; 4]> {
    let src = &core.sky.targets.as_ref().expect("the sky pass's targets").bloom_src.texture;
    read_raw(gpu, src, 8).chunks_exact(8).map(|t| std::array::from_fn(|c| half(u16::from_le_bytes([t[2 * c], t[2 * c + 1]])))).collect()
}

/// Pixel `p` and its 8 neighbours all satisfy `f` (pixels off the picture fail).
fn inside(p: usize, f: impl Fn(usize) -> bool) -> bool {
    let (w, h) = (PIC.0 as i64, PIC.1 as i64);
    let (x, y) = ((p as i64) % w, (p as i64) / w);
    (-1..=1).all(|j| (-1..=1).all(|i| {
        let (u, v) = (x + i, y + j);
        u >= 0 && v >= 0 && u < w && v < h && f((v * w + u) as usize)
    }))
}

/// Within `r` pixels (chessboard) of a pixel satisfying `f`.
fn near(p: usize, r: i64, f: impl Fn(usize) -> bool) -> bool {
    let (w, h) = (PIC.0 as i64, PIC.1 as i64);
    let (x, y) = ((p as i64) % w, (p as i64) / w);
    (-r..=r).any(|j| (-r..=r).any(|i| {
        let (u, v) = (x + i, y + j);
        u >= 0 && v >= 0 && u < w && v < h && f((v * w + u) as usize)
    }))
}

fn luma(c: [u8; 3]) -> f32 {
    0.2126 * f32::from(c[0]) + 0.7152 * f32::from(c[1]) + 0.0722 * f32::from(c[2])
}

/// The rig with the bloom at strength 1 and the light model `model`. `Lean` has no exposure
/// or tone step, so a sum in linear light can be read off the picture exactly.
fn glow_rig(model: LightModel) -> Option<Rig> {
    let mut p = params();
    p.bloom = 1.0;
    p.real.model = model;
    // The glow volume (the emitters' light on their neighbours) stays off: the oracles
    // compare a texel with and without its own emission.
    p.effects.glow = false;
    rig_with_params(p)
}

/// The floor and a 3 x 3 x 3 block of stamped cells (style 1) on it.
fn block() -> Scene {
    let mut s = Scene::empty().floor();
    for x in 18..21 {
        for y in 2..5 {
            for z in 10..13 {
                s.part(x, y, z, PART_TRUNK);
            }
        }
    }
    s
}

/// Stage `scene` with style 1 `style`, as the core rig's `load_style` does but naming the
/// style table's version (`styles_key`, the stage's key): the table goes up only when its key
/// changes, and `load_style` leaves it 0, so a second style staged through it never reached
/// the card (the first run of these tests: the "glowing" block drew the lit style's table).
/// One more walk frame, so the table every later core frame reads is surely this one.
fn restyle(rig: &mut Rig, scene: &Scene, style: VoxelStyle) {
    rig.key += 1;
    let key = rig.key;
    let p = rig.r.params();
    let ok = rig.r.stage([key; SLOW_PLANES], |st| {
        st.owed.mark_full();
        write_upload(&scene.cells, p.width, p.height, p.depth, st.owed, st.voxels, st.carried);
        st.roof.fill(0);
        st.glyphs.fill(0);
        st.sky.copy_from_slice(&scene.sky);
        st.canopy.fill(0);
        st.glow.fill(0);
        st.styles[1] = style;
        *st.styles_key = key;
    });
    assert!(ok, "no staging slot free");
    rig.r.force_look_for_test(crate::weather::noon(&p));
    rig.target.draw(&rig.gpu, &mut rig.r, ()).expect("walk frame");
    rig.target.draw(&rig.gpu, &mut rig.r, ()).expect("walk frame");
}

fn lit_style(pigment: [f32; 3]) -> VoxelStyle {
    VoxelStyle::new(pigment, pigment, pigment)
}

fn glowing(pigment: [f32; 3], emit: [f32; 3]) -> VoxelStyle {
    lit_style(pigment).with_emit(Some(emit)).emit_whole(true)
}

/// Steep and close over the block: no sky in the picture (so the sky's own glow never
/// enters the bloom), the block's top and sides in view. Worked on paper: 80 degrees down from
/// 8 voxels, a 60-degree tall 3:2 picture, the corner rays meet the floor's top (y 2) at most
/// 10.6 voxels from the focus, inside the world's 11.5 either side in z (x is a ring). (The
/// first run's 70 degrees from 12 reached 17.8, past the world's edge: 65 sky pixels.)
fn steep() -> CoreView {
    CoreCamera::perspective([19.5, 3.0, 11.5], 20.0, 80.0, 60.0, 8.0).view(PIC)
}

fn still_look(primary: Primary) -> CoreLook {
    CoreLook { primary, aa: Antialias::None, haze: false, life: false, water: false, ..CoreLook::default() }
}

/// A fresh core over `scene` (meshes synced for the mesh primary), the sky passes as `sky`.
fn fresh(rig: &Rig, scene: &Scene, sky: Option<bool>) -> RenderCore {
    let mut core = match sky {
        None => rig.core(),
        Some(bloom) => {
            let mut core = RenderCore::new(&rig.gpu, &rig.r).expect("render core");
            core.set_sky(SkyLook { on: true, weather: false, bloom, haze: HazeRule::WorldZ, ..SkyLook::default() });
            core.set_presentation_seconds(Some(0.0));
            core
        }
    };
    core.sync_meshes(&rig.gpu, &rig.r, &scene.cells).expect("sync meshes");
    core
}

/// Compare an emitting shot with the same frame with the emission off, at the pixels `glow`
/// names (they must be the same surface in both). Never darker in any channel (one level of
/// slack: the two pictures' own 8-bit rounding); with `exact`, at pixels whose 3 x 3 block is
/// all glowing, `drawn = srgb(lit + added)` within 2 levels (the lit byte's half-step rounding
/// carried through, the result's own rounding, half-float intermediates), where `added` is
/// the light the emitter adds. Returns (glowing pixels, exactly checked pixels, failures).
fn added_light(on: &Shot, off: &Shot, glow: &dyn Fn(usize) -> bool, added: &dyn Fn(usize) -> [f32; 3], exact: bool)
    -> (usize, usize, Vec<String>) {
    let (mut n, mut checked, mut wrong) = (0, 0, Vec::new());
    for p in 0..on.surface.len() {
        if !glow(p) {
            continue;
        }
        n += 1;
        let (a, b) = (rgb(&on.rgba, p), rgb(&off.rgba, p));
        if (0..3).any(|c| u16::from(a[c]) + 1 < u16::from(b[c])) {
            wrong.push(format!("pixel {p}: emitting {a:?} is darker than emission off {b:?}"));
            continue;
        }
        if exact && inside(p, glow) {
            checked += 1;
            let e = added(p);
            let want: [u8; 3] = std::array::from_fn(|c| srgb8(linear(b[c]) + e[c]));
            if (0..3).any(|c| a[c].abs_diff(want[c]) > 2) {
                wrong.push(format!("pixel {p}: drawn {a:?}, lit {b:?} plus glow {e:?} is {want:?}"));
            }
        }
    }
    (n, checked, wrong)
}

// --- fix 1: the coarse glyphs (rcGlyphFace) -------------------------------------------------

/// **A coarse emitter is its lit surface plus its glow, in sun and in shade, on both
/// primaries.** The block drawn with a pigment and no emission, then the same pigment glowing
/// whole; two views from opposite sides, so faces turned to the sun and from it are both in
/// the picture (checked: the dimmest emitter face is at most 0.6 of the brightest, emission
/// off, under the real light's N·L).
/// - `Lean` light (no tone step), a warm glow: every emitter pixel is `srgb(lit + E)` and
///   no channel is darker than lit; its `surface.w` is `E` alone (the bloom's source is the
///   glow, not lit + glow).
/// - `Real` light (exposure and tone curve), grey pigment and glow: never darker in any
///   channel. Rejects the glow drawn alone (the old rule: darker than a sunlit pigment), a
///   glow scaled by `1 - on`, lit + glow sent to the bloom, and emission that spills onto
///   other pixels (every non-emitter pixel is the same bytes in both shots).
#[test]
fn glow_edge_indep_a_coarse_emitter_is_its_lit_surface_plus_its_glow_in_sun_and_shade() {
    const P: [f32; 3] = [0.30, 0.25, 0.20];
    const E: [f32; 3] = [0.30, 0.15, 0.05];
    const GREY: [f32; 3] = [0.25; 3];
    const E_GREY: [f32; 3] = [0.20; 3];
    let scene = block();
    let views = [
        ("yaw 20", CoreCamera::perspective([19.5, 3.0, 11.5], 20.0, 35.0, 60.0, 14.0).view(PIC)),
        ("yaw 200", CoreCamera::perspective([19.5, 3.0, 11.5], 200.0, 35.0, 60.0, 14.0).view(PIC)),
    ];
    for (model, pigment, emit) in [(LightModel::Lean, P, E), (LightModel::Real, GREY, E_GREY)] {
        let Some(mut rig) = glow_rig(model) else { return };
        let exact = model == LightModel::Lean;
        let (mut lumas, mut total) = (Vec::new(), 0usize);
        for primary in [Primary::Ray, Primary::Mesh { samples: 1 }] {
            for (name, view) in &views {
                let what = format!("{model:?}, {primary:?}, {name}");
                let look = still_look(primary);
                restyle(&mut rig, &scene, lit_style(pigment));
                let off = rig.shot(&mut fresh(&rig, &scene, None), view, look);
                restyle(&mut rig, &scene, glowing(pigment, emit));
                let on = rig.shot(&mut fresh(&rig, &scene, None), view, look);
                rig.no_errors();
                let moved = (0..on.surface.len()).filter(|&p| on.surface[p][..3] != off.surface[p][..3]).count();
                assert_eq!(moved, 0, "{what}: the emission moved {moved} pixels' surface");
                let glow = |p: usize| kind(on.surface[p]) == 2;
                let sending = |s: &Shot| s.surface.iter().filter(|w| w[3] & 0xFF_FFFF != 0).count();
                eprintln!("{what}: pixels whose word carries emitter light: {} emitting, {} emission off", sending(&on), sending(&off));
                assert!(sending(&on) >= 60, "{what}: control: the emitting shot carries emitter light on only {} pixels", sending(&on));
                assert_eq!(sending(&off), 0, "{what}: control: the emission-off shot carries emitter light");
                let spilt = (0..on.surface.len()).filter(|&p| !glow(p) && rgb(&on.rgba, p) != rgb(&off.rgba, p)).count();
                assert_eq!(spilt, 0, "{what}: the emission changed {spilt} pixels that are not emitters");
                let (n, checked, wrong) = added_light(&on, &off, &glow, &|_| emit, exact);
                assert!(n >= 60, "{what}: fixture: the block shows {n} emitter pixels");
                assert!(wrong.is_empty(), "{what}: {} of {n} emitter pixels wrong, e.g. {:?}", wrong.len(), &wrong[..wrong.len().min(6)]);
                if exact {
                    assert!(checked >= 20, "{what}: only {checked} inner emitter pixels checked exactly");
                    let want = emit.map(srgb8);
                    let bad: Vec<_> = (0..on.surface.len())
                        .filter(|&p| glow(p) && (0..3).any(|c| (((on.surface[p][3] >> (8 * c)) & 0xFF) as u8).abs_diff(want[c]) > 2))
                        .map(|p| (p, on.surface[p][3]))
                        .collect();
                    assert!(bad.is_empty(), "{what}: {} emitter pixels send the bloom other than the glow {want:?} alone, e.g. {:x?}", bad.len(), &bad[..bad.len().min(6)]);
                    let none = (0..off.surface.len()).filter(|&p| off.surface[p][3] & 0xFF_FFFF != 0).count();
                    assert_eq!(none, 0, "{what}: emission off, {none} pixels still send the bloom light");
                } else {
                    lumas.extend((0..off.surface.len()).filter(|&p| glow(p)).map(|p| luma(rgb(&off.rgba, p))));
                }
                total += n;
                eprintln!("{what}: {n} emitter pixels, {checked} checked exactly");
            }
        }
        if !exact {
            let (lo, hi) = lumas.iter().fold((f32::MAX, 0f32), |(lo, hi), &l| (lo.min(l), hi.max(l)));
            eprintln!("{model:?}: emission-off luma of the emitter faces {lo:.1}..{hi:.1} over {total} pixels");
            assert!(lo <= 0.6 * hi, "fixture: no emitter face is in shade (lit luma {lo:.1}..{hi:.1})");
        }
    }
}

/// **A wholly lit emitter draws where its texture has a hole, in its pigment.** The block
/// painted with a leaf role and named face slots that are all hole (`add_slot` leaves them
/// zero). Not emitting, it draws nothing: the walk goes on to the floor (no stamped pixel),
/// though a control with no face slots shows the block. Glowing whole (`on` 1), every pixel
/// the control shows is an emitter again, drawn its lit pigment (the control's colour) plus
/// the glow, sending the glow alone. Rejects the emitter lost to its holes, holes made
/// opaque for a non-emitter, and a hole drawn in the hole's (zero) texel colour.
#[test]
fn glow_edge_indep_a_whole_emitter_draws_through_its_texture_holes_in_its_pigment() {
    const P: [f32; 3] = [0.30, 0.25, 0.20];
    const E: [f32; 3] = [0.30, 0.15, 0.05];
    let mut p = params();
    p.real.model = LightModel::Lean;
    let gpu = match Gpu::open() {
        Ok(gpu) => gpu,
        Err(e) => {
            eprintln!("skipped: no GPU device ({e})");
            return;
        }
    };
    let mut tex = VoxelTextures::empty(p.s, p.rise);
    let side = tex.add_slot("glow-edge-tests/hole-side", TexFace::Side) as u16;
    let top = tex.add_slot("glow-edge-tests/hole-top", TexFace::Top) as u16;
    let r = VoxelRenderer::new(&gpu, p.clone(), &tex).expect("renderer");
    let target = Headless::new(&gpu, &r).expect("headless target");
    let mut rig = Rig { gpu, r, target, key: 0 };
    let scene = block();
    let leaf = lit_style(P).with_role(ROLE_LEAF);
    let holed = leaf.with_faces([Some(side), Some(top)]);
    let view = CoreCamera::perspective([19.5, 3.0, 11.5], 20.0, 35.0, 60.0, 14.0).view(PIC);
    for primary in [Primary::Ray, Primary::Mesh { samples: 1 }] {
        let look = still_look(primary);
        let mut shoot = |style: VoxelStyle| {
            restyle(&mut rig, &scene, style);
            let shot = rig.shot(&mut fresh(&rig, &scene, None), &view, look);
            rig.no_errors();
            shot
        };
        let control = shoot(leaf);
        let holes = shoot(holed);
        let lit_holes = shoot(holed.with_emit(Some(E)).emit_whole(true));
        let shows = |s: &Shot| (0..s.surface.len()).filter(|&q| kind(s.surface[q]) == 2).count();
        let what = format!("{primary:?}");
        assert!(shows(&control) >= 60, "{what}: fixture: the control shows the block on {} pixels", shows(&control));
        let sending = |s: &Shot| s.surface.iter().filter(|w| w[3] & 0xFF_FFFF != 0).count();
        assert_eq!(sending(&control), 0, "{what}: control: the block not emitting sends the bloom light");
        assert_eq!(shows(&holes), 0, "{what}: a non-emitter all hole still draws {} block pixels", shows(&holes));
        let lost: Vec<usize> = (0..control.surface.len())
            .filter(|&q| kind(control.surface[q]) == 2 && kind(lit_holes.surface[q]) != 2)
            .collect();
        assert!(lost.is_empty(), "{what}: the glowing block is lost to its holes at {} of {} pixels, e.g. {:?}",
            lost.len(), shows(&control), &lost[..lost.len().min(6)]);
        let glow = |q: usize| kind(control.surface[q]) == 2 && kind(lit_holes.surface[q]) == 2;
        let (n, checked, wrong) = added_light(&lit_holes, &control, &glow, &|_| E, true);
        assert!(wrong.is_empty(), "{what}: {} of {n} holed emitter pixels are not pigment + glow, e.g. {:?}", wrong.len(), &wrong[..wrong.len().min(6)]);
        assert!(checked >= 20, "{what}: only {checked} inner pixels checked");
        let bad = (0..lit_holes.surface.len())
            .filter(|&q| glow(q) && (0..3).any(|c| (((lit_holes.surface[q][3] >> (8 * c)) & 0xFF) as u8).abs_diff(srgb8(E[c])) > 2))
            .count();
        assert_eq!(bad, 0, "{what}: {bad} of {n} holed emitter pixels send the bloom other than the glow");
        eprintln!("{what}: {n} holed emitter pixels, {checked} checked exactly");
    }
}

// --- fix 1: the bloom's source is the glow alone ---------------------------------------------

/// **The bloom takes the glow alone.** Steep over the block (no sky in view), the bloom at
/// strength 1, `Lean` light. A lit block that does not emit adds nothing: bloom on draws
/// bloom off's bytes everywhere. A glowing block over a black pigment (whose lit surface + glow
/// is the glow alone: what the emitter drew before fix 1) and the same glow over a bright
/// pigment send the same halo: every pixel that is not an emitter is the same bytes (within
/// one level) under the bloom, while the halo itself lights the floor round the block.
/// Rejects lit + glow sent to the bloom (the bright pigment's halo is stronger) and a lit
/// surface blooming.
#[test]
fn glow_edge_indep_the_bloom_takes_the_glow_alone_and_a_lit_surface_adds_nothing() {
    const P: [f32; 3] = [0.6, 0.55, 0.5];
    const E: [f32; 3] = [0.8, 0.4, 0.1];
    let Some(mut rig) = glow_rig(LightModel::Lean) else { return };
    let scene = block();
    let view = steep();
    let look = still_look(Primary::Ray);
    let mut draw = |style: VoxelStyle, bloom: bool| {
        restyle(&mut rig, &scene, style);
        let mut core = fresh(&rig, &scene, Some(bloom));
        let shot = rig.shot(&mut core, &view, look);
        rig.no_errors();
        shot
    };
    let lit_plain = draw(lit_style(P), false);
    let lit_bloom = draw(lit_style(P), true);
    let sky = lit_plain.surface.iter().filter(|s| face(**s) == 7).count();
    assert_eq!(sky, 0, "fixture: the steep view shows {sky} sky pixels");
    let sending = lit_bloom.surface.iter().filter(|w| w[3] & 0xFF_FFFF != 0).count();
    assert_eq!(sending, 0, "control: the block not emitting sends the bloom light on {sending} pixels");
    let changed = (0..lit_plain.surface.len()).filter(|&q| rgb(&lit_plain.rgba, q) != rgb(&lit_bloom.rgba, q)).count();
    assert_eq!(changed, 0, "a lit block that does not emit: the bloom changed {changed} pixels");

    let black = draw(glowing([0.0; 3], E), true);
    let bright = draw(glowing(P, E), true);
    let black_plain = draw(glowing([0.0; 3], E), false);
    let emitter = |q: usize| black.surface[q][3] & 0xFF_FFFF != 0 || bright.surface[q][3] & 0xFF_FFFF != 0;
    let n = (0..black.surface.len()).filter(|&q| emitter(q)).count();
    assert!(n >= 60, "fixture: {n} emitter pixels");
    let haloed = (0..black.surface.len())
        .filter(|&q| !emitter(q) && (0..3).any(|c| black.rgba[4 * q + c] >= black_plain.rgba[4 * q + c] + 3))
        .count();
    assert!(haloed >= 20, "fixture: the glow's halo lights only {haloed} pixels round the block");
    let differ: Vec<(usize, [u8; 3], [u8; 3])> = (0..black.surface.len())
        .filter(|&q| !emitter(q) && (0..3).any(|c| black.rgba[4 * q + c].abs_diff(bright.rgba[4 * q + c]) > 1))
        .map(|q| (q, rgb(&black.rgba, q), rgb(&bright.rgba, q)))
        .collect();
    eprintln!("{n} emitter pixels, {haloed} haloed, {} differ between the pigments", differ.len());
    assert!(differ.is_empty(), "the halo depends on the emitter's pigment at {} pixels (black, bright): {:?}", differ.len(), &differ[..differ.len().min(6)]);
}

// --- fix 1: animals' figures and fine models --------------------------------------------------

/// One-voxel animal standing at `at`, palette `PaletteEntry { base, emit }`.
fn animal(at: [f32; 3], base: [f32; 3], emit: Option<[f32; 3]>) -> FigureFrame {
    let figure = FigureInstance {
        id: 1,
        a: FigureTile {
            first: 0,
            count: 1,
            pos: at,
            axes: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            centre: [0.0, 0.5, 0.0],
            radius: 1.0,
            pose: [0.0; 4],
            palette: 0,
            bones: None,
        },
        b: None,
        weight_b: 0.0,
        alpha: 1.0,
        highlight: 0.0,
    };
    FigureFrame { figures: vec![figure], palette: vec![PaletteEntry { base, emit }], ..Default::default() }
}

/// **A glowing animal is its lit body plus its glow.** A one-voxel animal on the floor, close
/// up from two sides, `Lean` light, drawn with its palette entry's emission off and on: every
/// animal pixel (kind 3) is the same surface in both, never darker glowing, and inside the
/// animal `srgb(lit + E)`; its `surface.w` is `E` alone. Rejects the old rule (the glow
/// alone, darker than the lit body), and lit + glow sent to the bloom.
#[test]
fn glow_edge_indep_a_glowing_animal_is_its_lit_body_plus_its_glow() {
    const P: [f32; 3] = [0.35, 0.3, 0.25];
    const E: [f32; 3] = [0.25, 0.12, 0.30];
    let Some(mut rig) = glow_rig(LightModel::Lean) else { return };
    assert!(rig.r.put_figure_models(0, &[FigureVoxel::new([0; 3], 0, CLASS_NONE, false, 63, 0)]));
    let scene = Scene::empty().floor();
    let at = [19.5, 2.0, 11.5];
    let look = CoreLook { life: true, ..still_look(Primary::Mesh { samples: 1 }) };
    for yaw in [30.0f32, 210.0] {
        let view = CoreCamera::perspective([19.5, 2.5, 11.5], yaw, 30.0, 60.0, 5.0).view(PIC);
        let mut shoot = |emit: Option<[f32; 3]>| {
            rig.r.set_figures(animal(at, P, emit));
            rig.load(&scene);
            rig.target.draw(&rig.gpu, &mut rig.r, ()).expect("walk frame");
            let shot = rig.shot(&mut fresh(&rig, &scene, None), &view, look);
            rig.no_errors();
            shot
        };
        let off = shoot(None);
        let on = shoot(Some(E));
        let body = |p: usize| kind(on.surface[p]) == 3 && kind(off.surface[p]) == 3;
        let mismatched = (0..on.surface.len()).filter(|&p| (kind(on.surface[p]) == 3) != (kind(off.surface[p]) == 3)).count();
        assert_eq!(mismatched, 0, "yaw {yaw}: the glow moved {mismatched} animal pixels");
        let (n, checked, wrong) = added_light(&on, &off, &body, &|_| E, true);
        assert!(n >= 60, "yaw {yaw}: fixture: the animal shows on {n} pixels");
        assert!(wrong.is_empty(), "yaw {yaw}: {} of {n} animal pixels wrong, e.g. {:?}", wrong.len(), &wrong[..wrong.len().min(6)]);
        assert!(checked >= 20, "yaw {yaw}: fixture: only {checked} inner animal pixels");
        let sending = |s: &Shot| s.surface.iter().filter(|w| w[3] & 0xFF_FFFF != 0).count();
        assert!(sending(&on) >= 60, "yaw {yaw}: control: the glowing animal's words carry emitter light on only {} pixels", sending(&on));
        assert_eq!(sending(&off), 0, "yaw {yaw}: control: the animal with its emission off sends the bloom light");
        // The figure pass writes a pixel's word from the mean of its samples
        // (`rcore_figure.wgsl` `figComposite`): an edge pixel half covered sends half the glow.
        // So the glow exactly inside the animal, and at its edge never more than the glow.
        let bad: Vec<(usize, [f32; 3])> = (0..on.surface.len())
            .filter(|&p| body(p) && {
                let l = light(on.surface[p][3]);
                if inside(p, body) { l.iter().zip(E).any(|(l, e)| (l - e).abs() > 0.01) } else { l.iter().zip(E).any(|(l, e)| *l > e + 0.01) }
            })
            .map(|p| (p, light(on.surface[p][3])))
            .collect();
        assert!(bad.is_empty(), "yaw {yaw}: {} of {n} animal pixels send the bloom other than the glow alone {E:?}, e.g. {:?}", bad.len(), &bad[..bad.len().min(6)]);
        eprintln!("yaw {yaw}: {n} animal pixels, {checked} checked exactly");
    }
}

/// **A glowing fine model is its lit face plus its glow.** A one-voxel fine model (a free
/// instance) on the floor, close up, `Lean` light: drawn with its palette colour's emission
/// off and on, and not at all (which pixels are the model's: those that differ from the
/// empty picture). On every model pixel the glowing picture is never darker, inside the model
/// `srgb(lit + E)`, and the surface word carries `E` alone. Rejects the old rule (the glow
/// alone) and lit + glow sent to the bloom.
#[test]
fn glow_edge_indep_a_glowing_fine_model_is_its_lit_face_plus_its_glow() {
    const P: [f32; 3] = [0.35, 0.3, 0.25];
    const E: [f32; 3] = [0.10, 0.30, 0.20];
    let Some(mut rig) = glow_rig(LightModel::Lean) else { return };
    let scene = Scene::empty().floor();
    rig.load(&scene);
    let cube = |emit: Option<[f32; 3]>| {
        Model::build(
            &ModelSpec { name: "glow-edge cube".into(), finest: 1.0, anchor: [0.0; 3], levels: 1, fill: Fill::Ball, rigged: false },
            Grid::from_cells([([0, 0, 0], 0, 0)]),
            vec![Colour { base: P, emit }],
        )
        .unwrap()
    };
    let at = FineInstance { key: 7, model: 0, place: FinePlace::Free { pos: [19.0, 2.0, 11.0], heading: 0.0 } };
    let view = CoreCamera::perspective([19.5, 2.5, 11.5], 30.0, 30.0, 60.0, 5.0).view(PIC);
    // Fine models are drawn by the life pass: with `life` off (the first run) none is drawn.
    let look = CoreLook { life: true, ..still_look(Primary::Ray) };
    let shoot = |model: Option<Model>| {
        let mut core = fresh(&rig, &scene, None);
        if let Some(m) = model {
            core.set_fine(&rig.gpu, &rig.r, Some(FineScene { models: vec![m], instances: vec![at.clone()], level: Some(0), ..Default::default() })).unwrap();
        }
        core.set_fine_clock(0.0);
        let shot = rig.shot(&mut core, &view, look);
        rig.no_errors();
        shot
    };
    let empty = shoot(None);
    let off = shoot(Some(cube(None)));
    let on = shoot(Some(cube(Some(E))));
    let model = |p: usize| rgb(&empty.rgba, p) != rgb(&off.rgba, p) && on.surface[p][3] & 0xFF_FFFF != 0;
    let shown = (0..empty.surface.len()).filter(|&p| rgb(&empty.rgba, p) != rgb(&off.rgba, p)).count();
    let (n, checked, wrong) = added_light(&on, &off, &model, &|_| E, true);
    let sending = |s: &Shot| s.surface.iter().filter(|w| w[3] & 0xFF_FFFF != 0).count();
    eprintln!("the fine model shows on {shown} pixels, glows on {n}, {checked} checked exactly; words carrying light: {} emitting, {} off",
        sending(&on), sending(&off));
    assert_eq!(sending(&off), 0, "control: the fine model with its emission off sends the bloom light");
    assert!(n >= 60, "fixture: the model changes {shown} pixels and glows on {n}");
    assert!(wrong.is_empty(), "{} of {n} fine model pixels wrong, e.g. {:?}", wrong.len(), &wrong[..wrong.len().min(6)]);
    assert!(checked >= 20, "fixture: only {checked} inner model pixels");
    // Fine models' words come from the figure pass's mean of samples (`figComposite`), as an
    // animal's do: the glow exactly inside the model, at its edge never more than the glow.
    let bad: Vec<(usize, [f32; 3])> = (0..on.surface.len())
        .filter(|&p| model(p) && {
            let l = light(on.surface[p][3]);
            if inside(p, model) { l.iter().zip(E).any(|(l, e)| (l - e).abs() > 0.01) } else { l.iter().zip(E).any(|(l, e)| *l > e + 0.01) }
        })
        .map(|p| (p, light(on.surface[p][3])))
        .collect();
    assert!(bad.is_empty(), "{} of {n} fine model pixels send the bloom other than the glow alone {E:?}, e.g. {:?}", bad.len(), &bad[..bad.len().min(6)]);
}

// --- fix 2: the bloom's emission under Smooth -------------------------------------------------

/// The resolve's settings every Smooth test draws with. What the expectations use: one jitter
/// cycle is `period` frames at 100 % (`phases()` at a scale); on a still camera a pixel holds
/// a whole cycle's average, each new sample weighing `1 / still_frames`; a turn past
/// `cut_angle` is a cut.
const TAA: Settings = Settings {
    render_ratio: 1., period: 8, still_frames: 64., move_frames: 8., live_frames: 4., depth_tolerance: 0.02,
    change: 0.03, zoom_limit: 1.5, history_filter: 1., cut_distance: 10., cut_angle: 20.,
};

/// FSR with RCAS bypassed at the rig's eighth-metre voxels, the trial's camera motion.
const FSR: FsrSettings = FsrSettings { sharpness: 0., reactive: 0.9, meters_per_voxel: 0.125, object_motion: false };

fn smooth(ratio: f32, fsr: Option<FsrSettings>) -> CoreLook {
    CoreLook { temporal: Some(Settings { render_ratio: ratio, ..TAA }), fsr, ..still_look(Primary::Mesh { samples: 1 }) }
}

/// The glowing block, staged, for the Smooth tests.
fn glowing_block(rig: &mut Rig) -> Scene {
    let scene = block();
    restyle(rig, &scene, glowing([0.3, 0.25, 0.2], [0.6, 0.3, 0.1]));
    scene
}

/// Each pixel's bloom source energy (rgb summed).
fn energy(b: &[[f32; 4]]) -> Vec<f64> {
    b.iter().map(|t| f64::from(t[0] + t[1] + t[2])).collect()
}

/// Each pixel's emitter light the frame's (jittered) surface word carries: the old source.
fn sample_energy(surface: &[[u32; 4]]) -> Vec<f64> {
    surface.iter().map(|s| light(s[3]).iter().map(|&v| f64::from(v)).sum::<f64>()).collect()
}

/// How much a picture's energy moved between two frames, region by region (each pixel a fixed
/// region): the sum of each pixel's change over the frame's total.
fn moved(a: &[f64], b: &[f64]) -> f64 {
    let change: f64 = a.iter().zip(b).map(|(x, y)| (x - y).abs()).sum();
    change / b.iter().sum::<f64>().max(1e-9)
}

/// **On a still camera the bloom's source settles; the jittered sample does not.** The
/// glowing block, steep (no sky), a still world, the own resolve at 100 % and 67 % and FSR at
/// 67 %. After eight jitter cycles (64 frames, one `still_frames` of history), over one more
/// cycle, the energy of each fixed region (a pixel) of the bloom source changes from frame to
/// frame by at most 0.5 % of the picture's total and by at most an eighth of the control's
/// mean change. The control is the old source, read each frame from the jittered surface's
/// emitter light: it must move by at least 1 % a frame on average (so the scene does exercise
/// the jitter, and a source taken from the sample, as before fix 2, fails the bound). Why the
/// bound holds for a resolved source: once a cycle is in, a still pixel moves by its new
/// sample's distance from its average over `still_frames` (64), a sixty-fourth of what the
/// sample alone moves; an eighth leaves the resolve's own rounding and envelope a wide margin.
/// (The first pass summed the whole picture into one region: a sub-pixel shift moves an
/// emitter wholly in view without changing its total, so its control could not hold, 0.3 %.)
#[test]
fn glow_edge_indep_on_a_still_camera_the_blooms_source_settles_where_the_jittered_sample_does_not() {
    let Some(mut rig) = glow_rig(LightModel::Real) else { return };
    let scene = glowing_block(&mut rig);
    let view = steep();
    for (ratio, fsr) in [(1.0f32, None), (1.5, None), (1.5, Some(FSR))] {
        let what = format!("{} at {ratio}", if fsr.is_some() { "FSR" } else { "own" });
        let mut core = fresh(&rig, &scene, Some(true));
        let look = smooth(ratio, fsr);
        let phases = Settings { render_ratio: ratio, ..TAA }.phases() as usize;
        let (warm, watch) = (8 * phases, phases);
        let (mut e, mut c) = (Vec::new(), Vec::new());
        let mut skipped = false;
        for k in 0..=warm + watch {
            match core.render(&rig.gpu, &rig.r, &view, look, PIC) {
                Ok(_) => {}
                Err(err) if fsr.is_some() && k == 0 => {
                    eprintln!("{what}: skipped: FSR does not run on this device ({err})");
                    skipped = true;
                    break;
                }
                Err(err) => panic!("{what}: frame {k}: {err}"),
            }
            if k >= warm {
                e.push(energy(&bloom_source(&rig.gpu, &core)));
                c.push(sample_energy(&core.read_surface(&rig.gpu).expect("surface")));
            }
        }
        if skipped {
            continue;
        }
        if fsr.is_some() {
            assert_eq!(core.temporal.as_ref().and_then(|t| t.fsr()), Some(FSR), "{what}: FSR resolved the frames");
        }
        rig.no_errors();
        let rel = |v: &[Vec<f64>]| v.windows(2).map(|w| moved(&w[0], &w[1])).collect::<Vec<f64>>();
        let (re, rc) = (rel(&e), rel(&c));
        let worst = re.iter().copied().fold(0.0, f64::max);
        let control = rc.iter().sum::<f64>() / rc.len() as f64;
        let total = e[0].iter().sum::<f64>();
        eprintln!("{what}: bloom source {total:.3}, worst change a frame {worst:.5}; jittered sample's mean change {control:.5}");
        assert!(total > 1.0, "{what}: fixture: the bloom source holds the glow ({total:.3})");
        assert!(control >= 0.01, "{what}: control: the jittered sample's emitter light moves only {control:.5} a frame");
        assert!(worst <= 0.005 && worst <= control / 8.0,
            "{what}: the bloom's source still moves {worst:.5} a frame on a still camera (the jittered sample's: {control:.5})");
    }
}

/// **At an emitter's edge the resolved emitter share is partial; inside it is whole, away
/// from it none.** The own resolve at 100 % on the steep glowing block, three jitter cycles,
/// the surface read over the last cycle. The bloom source's alpha is one less the pixel's
/// emitter share (`rcore_sky.wgsl`), so: a pixel whose 3 x 3 block met the emitter in every
/// frame has alpha near 0 (at most 0.02); one with no emitter within 2 pixels in any frame has
/// alpha 1 (at least 0.98); one the emitter covered in some frames of the cycle and not in
/// others has alpha strictly between (0.02, 0.98), and on average within 0.15 of one less
/// the fraction of frames it was covered. A twin core with the bloom off, through the same
/// frames: the bloom never darkens, adds nothing to the emitter's inside (it stays crisp) and
/// adds light to some of the partial pixels (their share of the halo). Rejects a share that is
/// all or nothing (the jittered mask), lost (alpha 1 on the emitter: the halo over it) or
/// inverted.
#[test]
fn glow_edge_indep_at_an_emitters_edge_the_resolved_share_is_partial() {
    let Some(mut rig) = glow_rig(LightModel::Real) else { return };
    let scene = glowing_block(&mut rig);
    let view = steep();
    let look = smooth(1.0, None);
    let (mut core, mut twin) = (fresh(&rig, &scene, Some(true)), fresh(&rig, &scene, Some(false)));
    let phases = TAA.phases() as usize;
    let n = (PIC.0 * PIC.1) as usize;
    let mut covered = vec![0usize; n];
    let mut neighbourhood = vec![(true, false); n]; // (every frame all 3x3 emit, any frame any within 2)
    let (mut on, mut off) = (Vec::new(), Vec::new());
    for k in 0..3 * phases {
        on = core.render(&rig.gpu, &rig.r, &view, look, PIC).expect("frame").0;
        off = twin.render(&rig.gpu, &rig.r, &view, look, PIC).expect("twin frame").0;
        if k >= 2 * phases {
            let s = core.read_surface(&rig.gpu).expect("surface");
            assert_eq!(s.len(), n, "at 100 % the surface is the picture's size");
            let emits = |q: usize| s[q][3] & 0xFF_FFFF != 0;
            for p in 0..n {
                covered[p] += usize::from(emits(p));
                neighbourhood[p].0 &= inside(p, emits);
                neighbourhood[p].1 |= near(p, 2, emits);
            }
        }
    }
    rig.no_errors();
    let b = bloom_source(&rig.gpu, &core);
    let (mut whole, mut none, mut partial) = (0, 0, 0);
    let (mut wrong, mut gap, mut haloed) = (Vec::new(), 0.0f64, 0);
    for p in 0..n {
        let a = b[p][3];
        let (all, any) = neighbourhood[p];
        let f = covered[p] as f32 / phases as f32;
        if all {
            whole += 1;
            if a > 0.02 {
                wrong.push(format!("pixel {p}: inside the emitter, alpha {a}"));
            }
            if rgb(&on, p).iter().zip(rgb(&off, p)).any(|(x, y)| x.abs_diff(y) > 1) {
                wrong.push(format!("pixel {p}: inside the emitter the bloom changed {:?} to {:?}", rgb(&off, p), rgb(&on, p)));
            }
        } else if !any {
            none += 1;
            if a < 0.98 {
                wrong.push(format!("pixel {p}: no emitter near, alpha {a}"));
            }
        } else if covered[p] > 0 && covered[p] < phases {
            partial += 1;
            if !(0.02..0.98).contains(&a) {
                wrong.push(format!("pixel {p}: covered {}/{phases} frames, alpha {a}", covered[p]));
            }
            gap += f64::from(((1.0 - a) - f).abs());
            haloed += usize::from(rgb(&on, p).iter().zip(rgb(&off, p)).any(|(x, y)| *x >= y + 2));
        }
        if rgb(&on, p).iter().zip(rgb(&off, p)).any(|(x, y)| *x + 1 < y) {
            wrong.push(format!("pixel {p}: the bloom darkened {:?} to {:?}", rgb(&off, p), rgb(&on, p)));
        }
    }
    let mean_gap = gap / f64::from(partial.max(1) as u32);
    eprintln!("{whole} inside, {none} away, {partial} partial (mean |share - covered| {mean_gap:.3}, {haloed} take some halo)");
    assert!(whole >= 20 && none >= 200 && partial >= 10, "fixture: {whole} inside, {none} away, {partial} partial pixels");
    assert!(wrong.is_empty(), "{} pixels wrong, e.g. {:?}", wrong.len(), &wrong[..wrong.len().min(6)]);
    assert!(mean_gap <= 0.15, "the resolved share is {mean_gap:.3} from the covered fraction on average");
    assert!(haloed * 4 >= partial, "only {haloed} of {partial} partial pixels take any of the halo");
}

/// **A cut or a reset leaves no ghost glow.** The own resolve settles on the steep glowing
/// block (two cycles); then:
/// - a cut (the camera turned 90 degrees, past the cut angle, to a view where the block sits
///   elsewhere): in each of the first three frames after it, no pixel whose 3 x 3 block met
///   no emitter in that frame or any since the cut has any glow in the bloom's source
///   (at most 1e-3) or any emitter share (alpha at least 0.999); the fixture checks that
///   pixels the settled glow lit before the cut are among them;
/// - a reset (`reset_history`) with the block's emission switched off on the same view: the
///   first frame's bloom source has no glow and no share anywhere.
/// Rejects a glow history that survives a cut or reset while the colour's starts cold.
#[test]
fn glow_edge_indep_a_cut_or_a_reset_leaves_no_ghost_glow() {
    let Some(mut rig) = glow_rig(LightModel::Real) else { return };
    let scene = glowing_block(&mut rig);
    let a = steep();
    let turned = CoreCamera::perspective([10.0, 3.0, 8.0], 110.0, 45.0, 60.0, 12.0).view(PIC);
    let look = smooth(1.0, None);
    let phases = TAA.phases() as usize;
    let settle = |rig: &Rig| {
        let mut core = fresh(rig, &scene, Some(true));
        for _ in 0..2 * phases {
            core.render(&rig.gpu, &rig.r, &a, look, PIC).expect("frame");
        }
        core
    };
    let mut core = settle(&rig);
    let before = bloom_source(&rig.gpu, &core);
    let lit_before: Vec<bool> = before.iter().map(|t| t[0] + t[1] + t[2] > 0.05).collect();
    assert!(lit_before.iter().filter(|&&l| l).count() >= 60, "fixture: the settled glow");
    let mut ever = vec![false; (PIC.0 * PIC.1) as usize];
    let mut ghost_spots = 0;
    for k in 0..3 {
        core.render(&rig.gpu, &rig.r, &turned, look, PIC).expect("frame after the cut");
        let s = core.read_surface(&rig.gpu).expect("surface");
        let b = bloom_source(&rig.gpu, &core);
        for p in 0..s.len() {
            ever[p] |= near(p, 1, |q| s[q][3] & 0xFF_FFFF != 0);
        }
        let mut wrong = Vec::new();
        for p in 0..s.len() {
            if ever[p] || face(s[p]) == 7 {
                continue;
            }
            if k == 0 && lit_before[p] {
                ghost_spots += 1;
            }
            if b[p][0] + b[p][1] + b[p][2] > 1e-3 || b[p][3] < 0.999 {
                wrong.push((p, b[p]));
            }
        }
        assert!(wrong.is_empty(), "frame {k} after the cut: {} pixels with no emitter carry glow, e.g. {:?}", wrong.len(), &wrong[..wrong.len().min(6)]);
    }
    eprintln!("after the cut: {ghost_spots} pixels lit before it have no emitter now");
    assert!(ghost_spots >= 30, "fixture: only {ghost_spots} pixels the settled glow lit have no emitter after the cut");

    let mut core = settle(&rig);
    restyle(&mut rig, &scene, lit_style([0.3, 0.25, 0.2]));
    core.reset_history();
    core.render(&rig.gpu, &rig.r, &a, look, PIC).expect("frame after the reset");
    let b = bloom_source(&rig.gpu, &core);
    let left = b.iter().filter(|t| t[0] + t[1] + t[2] > 1e-3 || t[3] < 0.999).count();
    assert_eq!(left, 0, "after a reset with the emission off, {left} pixels still carry glow or an emitter share");
    rig.no_errors();
}

/// **Without a resolve the bloom takes the surface's sample and keeps its own crisp test.**
/// Four samples at 100 % and the plain upscale at 67 % (one sample, no history), the steep
/// glowing block, a twin core with the bloom off. With no resolve there is no partial share:
/// the bloom source's alpha is 1 everywhere (no sky in view). Every pixel whose bloom source
/// has glow is drawn as with the bloom off (the emitter stays crisp: the add's own test of the
/// drawn emission), while pixels round it take the halo. At four samples, where the picture
/// is the surface's size, each pixel's bloom source is the light its surface word carries
/// (the old source). Rejects the resolve's share switched on without a resolve (the halo
/// over the emitter), and a source not taken from the surface.
#[test]
fn glow_edge_indep_without_a_resolve_the_bloom_takes_the_surface_and_keeps_its_crisp_test() {
    let Some(mut rig) = glow_rig(LightModel::Real) else { return };
    let scene = glowing_block(&mut rig);
    let view = steep();
    let four = CoreLook { haze: false, life: false, water: false, ..CoreLook::four_samples() };
    let upscale = CoreLook { upscale: 1.5, ..still_look(Primary::Mesh { samples: 1 }) };
    for (what, look) in [("four samples", four), ("plain upscale 67 %", upscale)] {
        let (mut core, mut twin) = (fresh(&rig, &scene, Some(true)), fresh(&rig, &scene, Some(false)));
        let on = core.render(&rig.gpu, &rig.r, &view, look, PIC).expect("frame").0;
        let off = twin.render(&rig.gpu, &rig.r, &view, look, PIC).expect("twin frame").0;
        rig.no_errors();
        let s = core.read_surface(&rig.gpu).expect("surface");
        let b = bloom_source(&rig.gpu, &core);
        assert!(s.iter().all(|w| face(*w) != 7), "{what}: fixture: sky in the steep view");
        let shared = b.iter().filter(|t| t[3] != 1.0).count();
        assert_eq!(shared, 0, "{what}: {shared} pixels carry an emitter share with no resolve");
        let glow = |p: usize| b[p][0] + b[p][1] + b[p][2] > 0.0;
        let emitters = (0..b.len()).filter(|&p| glow(p)).count();
        let blurred: Vec<usize> = (0..b.len()).filter(|&p| glow(p) && rgb(&on, p).iter().zip(rgb(&off, p)).any(|(x, y)| x.abs_diff(y) > 1)).collect();
        let haloed = (0..b.len()).filter(|&p| !glow(p) && rgb(&on, p).iter().zip(rgb(&off, p)).any(|(x, y)| *x >= y + 3)).count();
        eprintln!("{what}: {emitters} emitter pixels, {} not crisp, {haloed} haloed", blurred.len());
        assert!(emitters >= 60, "{what}: fixture: {emitters} emitter pixels");
        assert!(blurred.is_empty(), "{what}: {} emitter pixels took the halo, e.g. {:?}", blurred.len(), &blurred[..blurred.len().min(6)]);
        assert!(haloed >= 20, "{what}: the halo lights only {haloed} pixels");
        if s.len() == b.len() {
            let off_source: Vec<(usize, [f32; 4], u32)> = (0..b.len())
                .filter(|&p| {
                    let l = light(s[p][3]);
                    (0..3).any(|c| (b[p][c] - l[c]).abs() > 2e-3 + l[c] / 512.0)
                })
                .map(|p| (p, b[p], s[p][3]))
                .collect();
            assert!(off_source.is_empty(), "{what}: {} pixels' bloom source is not their surface word's light, e.g. {:?}", off_source.len(), &off_source[..off_source.len().min(6)]);
        } else {
            assert_ne!(what, "four samples", "four samples draws at the picture's size");
        }
    }
}

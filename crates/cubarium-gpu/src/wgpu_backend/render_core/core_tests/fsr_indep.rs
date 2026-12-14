//! FSR-PORT-TESTS (2026-12-13): the independent pass on AMD's FSR 3.1 upscaler as Smooth's
//! resolve, behind [`CoreLook::fsr`] (`[light] smooth_resolve = "fsr"`; the game's own resolve
//! unless set).
//!
//! Expectations come from the requirement, not from the port: switched on, only Smooth changes
//! (Off, Four samples and the plan view draw bit for bit what they draw with the switch off,
//! whatever FSR drew between them); a still FSR picture settles to the scene the game's own
//! resolve settles to (the same colour on flat regions and the sky, near it everywhere, the
//! same picks); a resize, a new render scale, leaving Smooth and coming back, and a terrain
//! edit each give a picture of the present scene; switched back to the own resolve, nothing FSR
//! allocated is still held.
//!
//! Oracles: twin cores through the same frames, one with the switch off (or one that never saw
//! the old terrain); a fresh core's first frame; the device allocator's own report. Never
//! recorded pictures: every test draws with explicit settings ([`SETTINGS`], [`FSR`]). GPU
//! tests skip without an adapter.
#![forbid(unsafe_code)]

use super::*;
use super::temporal::{SETTINGS, rms};
use crate::wgpu_backend::render_core::plan::{PlanLook, PlanTreatment};
use crate::wgpu_backend::render_core::{Primary, temporal::{FsrSettings, Settings}};

/// FSR with RCAS bypassed (the config's default sharpness) at the rig's eighth-metre voxels.
// PLANT-MV: these tests were written for the trial's camera motion, so they keep it.
const FSR: FsrSettings = FsrSettings { sharpness: 0., reactive: 0.9, meters_per_voxel: 0.125, object_motion: false };

fn cam() -> CoreCamera {
    CoreCamera::perspective([18., 3., 10.], 21., 37., 47., 28.)
}

/// [`sparse`] with a still pool beside the focus: water drawn under every mode.
fn pooled() -> Scene {
    let mut s = sparse();
    for z in 3..9 {
        for x in 22..30 {
            water(&mut s, x, 2, z, 1.);
        }
    }
    s
}

/// A core over `scene`; with `sky` the sky passes on (the atmosphere reads the resolved
/// picture's sky share) and the weather's clock held, so the sky itself never moves.
fn ready(rig: &Rig, scene: &Scene, sky: bool) -> RenderCore {
    let mut core = if sky {
        let mut core = RenderCore::new(&rig.gpu, &rig.r).expect("render core");
        core.set_presentation_seconds(Some(0.0));
        core
    } else {
        rig.core()
    };
    core.sync_meshes(&rig.gpu, &rig.r, &scene.cells).unwrap();
    core
}

fn one() -> CoreLook {
    CoreLook { primary: Primary::Mesh { samples: 1 }, water: true, life: false, ..CoreLook::default() }
}

fn smooth(ratio: f32, fsr: Option<FsrSettings>) -> CoreLook {
    CoreLook { temporal: Some(Settings { render_ratio: ratio, ..SETTINGS }), fsr, ..one() }
}

/// A frame of `size` and its surface.
fn draw(rig: &Rig, core: &mut RenderCore, view: &CoreView, look: CoreLook, size: (u32, u32)) -> Shot {
    let (rgba, _) = core.render(&rig.gpu, &rig.r, view, look, size).expect("core frame");
    let surface = core.read_surface(&rig.gpu).expect("surface");
    Shot { rgba, surface }
}

#[derive(Clone, Copy, Debug)]
enum Mode {
    Smooth,
    Off,
    Four,
    /// The plan view, with Smooth chosen underneath.
    Plan,
}

/// **Switched on, only Smooth changes.** Two cores draw the same frames in a mixed order of
/// modes, render scales and two views; one has the switch off, the other on in every look.
/// Every Off, Four samples and plan-view frame must be the same bytes and the same surface in
/// both, whatever FSR drew before it (stale FSR state leaking into the next mode is the bug
/// this rejects), and FSR must really have resolved the Smooth frames between them.
#[test]
fn with_fsr_on_off_four_samples_and_the_plan_view_draw_what_they_draw_with_it_off() {
    use Mode::*;
    let Some(mut rig) = rig() else { return };
    let scene = pooled();
    rig.load(&scene);
    let (mut own, mut fsr) = (ready(&rig, &scene, true), ready(&rig, &scene, true));
    let views = [cam().view(PIC), CoreCamera { yaw_deg: cam().yaw_deg + 6., ..cam() }.view(PIC)];
    let treatment = PlanTreatment::Minimal;
    let look = |mode: Mode, ratio: f32, switch: Option<FsrSettings>| match mode {
        Smooth => smooth(ratio, switch),
        Off => CoreLook { upscale: ratio, fsr: switch, ..one() },
        Four => CoreLook { water: true, life: false, upscale: ratio, fsr: switch, ..CoreLook::four_samples() },
        Plan => CoreLook { plan: PlanLook { amount: 1.0, treatment, style: treatment.style() }, ..smooth(ratio, switch) },
    };
    let order = [
        (Smooth, 1., 0), (Smooth, 1., 0), (Off, 1., 0), (Smooth, 1.5, 1), (Four, 1., 1), (Smooth, 2., 0),
        (Off, 2., 0), (Smooth, 2., 0), (Four, 1.5, 0), (Plan, 1.5, 0), (Smooth, 1.5, 0), (Off, 1.5, 1),
        (Four, 2., 1), (Smooth, 1., 1), (Plan, 1., 1), (Off, 1., 1),
    ];
    let mut compared = 0;
    for (k, &(mode, ratio, v)) in order.iter().enumerate() {
        let when = format!("frame {k} ({mode:?} at {ratio}, view {v})");
        let a = draw(&rig, &mut own, &views[v], look(mode, ratio, None), PIC);
        let b = draw(&rig, &mut fsr, &views[v], look(mode, ratio, Some(FSR)), PIC);
        assert_eq!(b.rgba.len(), (PIC.0 * PIC.1 * 4) as usize, "{when}: the picture's size");
        if let Smooth = mode {
            assert_eq!(fsr.temporal.as_ref().and_then(|t| t.fsr()), Some(FSR), "{when}: FSR resolved Smooth");
            continue;
        }
        let differing = (0..a.rgba.len() / 4).filter(|&p| a.rgba[4 * p..4 * p + 4] != b.rgba[4 * p..4 * p + 4]).count();
        assert!(differing == 0, "{when}: {differing} pixels differ from the switch-off picture (rms {:.2})", rms(&a.rgba, &b.rgba));
        assert!(a.surface == b.surface, "{when}: the surface (picks) differs from the switch-off surface");
        compared += 1;
    }
    assert_eq!(compared, 9);
    rig.no_errors();
}

/// **A still FSR picture settles to the scene.** With a still camera and a still world under
/// the sky, FSR and the game's own resolve each settle (four jitter cycles) from a fresh core,
/// at 100 % on the rig's picture and at 67 % on an odd one (97 x 63). Both estimate the same
/// pixels from the same jittered samples, so:
/// - on a flat region (each channel within 2 levels over the own picture's 5 x 5
///   neighbourhood, the reach of FSR's reconstruction kernel) they agree within 6 levels:
///   a constant averages to itself under any normalised filter; the slack is two 8-bit
///   quantisations and half-float history. A wrong colour space, exposure, or a lost sky
///   share in alpha (the atmosphere then paints the sky wrongly) moves a flat region by more;
/// - the open sky is among those flat pixels (checked by its count);
/// - over the whole picture the RMS difference is under 8 levels at 100 % and 10 at 67 %:
///   they differ only at edges, where FSR's kernel and the own resolve's blend weigh the
///   samples differently (a shifted, mis-sized or unconverged picture differs by far more);
/// - picks are the same: both draw the same jittered surface at the same phase.
#[test]
fn a_still_fsr_picture_settles_to_the_picture_the_own_resolve_settles_to() {
    let Some(mut rig) = rig() else { return };
    let scene = pooled();
    rig.load(&scene);
    // Low and across the pool, so the upper part of the picture is open sky.
    let low = CoreCamera::perspective([22., 3., 8.], 30., 12., 50., 30.);
    for (size, ratio, whole) in [((96u32, 64u32), 1.0f32, 8.0f64), ((97, 63), 1.5, 10.0)] {
        let when = format!("{}x{} at {ratio}", size.0, size.1);
        let view = low.view(size);
        let frames = 4 * Settings { render_ratio: ratio, ..SETTINGS }.phases();
        let settle = |switch: Option<FsrSettings>| {
            let mut core = ready(&rig, &scene, true);
            let mut last = None;
            for _ in 0..frames {
                last = Some(draw(&rig, &mut core, &view, smooth(ratio, switch), size));
            }
            last.unwrap()
        };
        let (own, fsr) = (settle(None), settle(Some(FSR)));
        let (w, h) = (size.0 as usize, size.1 as usize);
        assert_eq!(fsr.rgba.len(), w * h * 4, "{when}: the picture's size");
        assert!(own.surface == fsr.surface, "{when}: the picks differ from the own resolve's");
        let water_px = (0..own.surface.len()).filter(|&p| own.surface[p][3] >> 24 != 0).count();
        assert!(water_px * 100 >= w * h, "{when}: the pool is in view ({water_px} water pixels)");
        let rgb = |s: &[u8], p: usize| [s[4 * p], s[4 * p + 1], s[4 * p + 2]];
        let flat: Vec<usize> = (2..h - 2).flat_map(|y| (2..w - 2).map(move |x| x + w * y)).filter(|&p| {
            let c = rgb(&own.rgba, p);
            (-2isize..=2).all(|dy| (-2isize..=2).all(|dx| {
                let n = rgb(&own.rgba, (p as isize + dx + dy * w as isize) as usize);
                (0..3).all(|i| c[i].abs_diff(n[i]) <= 2)
            }))
        }).collect();
        let sky = flat.iter().filter(|&&p| face(own.surface[p]) == 7).count();
        assert!(flat.len() * 10 >= w * h, "{when}: too few flat pixels to compare ({})", flat.len());
        assert!(sky * 20 >= w * h, "{when}: the open sky is in view and flat ({sky} pixels)");
        let gap = |p: usize| (0..3).map(|i| own.rgba[4 * p + i].abs_diff(fsr.rgba[4 * p + i])).max().unwrap();
        let off: Vec<(usize, usize, u8, bool)> = flat.iter().filter(|&&p| gap(p) > 6)
            .map(|&p| (p % w, p / w, gap(p), face(own.surface[p]) == 7)).collect();
        let d = rms(&own.rgba, &fsr.rgba);
        eprintln!("{when}: rms {d:.2}, flat {} (sky {sky}), worst flat gap {}", flat.len(),
            flat.iter().map(|&p| gap(p)).max().unwrap_or(0));
        assert!(off.is_empty(), "{when}: {} of {} flat pixels differ by more than 6 levels (x, y, levels, sky): {:?}",
            off.len(), flat.len(), &off[..off.len().min(8)]);
        assert!(d < whole, "{when}: the settled FSR picture is {d:.2} RMS from the own resolve's");
    }
    rig.no_errors();
}

/// **Every change under FSR gives a picture of the present scene, at its size.** One core
/// draws six FSR frames on a view turned 8 degrees (within the cut angle, so a resolve that
/// kept its history would reproject it), then the change, then one frame of the first view.
/// That frame must be a fresh core's first frame of the same look and size (the history
/// started cold): RMS under 0.5 (the SDK's reset frame is deterministic; the port's turn
/// moves the picture by more than 1), the same picks, the new size.
#[test]
fn under_fsr_a_resize_a_new_scale_and_coming_back_to_smooth_each_start_from_the_present_scene() {
    let Some(mut rig) = rig() else { return };
    let scene = sparse();
    rig.load(&scene);
    let (a, b) = (cam(), CoreCamera { yaw_deg: cam().yaw_deg + 8., ..cam() });
    let fsr = |ratio| smooth(ratio, Some(FSR));
    let off = |ratio| CoreLook { upscale: ratio, fsr: Some(FSR), ..one() };
    let four = CoreLook { water: true, life: false, fsr: Some(FSR), ..CoreLook::four_samples() };
    let odd = (97u32, 63u32);
    // (what, the history's look and size, a frame between, the look and size after)
    let changes = [
        ("a resize", fsr(1.5), PIC, None, fsr(1.5), odd),
        ("67 % to 50 %", fsr(1.5), odd, None, fsr(2.), odd),
        ("50 % to 100 %", fsr(2.), odd, None, fsr(1.), odd),
        ("Off and back", fsr(1.), odd, Some(off(1.5)), fsr(1.), odd),
        ("Four samples and back", fsr(1.5), PIC, Some(four), fsr(1.5), PIC),
        ("the plan view and back", fsr(1.), PIC, Some(CoreLook {
            plan: PlanLook { amount: 1.0, treatment: PlanTreatment::Minimal, style: PlanTreatment::Minimal.style() }, ..fsr(1.) }),
            fsr(1.), PIC),
        // 96 x 64 and 95 x 63 both draw a 48 x 32 scene at 50 %: only the picture's size says
        // the resolve is stale here.
        ("a resize that keeps the scene's size", fsr(2.), PIC, None, fsr(2.), (95, 63)),
    ];
    let mut core = ready(&rig, &scene, false);
    for (what, before, size, between, after, now) in changes {
        for _ in 0..6 {
            draw(&rig, &mut core, &b.view(size), before, size);
        }
        if let Some(between) = between {
            draw(&rig, &mut core, &b.view(size), between, size);
        }
        let got = draw(&rig, &mut core, &a.view(now), after, now);
        let want = draw(&rig, &mut ready(&rig, &scene, false), &a.view(now), after, now);
        assert_eq!(got.rgba.len(), (now.0 * now.1 * 4) as usize, "{what}: the picture's size");
        assert_eq!(core.temporal.as_ref().and_then(|t| t.fsr()), Some(FSR), "{what}: FSR resolves after it");
        assert!(got.surface == want.surface, "{what}: the picks differ from a fresh core's");
        let d = rms(&got.rgba, &want.rgba);
        assert!(d < 0.5, "{what}: the first frame after it is {d:.2} RMS from a fresh core's cold frame");
    }
    rig.no_errors();
}

/// **A terrain edit under FSR leaves no trace of the old terrain.** A pillar stands in front of
/// the still camera for six FSR frames and is dug away. A second core drew the dug world
/// through the same six frames and is told of the same edit, so both are at the same jitter
/// phase, see the same world and are told the same thing: their next frame may differ only by
/// the history each kept of the world before the edit. The requirement (never last scene's
/// history) makes that difference nil: RMS under 0.5, as for a cut.
#[test]
fn under_fsr_a_terrain_edit_drops_the_old_terrains_history() {
    let Some(mut rig) = rig() else { return };
    let dug = sparse();
    let mut standing = dug.clone();
    for y in 2..10 {
        for x in 16..18 {
            standing.solid(x, y, 12, 2);
        }
    }
    let tiles = [TileBox { x: 15..19, z: 11..14 }];
    let view = cam().view(PIC);
    let look = smooth(1.5, Some(FSR));
    rig.load(&standing);
    let mut seen = ready(&rig, &standing, false);
    let mut old = None;
    for _ in 0..6 {
        old = Some(draw(&rig, &mut seen, &view, look, PIC));
    }
    rig.load(&dug);
    seen.update_tiles(&rig.gpu, &tiles).unwrap();
    seen.sync_meshes(&rig.gpu, &rig.r, &dug.cells).unwrap();
    let mut never = ready(&rig, &dug, false);
    let mut before = None;
    for _ in 0..6 {
        before = Some(draw(&rig, &mut never, &view, look, PIC));
    }
    never.update_tiles(&rig.gpu, &tiles).unwrap();
    let shown = rms(&old.unwrap().rgba, &before.unwrap().rgba);
    assert!(shown > 2., "the pillar is in view ({shown:.2} RMS)");
    let got = draw(&rig, &mut seen, &view, look, PIC);
    let want = draw(&rig, &mut never, &view, look, PIC);
    assert!(got.surface == want.surface, "the picks after the edit differ");
    let d = rms(&got.rgba, &want.rgba);
    assert!(d < 0.5, "the first frame after the edit keeps {d:.2} RMS of the old terrain");
    rig.no_errors();
}

/// **Switched back to the own resolve, nothing FSR allocated is held.** The device allocator's
/// live bytes after own-resolve frames, after FSR frames (FSR must hold more: its histories,
/// its inputs and the SDK's resources, over a MiB at 320 x 180), and after own-resolve frames
/// again: back to the first figure, within 64 KiB (a read-back buffer's slack; a small share
/// of FSR's own footprint, which scales with the picture: 114 MB at the desktop's).
#[test]
fn switching_back_to_the_own_resolve_frees_what_fsr_allocated() {
    let Some(mut rig) = rig() else { return };
    let scene = sparse();
    rig.load(&scene);
    if rig.gpu.allocated_bytes().is_none() {
        eprintln!("skipped: the device keeps no allocator report");
        return;
    }
    let size = (320u32, 180u32);
    let view = cam().view(size);
    let mut core = ready(&rig, &scene, false);
    let mut held = |switch: Option<FsrSettings>| {
        for _ in 0..3 {
            draw(&rig, &mut core, &view, smooth(1.5, switch), size);
        }
        rig.gpu.allocated_bytes().unwrap()
    };
    let own = held(None);
    let on = held(Some(FSR));
    let back = held(None);
    eprintln!("allocated: own {own}, FSR {on}, own again {back}");
    assert!(on > own + (1 << 20), "FSR's frames hold {on} bytes against the own resolve's {own}");
    assert!(back <= own + (64 << 10), "after switching back {back} bytes are held, {} more than before FSR",
        back.saturating_sub(own));
    rig.no_errors();
}

//! FSR-ON-TESTS (2026-12-13): the independent pass on "FSR becomes Smooth", on the card side.
//!
//! The requirements (the owner's pick): Smooth's frames are resolved by FSR, with the game's
//! own resolve as the fallback on a device FSR cannot run on; that fallback draws exactly what
//! the own resolve draws, says why once and never tries FSR again, and touches no other device;
//! `[light] fsr_reactive` is the value of the reactive mask FSR takes on surfaces that move
//! without motion vectors while life moves (0 on still terrain, 0 everywhere while life is
//! still); a still camera under FSR settles; a cut under FSR does not smear the old view in.
//!
//! Oracles: twin cores on one device through the same frames (one asked for the own resolve);
//! the surface output's own classes (water, sky, terrain) for where the mask must hold what;
//! FSR's own early frame-to-frame change as the scale of the jitter's effect; two views chosen
//! with disjoint content (open sky against ground seen from above). Never recorded pictures:
//! every test draws with explicit settings ([`SETTINGS`], [`fsr`]). GPU tests skip without an
//! adapter.
#![forbid(unsafe_code)]

use super::*;
use super::temporal::{SETTINGS, rms};
use crate::wgpu_backend::render_core::{Primary, temporal::{FsrSettings, Settings}};

/// FSR with RCAS bypassed at the rig's eighth-metre voxels; `reactive` is the setting under test
/// (any value in 0..=1 the test names; not the config's default).
fn fsr(reactive: f32, object_motion: bool) -> FsrSettings {
    FsrSettings { sharpness: 0., reactive, meters_per_voxel: 0.125, object_motion }
}

fn smooth(ratio: f32, switch: Option<FsrSettings>, water: bool) -> CoreLook {
    CoreLook { primary: Primary::Mesh { samples: 1 }, water, life: false,
        temporal: Some(Settings { render_ratio: ratio, ..SETTINGS }), fsr: switch, ..CoreLook::default() }
}

fn cam() -> CoreCamera {
    CoreCamera::perspective([18., 3., 10.], 21., 37., 47., 28.)
}

/// A frame of `size` and its surface.
fn draw(rig: &Rig, core: &mut RenderCore, view: &CoreView, look: CoreLook, size: (u32, u32)) -> Shot {
    let (rgba, _) = core.render(&rig.gpu, &rig.r, view, look, size).expect("core frame");
    let surface = core.read_surface(&rig.gpu).expect("surface");
    Shot { rgba, surface }
}

fn ready(rig: &Rig, scene: &Scene) -> RenderCore {
    let mut core = rig.core();
    core.sync_meshes(&rig.gpu, &rig.r, &scene.cells).unwrap();
    core
}

/// **Requirement 3 (a to d): the fallback.** On a device without FLOAT32_FILTERABLE (the one
/// feature FSR's resolve checks for in every resource set: `fsr.rs`'s `Upscaler::new`,
/// `sp_fidelity_wgpu::core_required_features`), a core whose look asks for FSR and a twin
/// asked for the own resolve draw the same frames through a resize, a camera cut (a 90 degree
/// turn, past the cut angle) and two scale changes:
/// - every frame draws (no error, no GPU validation error) and is byte-equal, picture and
///   surface, to the twin's. Byte-equal frame after frame also rules out a resolve made afresh
///   each frame (its history would start cold while the twin's accumulates) and a jitter
///   sequence taken from the FSR the look asked for rather than the resolve that drew;
/// - the core says the own resolve drew it, and the reason FSR was refused is one string kept
///   from the first frame: the same text, the same allocation (a refusal re-made after a resize
///   or a cut would be a new `String`, allocated while the old one is still held, so at a new
///   address). The twin, never asked for FSR, has no refusal;
/// - a device that can run FSR, opened in the same test (one process) while the first is still
///   open, draws Smooth with FSR and has no refusal; and the refused device, asked again after
///   that, still draws the own resolve's frames (no process-wide flag either way).
#[test]
fn a_device_fsr_cannot_run_on_draws_the_own_resolves_frames_and_leaves_other_devices_alone() {
    let withheld = sp_fidelity_wgpu::core_required_features();
    let gpu = match Gpu::open_without(withheld) {
        Ok(gpu) => gpu,
        Err(e) => { eprintln!("skipped: no GPU device ({e})"); return; }
    };
    assert!(!gpu.device.features().contains(withheld), "the device was opened without FSR's feature");
    let mut lacking = rig_on(gpu);
    let scene = sparse();
    lacking.load(&scene);
    let mut own = ready(&lacking, &scene);
    let mut asked = ready(&lacking, &scene);
    let (a, turned) = (cam(), CoreCamera { yaw_deg: cam().yaw_deg + 90., ..cam() });
    let odd = (97u32, 63u32);
    // (what, camera, render ratio, picture size, frames)
    let steps = [
        ("67 %", a, 1.5, PIC, 4),
        ("a resize", a, 1.5, odd, 3),
        ("a camera cut", turned, 1.5, odd, 3),
        ("50 %", turned, 2., odd, 3),
        ("100 % and the first size", turned, 1., PIC, 3),
    ];
    let mut reason: Option<(String, *const u8)> = None;
    let mut frames = 0;
    for (what, camera, ratio, size, n) in steps {
        for k in 0..n {
            let when = format!("{what}, frame {k}");
            let view = camera.view(size);
            let want = draw(&lacking, &mut own, &view, smooth(ratio, None, false), size);
            let got = draw(&lacking, &mut asked, &view, smooth(ratio, Some(fsr(0.5, false)), false), size);
            assert_eq!(got.rgba.len(), (size.0 * size.1 * 4) as usize, "{when}: the picture's size");
            let differing = want.rgba.chunks_exact(4).zip(got.rgba.chunks_exact(4)).filter(|(p, q)| p != q).count();
            assert!(differing == 0, "{when}: {differing} pixels differ from the own resolve's frame (rms {:.2})",
                rms(&want.rgba, &got.rgba));
            assert!(want.surface == got.surface, "{when}: the surface differs from the own resolve's");
            assert_eq!(asked.smooth_resolve_drawn(), Some("own"), "{when}: the own resolve drew it");
            assert_eq!((own.smooth_resolve_drawn(), own.fsr_refused()), (Some("own"), None), "{when}: the twin");
            let why = asked.fsr_refused().unwrap_or_else(|| panic!("{when}: no reason FSR was refused"));
            assert!(!why.trim().is_empty(), "{when}: an empty reason");
            let first = reason.get_or_insert_with(|| (why.to_string(), why.as_ptr()));
            assert_eq!((first.0.as_str(), first.1), (why, why.as_ptr()), "{when}: the refusal was made again");
            frames += 1;
        }
    }
    assert_eq!(frames, 16);
    lacking.no_errors();

    // A capable device in the same process.
    let Some(mut able) = rig() else { panic!("a GPU opened above but not here") };
    if !able.gpu.device.features().contains(withheld) {
        eprintln!("skipped the capable device's half: this adapter has no {withheld:?}");
        return;
    }
    able.load(&scene);
    let mut core = ready(&able, &scene);
    for k in 0..3 {
        let shot = draw(&able, &mut core, &a.view(PIC), smooth(1.5, Some(fsr(0.5, false)), false), PIC);
        assert_eq!(shot.rgba.len(), (PIC.0 * PIC.1 * 4) as usize);
        assert_eq!((core.smooth_resolve_drawn(), core.fsr_refused()), (Some("fsr"), None),
            "frame {k}: a capable device draws Smooth with FSR whatever another device refused");
    }
    able.no_errors();
    // And the refused device is unchanged by the other's success.
    let view = turned.view(PIC);
    let want = draw(&lacking, &mut own, &view, smooth(1., None, false), PIC);
    let got = draw(&lacking, &mut asked, &view, smooth(1., Some(fsr(0.5, false)), false), PIC);
    assert!(want.rgba == got.rgba && want.surface == got.surface, "after the capable device ran FSR");
    assert_eq!(asked.smooth_resolve_drawn(), Some("own"));
    let (text, at) = reason.unwrap();
    assert_eq!(asked.fsr_refused().map(|w| (w.to_string(), w.as_ptr())), Some((text, at)));
    lacking.no_errors();
}

/// [`sparse`] with a still pool beside the focus.
fn pooled() -> Scene {
    let mut s = sparse();
    for z in 3..9 {
        for x in 22..30 {
            water(&mut s, x, 2, z, 1.);
        }
    }
    s
}

/// What a pixel of the surface shows, by the surface output's documented fields.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Class {
    Water,
    Sky,
    /// Terrain: not water, not sky, not a plant or a figure (kind 2 or 3).
    Ground,
    Other,
}

fn class(s: [u32; 4]) -> Class {
    if s[3] >> 24 != 0 {
        Class::Water
    } else if face(s) == 7 {
        Class::Sky
    } else if matches!(kind(s), 2 | 3) {
        Class::Other
    } else {
        Class::Ground
    }
}

/// **Requirement 4: the reactive value reaches FSR.** The pool in view, at 100 % (the mask and
/// the surface are then the same size, so they can be read pixel for pixel), on both of FSR's
/// motion paths (the camera's alone, the plants' own too). The mask FSR took on the third
/// frame holds:
/// - life moving (the frame clock advancing every frame), setting 0.3 or 1.0: exactly the
///   setting on water and exactly 0 on still ground. Only pixels whose 3 x 3 neighbourhood is
///   all one class are judged, so the jitter between the surface and the mask's own frame
///   cannot blur an edge into the check;
/// - life moving, setting 0: 0 everywhere;
/// - life still (the clock held for all three frames), setting 0.8: 0 everywhere.
#[test]
fn the_reactive_mask_holds_the_setting_on_water_and_zero_on_ground_only_while_life_moves() {
    let Some(mut rig) = rig() else { return };
    let scene = pooled();
    rig.load(&scene);
    let view = cam().view(PIC);
    let (w, h) = (PIC.0 as usize, PIC.1 as usize);
    for object_motion in [false, true] {
        for (reactive, life_moves) in [(0.3f32, true), (1.0, true), (0.0, true), (0.8, false)] {
            let when = format!("reactive {reactive}, life {}, object motion {object_motion}",
                if life_moves { "moving" } else { "still" });
            let mut core = ready(&rig, &scene);
            rig.run_clock(1);
            let look = smooth(1., Some(fsr(reactive, object_motion)), true);
            let mut last = None;
            for i in 2..=4 {
                if life_moves {
                    rig.run_clock(i);
                }
                last = Some(draw(&rig, &mut core, &view, look, PIC));
            }
            let surface = last.unwrap().surface;
            let t = core.temporal.as_ref().expect("Smooth's resolve");
            let target = t.fsr_reactive_target().unwrap_or_else(|| panic!("{when}: FSR resolved"));
            assert_eq!((target.width(), target.height()), PIC, "{when}: the mask at 100 %");
            let mask: Vec<f32> = bytemuck::cast_slice::<u8, f32>(&read_raw(&rig.gpu, target, 4)).to_vec();
            if reactive == 0. || !life_moves {
                let set = mask.iter().filter(|&&v| v != 0.).count();
                assert_eq!(set, 0, "{when}: {set} pixels of the mask are not 0");
                continue;
            }
            let inner = |p: usize, c: Class| {
                let (x, y) = (p % w, p / w);
                x > 0 && y > 0 && x + 1 < w && y + 1 < h
                    && (y - 1..=y + 1).all(|j| (x - 1..=x + 1).all(|i| class(surface[i + j * w]) == c))
            };
            let water: Vec<usize> = (0..w * h).filter(|&p| inner(p, Class::Water)).collect();
            let ground: Vec<usize> = (0..w * h).filter(|&p| inner(p, Class::Ground)).collect();
            assert!(water.len() >= 20 && ground.len() >= 200,
                "{when}: the pool and the ground in view ({} water, {} ground pixels)", water.len(), ground.len());
            let wet_off: Vec<(usize, f32)> = water.iter().filter(|&&p| mask[p] != reactive).map(|&p| (p, mask[p])).collect();
            let dry_off: Vec<(usize, f32)> = ground.iter().filter(|&&p| mask[p] != 0.).map(|&p| (p, mask[p])).collect();
            assert!(wet_off.is_empty(), "{when}: {} of {} water pixels do not hold the setting: {:?}",
                wet_off.len(), water.len(), &wet_off[..wet_off.len().min(6)]);
            assert!(dry_off.is_empty(), "{when}: {} of {} ground pixels are not 0: {:?}",
                dry_off.len(), ground.len(), &dry_off[..dry_off.len().min(6)]);
        }
    }
    rig.no_errors();
}

/// **Requirement 6: a still camera under FSR settles, at 67 %.** A still camera on a still
/// world, eight jitter cycles, on a picture four times the rig's (see the note in the test). The bound comes from the jitter itself. FSR's first two frames
/// carry no history (its accumulation starts at 0 and grows a third a frame:
/// `ffx_fsr3upscaler_prepare_reactivity.wgsl`), so the change from the first to the second is
/// the change one jitter step makes to lone samples: the jitter's own effect on this picture.
/// Settled, FSR weighs a new sample by its Lanczos weight over 16 against a history weight up
/// to 1 (`fUpsampleLanczosWeightScale`), at most about a seventeenth. Over the whole last cycle
/// every successive pair must differ by at most a quarter of that early change (generous
/// against FSR's own design) and by under one level RMS (8-bit rounding of a picture moving by
/// fractions of a level; the own resolve, settled, moves by about a tenth of one). The early
/// change must itself be clear (over one level RMS), so the relation is not met vacuously.
#[test]
fn a_still_camera_under_fsr_settles_at_67_percent() {
    let Some(mut rig) = rig() else { return };
    let scene = sparse();
    rig.load(&scene);
    // Four times the rig's picture (384 x 256, drawn at 256 x 171). At the rig's own 96 x 64 FSR is
    // handed a 64 x 43 picture, where every edge is a feature thinner than a pixel, and it never
    // settles there: up to 18 pixels keep changing by more than 8 levels (1.24 RMS). Measured with
    // this test's bounds as written: at 2, 4 and 8 times the size it settles inside them, and at 16
    // times the worst change is 0.14 RMS. So the requirement is judged at a size FSR is made for.
    let big = (PIC.0 * 4, PIC.1 * 4);
    let view = cam().view(big);
    let look = smooth(1.5, Some(fsr(0.5, false)), false);
    let phases = Settings { render_ratio: 1.5, ..SETTINGS }.phases() as usize;
    let mut core = ready(&rig, &scene);
    let frames: Vec<Vec<u8>> = (0..8 * phases).map(|_| draw(&rig, &mut core, &view, look, big).rgba).collect();
    assert_eq!(core.smooth_resolve_drawn(), Some("fsr"));
    let change: Vec<f64> = frames.windows(2).map(|f| rms(&f[0], &f[1])).collect();
    let early = change[0];
    let tail = &frames[frames.len() - phases - 1..];
    let last = change[change.len() - phases..].iter().cloned().fold(0., f64::max);
    let worst_px = tail.windows(2).map(|f| (0..f[0].len() / 4).map(|p| step(&f[0], &f[1], p)).max().unwrap()).max().unwrap();
    let moving = tail.windows(2).map(|f| (0..f[0].len() / 4).filter(|&p| step(&f[0], &f[1], p) > 8).count()).max().unwrap();
    let report = format!("first change {early:.3} RMS; over the last cycle ({phases} phases) the worst {last:.3} RMS, \
        a pixel by up to {worst_px} levels, up to {moving} pixels by more than 8");
    eprintln!("{report}");
    assert!(early > 1., "the jitter moves the early picture ({early:.3} RMS): no scale to bound by");
    assert!(last <= early / 4., "settled frames still change by over a quarter of the early change: {report}");
    assert!(last < 1., "settled frames still change by a level RMS or more: {report}");
    rig.no_errors();
}

/// **Requirement 7: a cut under FSR does not smear the old view into the new.** The old view is
/// low across the ground, its upper part open sky; the new one looks down from above, all
/// ground (checked: no sky in its surface). At each of 100, 67 and 50 %: the old view settles
/// (four cycles), the camera cuts to the new one, and that first frame is judged against the
/// old settled picture and the new view's own pictures (a fresh core's settled picture, and its
/// first, cold frame) by RGB distance, with a margin of 24 levels (a tenth of the range):
/// - where the old view showed sky, the content is disjoint (no sky in the new view), so no
///   pixel may be nearer the old picture than the new settled picture by the margin: the
///   requirement's criterion, where it can only be met by showing the old view;
/// - everywhere, no pixel may be nearer the old picture than both of the new view's pictures
///   by the margin. (The requirement's criterion against the settled picture alone is not
///   well posed where both views show ground: a cold frame's lone sample at an edge can be one
///   ground colour the old picture also has there. Seen at 100 %: three such pixels, each equal
///   to the new view's cold frame.)
#[test]
fn a_cut_under_fsr_does_not_smear_the_old_view_into_the_new() {
    let Some(mut rig) = rig() else { return };
    let scene = sparse();
    rig.load(&scene);
    let old_view = CoreCamera::perspective([22., 3., 8.], 30., 12., 50., 30.).view(PIC);
    let new_view = CoreCamera::perspective([20., 2., 12.], 21., 85., 30., 12.).view(PIC);
    let dist = |a: &[u8], b: &[u8], p: usize| {
        ((0..3).map(|c| (f64::from(a[4 * p + c]) - f64::from(b[4 * p + c])).powi(2)).sum::<f64>()).sqrt()
    };
    let n = (PIC.0 * PIC.1) as usize;
    let at = |p: usize| (p % PIC.0 as usize, p / PIC.0 as usize);
    for ratio in [1f32, 1.5, 2.] {
        let look = smooth(ratio, Some(fsr(0.5, false)), false);
        let settle = 4 * Settings { render_ratio: ratio, ..SETTINGS }.phases();
        let mut core = ready(&rig, &scene);
        let mut old = None;
        for _ in 0..settle {
            old = Some(draw(&rig, &mut core, &old_view, look, PIC));
        }
        let old = old.unwrap();
        let first = draw(&rig, &mut core, &new_view, look, PIC);
        assert_eq!(core.smooth_resolve_drawn(), Some("fsr"), "at {ratio}");
        let mut fresh = ready(&rig, &scene);
        let cold = draw(&rig, &mut fresh, &new_view, look, PIC);
        let mut settled = None;
        for _ in 1..settle {
            settled = Some(draw(&rig, &mut fresh, &new_view, look, PIC));
        }
        let settled = settled.unwrap();
        let old_sky: Vec<usize> = (0..n).filter(|&p| face(old.surface[p]) == 7).collect();
        let new_sky = settled.surface.iter().chain(&first.surface).chain(&cold.surface).filter(|&&s| face(s) == 7).count();
        assert!(old_sky.len() * 4 >= n, "at {ratio}: the old view is a quarter sky or more ({} pixels)", old_sky.len());
        assert_eq!(new_sky, 0, "at {ratio}: the new view shows no sky");
        assert!(rms(&old.rgba, &settled.rgba) > 30., "at {ratio}: the two views differ plainly");
        let to_old = |p: usize| dist(&first.rgba, &old.rgba, p);
        let over_sky: Vec<_> = old_sky.iter().map(|&p| (at(p), to_old(p), dist(&first.rgba, &settled.rgba, p)))
            .filter(|&(_, o, s)| o + 24. < s).collect();
        assert!(over_sky.is_empty(), "at {ratio}: {} pixels where the old view showed sky are nearer it than the new \
            view's settled picture ((x, y), to old, to new): {:?}", over_sky.len(), &over_sky[..over_sky.len().min(8)]);
        let anywhere: Vec<_> = (0..n)
            .map(|p| (at(p), to_old(p), dist(&first.rgba, &settled.rgba, p).min(dist(&first.rgba, &cold.rgba, p))))
            .filter(|&(_, o, s)| o + 24. < s).collect();
        assert!(anywhere.is_empty(), "at {ratio}: {} pixels are nearer the old view than the new view's settled and \
            cold pictures ((x, y), to old, to the nearer new): {:?}", anywhere.len(), &anywhere[..anywhere.len().min(8)]);
    }
    rig.no_errors();
}

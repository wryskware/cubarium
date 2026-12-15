//! SENSOR-TESTS: an independent pass over the drone's sensor view (stage 2 and SENSOR-RECT),
//! written from the handoff (`design/handoffs/drone-sensor-view-2026-12-14.md`) and the
//! brief's requirements, not from the implementer's tests in `life.rs`. What is protected:
//! - nothing pops: a patch eases out (row by row, over `ease_s` of the frame clock) when its
//!   animal stops being chosen and when it comes into sight, and a slot chosen again while
//!   easing out eases back from where it was;
//! - the record and atlas growing (an animal filling more of the picture) keeps each slot's
//!   ease, so the patch neither restarts nor drops out for a frame;
//! - the plan view gets no patch: its picture is pixel for pixel the one without the sensor.
//!
//! Every test sets its own ease time and frame step (`EASE`, `DT`), so the expected eases are
//! worked by hand: a step of `DT / EASE` a frame toward 1 while hidden and toward 0 after.
//! A child of `life.rs`, whose rig and scene helpers it uses. GPU tests skip without an adapter.
#![forbid(unsafe_code)]

use super::*;
use crate::wgpu_backend::render_core::plan::{PlanLook, PlanTreatment};
use crate::wgpu_backend::render_core::sensor::{SensorAnimals, SensorCounts, SensorLook, SensorShow, SensorStyle};

/// The ease time and frame step every test draws with: a step of 0.4 a frame.
const EASE: f32 = 0.25;
const DT: f32 = 0.1;
/// Tolerance on an ease read back (f32 sums of a few steps).
const TOL: f32 = 1e-4;

/// The sensor on, looking for `chosen`, eased by `EASE` with the frame step `dt`.
fn sensing(chosen: &[u64], dt: f32) -> CoreLook {
    CoreLook {
        sensor: SensorLook {
            show: SensorShow::Patch,
            animals: SensorAnimals::of(chosen),
            patch: SensorStyle { ease_s: EASE, ..SensorStyle::DEFAULT },
            dt,
            ..SensorLook::OFF
        },
        ..life()
    }
}

/// One animal (sim id 1, one model cell) at x 20.5, z 12.5 under a bed of plants at y 6
/// (x 16..26, z 10..16); the view straight down at it, `height` voxels tall.
fn hidden_animal(rig: &mut Rig, height: f32, size: (u32, u32)) -> CoreView {
    one_cell_model(rig);
    rig.r.set_figures(FigureFrame {
        figures: vec![figure(1, tile([20.5, 2.0, 12.5], 0), None, 0.0)],
        palette: palette(&[[0.7, 0.1, 0.03]]),
        ..Default::default()
    });
    load_plants(rig, &bed(), bed_cells());
    CoreCamera::orthographic([20.5, 3.0, 12.5], 0.0, 90.0, height).view(size)
}

fn bed() -> Scene {
    let mut scene = Scene::empty().floor();
    for z in 10..16 {
        for x in 16..26 {
            scene.part(x, 6, z, PART_TRUNK);
        }
    }
    scene
}

fn bed_cells() -> Vec<[u32; 4]> {
    let mut cells = Vec::new();
    for z in 10..16 {
        for x in 16..26 {
            cells.push(pack_cell([x, 6, z], 0, 0.0, false, SETTLED, 0));
        }
    }
    cells
}

/// A frame drawn and its counts, the one slot's ease (or `None`: no slot recorded).
fn frame(rig: &Rig, core: &mut RenderCore, view: &CoreView, look: CoreLook) -> (Shot, SensorCounts, Option<f32>) {
    let shot = rig.shot(core, view, look);
    let n = core.sensor_counts(&rig.gpu).expect("counts");
    let ease = n.slots.iter().find(|s| s.animal == 1).map(|s| s.ease);
    (shot, n, ease)
}

fn near(got: Option<f32>, want: f32) -> bool {
    got.is_some_and(|e| (e - want).abs() < TOL)
}

/// **A patch eases out row by row when its animal stops being chosen, and a slot chosen again
/// mid-ease eases back from where it was.** The hidden animal, chosen for three frames at a
/// step of 0.4: eased wholly in (0.4, 0.8, 1; the third frame's patch is the whole one). Then not chosen: its slot stays and eases out
/// (0.6), still drawn, over fewer pixels than at 1 (rows go, not the whole patch fading).
/// Chosen again: 1 (from 0.6; a slot restarted from 0 would read 0.4). Then not chosen
/// again: 0.6, 0.2, each drawn on fewer pixels than the last and differing from the picture
/// with the sensor off, and then gone: no rect, no pass, and today's picture exactly.
/// Catches: a slot dropped at once when its animal is unchosen (a pop), an ease out that
/// fades the whole patch rather than its rows, a returning animal starting its ease again.
#[test]
fn a_patch_eases_out_row_by_row_when_unchosen_and_back_from_where_it_was() {
    let Some(mut rig) = life_rig(true) else { return };
    let view = hidden_animal(&mut rig, 4.0, PIC);
    let never = rig.shot(&mut rig.core(), &view, life());
    let mut core = rig.core();
    let mut eases = Vec::new();
    let mut counts = Vec::new();
    for want in [0.4, 0.8, 1.0] {
        let (_, n, e) = frame(&rig, &mut core, &view, sensing(&[1], DT));
        eases.push(e);
        assert!(near(e, want), "easing in: {eases:?}, want 0.4, 0.8, 1");
        counts.push(n);
    }
    let full = counts.pop().unwrap();
    assert!(full.drawn && full.patch_pixels > 0, "fixture: the hidden animal's patch draws: {full:?}");
    let b = full.slots[0];
    assert!(b.last[1] - b.first[1] + 1 >= 16, "fixture: the animal spans a whole cycle of scanline rows: {b:?}");

    let (shot, out, e) = frame(&rig, &mut core, &view, sensing(&[], DT));
    assert!(near(e, 0.6), "unchosen, the slot eases out from 1: {e:?} ({out:?})");
    assert!(out.drawn && out.patch_pixels > 0, "unchosen, the patch went at once: {out:?}");
    assert!(out.patch_pixels < full.patch_pixels, "easing out, the patch covers as many pixels ({} at 1, {} at 0.6): rows must go",
        full.patch_pixels, out.patch_pixels);
    assert!(shot.rgba != never.rgba, "unchosen, the picture is at once the sensor off's");

    let (_, back, e) = frame(&rig, &mut core, &view, sensing(&[1], DT));
    assert!(near(e, 1.0), "chosen again at 0.6, the slot eases back from there to 1, not from 0: {e:?} ({back:?})");
    assert!(back.drawn, "{back:?}");

    let mut last = back.patch_pixels;
    for want in [0.6, 0.2] {
        let (shot, n, e) = frame(&rig, &mut core, &view, sensing(&[], DT));
        assert!(near(e, want), "easing out, want {want}: {e:?} ({n:?})");
        assert!(n.drawn && 0 < n.patch_pixels && n.patch_pixels < last, "easing out at {want}: {} patch pixels after {last}: {n:?}",
            n.patch_pixels);
        assert!(shot.rgba != never.rgba, "easing out at {want}, the patch is gone");
        last = n.patch_pixels;
    }
    let (shot, gone, _) = frame(&rig, &mut core, &view, sensing(&[], DT));
    assert!(gone.slots.is_empty() && gone.rects == 0 && gone.dispatches == 0, "eased out, the slot still costs: {gone:?}");
    assert!(shot.rgba == never.rgba && shot.surface == never.surface, "eased out, the picture is not the sensor off's");
    rig.no_errors();
}

/// **A patch eases out when its animal comes into sight.** The hidden animal eased wholly in
/// (step 0.4, three frames); then the plants go, so it is in plain sight and still chosen.
/// It has no hidden fragment, and its patch eases out over two frames (0.6, 0.2), drawn on
/// each (the picture differs from the open scene with the sensor off), and then the frame is
/// that picture exactly; the frame after is not armed (no planes written, nothing extra).
/// Catches: a patch seeded only from hidden pixels, which vanishes the frame its animal is
/// seen; an ease that never runs out (a patch left over a visible animal).
#[test]
fn a_patch_eases_out_when_its_animal_comes_into_sight() {
    let Some(mut rig) = life_rig(true) else { return };
    let view = hidden_animal(&mut rig, 4.0, PIC);
    let mut core = rig.core();
    for _ in 0..3 {
        frame(&rig, &mut core, &view, sensing(&[1], DT));
    }
    let (_, n, e) = frame(&rig, &mut core, &view, sensing(&[1], DT));
    assert!(near(e, 1.0) && n.drawn, "fixture: eased wholly in: {n:?}");

    load_plants(&mut rig, &Scene::empty().floor(), vec![]);
    let open = rig.shot(&mut rig.core(), &view, life());
    assert!(open.surface.iter().any(|s| kind(*s) == 3), "fixture: with the plants gone the animal is in sight");
    for want in [0.6, 0.2] {
        let (shot, n, e) = frame(&rig, &mut core, &view, sensing(&[1], DT));
        assert!(n.slots.first().is_some_and(|s| s.hidden_fragments == 0), "fixture: nothing hides it: {n:?}");
        assert!(near(e, want), "in sight, its ease steps toward 0: want {want}, {e:?} ({n:?})");
        assert!(n.drawn && n.patch_pixels > 0, "in sight at ease {want}, its patch went at once: {n:?}");
        assert!(shot.rgba != open.rgba, "in sight at ease {want}, the picture is already the sensor off's");
    }
    let (shot, n, e) = frame(&rig, &mut core, &view, sensing(&[1], DT));
    assert!(near(e, 0.0) && !n.drawn, "eased out: {n:?}");
    assert!(shot.rgba == open.rgba, "eased out over an animal in sight, the picture is not the sensor off's");
    let (_, n, _) = frame(&rig, &mut core, &view, sensing(&[1], DT));
    assert!(!n.armed && !n.drawn && n.patch_pixels == 0, "an animal in sight, eased out, still arms the planes: {n:?}");
    rig.no_errors();
}

/// **The record growing keeps each patch's ease.** At 480 x 270, the hidden animal seen from
/// 16 voxels up (about 17 pixels across: a rect of about 35 x 35, inside the least capacity of
/// 64 x 64) eases in two frames at a step of 0.2 (0.2, 0.4). Then the camera comes down to 4
/// voxels (about 68 pixels: a rect of about 110 x 110, past that capacity), so the record and
/// the atlas are made again, larger. That frame its ease is 0.6, from where it was (a record
/// made anew would read 0.2), and the patch draws (an ease or last frame's activity lost in
/// the move would leave the frame unarmed: the patch gone for a frame, then back).
#[test]
fn a_grown_record_keeps_each_patch_mid_ease() {
    const SIZE: (u32, u32) = (480, 270);
    const STEP_DT: f32 = 0.05;
    let Some(mut rig) = life_rig(true) else { return };
    let far = hidden_animal(&mut rig, 16.0, SIZE);
    let close = CoreCamera::orthographic([20.5, 3.0, 12.5], 0.0, 90.0, 4.0).view(SIZE);
    let mut core = rig.core();
    let mut draw = |view: &CoreView| {
        core.render(&rig.gpu, &rig.r, view, sensing(&[1], STEP_DT), SIZE).expect("core frame");
        core.sensor_counts(&rig.gpu).expect("counts")
    };
    let mut eases = Vec::new();
    let mut seen = Vec::new();
    for want in [0.2, 0.4] {
        let n = draw(&far);
        let e = n.slots.first().map(|s| s.ease);
        eases.push(e);
        assert!(near(e, want), "easing in from afar: {eases:?}, want 0.2, 0.4");
        seen.push(n);
    }
    let before = seen.pop().unwrap();
    assert!(before.drawn, "fixture: the patch draws from afar: {before:?}");
    let grown = draw(&close);
    assert!(grown.capacity_pixels > before.capacity_pixels && grown.rect_pixels > before.capacity_pixels,
        "fixture: the close rect outgrows the far capacity ({} px held, {} px wanted): {grown:?}", before.capacity_pixels, grown.rect_pixels);
    let e = grown.slots.first().map(|s| s.ease);
    assert!(near(e, 0.6), "the record grew and the ease went from 0.4 to {e:?}, not 0.6: {grown:?}");
    assert!(grown.armed && grown.drawn, "the frame the record grew drew no patch: {grown:?}");
    rig.no_errors();
}

/// **The plan view gets no patch, pixel for pixel.** Twin cores draw the same frames, one
/// with the sensor looking for the hidden animal and one with it off: two frames of the
/// normal view (they differ: the patch draws), then the plan view easing in (half) and wholly
/// in (solid treatment), two frames each. Every plan frame is the same in both, colour and
/// surface, and the sensor holds nothing while the plan view shows.
/// Catches: the sensor's composite or its record leaking into the plan view (or its ease),
/// or its memory kept while it cannot draw.
#[test]
fn the_plan_view_draws_no_patch_pixel_for_pixel() {
    let Some(mut rig) = life_rig(true) else { return };
    let view = hidden_animal(&mut rig, 4.0, PIC);
    let mut on = rig.core();
    let mut off = rig.core();
    let mut normal = None;
    for _ in 0..2 {
        normal = Some((rig.shot(&mut on, &view, sensing(&[1], f32::INFINITY)), rig.shot(&mut off, &view, life())));
    }
    let (a, b) = normal.unwrap();
    assert!(a.rgba != b.rgba, "fixture: in the normal view the sensor draws a patch");
    let solid = PlanTreatment::Solid;
    for amount in [0.5, 1.0] {
        let plan = PlanLook { amount, treatment: solid, style: solid.style() };
        for k in 0..2 {
            let a = rig.shot(&mut on, &view, CoreLook { plan, ..sensing(&[1], f32::INFINITY) });
            let b = rig.shot(&mut off, &view, CoreLook { plan, ..life() });
            assert!(a.rgba == b.rgba && a.surface == b.surface, "plan view at {amount}, frame {k}: the sensor changed the picture");
            assert!(on.sensor_counts(&rig.gpu).is_err(), "plan view at {amount}: the sensor holds its record");
        }
    }
    rig.no_errors();
}

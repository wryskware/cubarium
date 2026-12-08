//! FAR-TESTS (independent): FAR-LOOKS' far cover level against its laws. No device.
//!
//! - **No popping**: at any footprint, a cover level whose shader weight is not zero is kept
//!   by the cull ([`visible_with_far`]), for a brick at one footprint and for one whose sphere
//!   spans several; and the kept levels' weights sum to one, so a brick's cover neither thins
//!   nor doubles anywhere in the crossover.
//! - **Off is today**: with `cover_far_px` 0 the cull is main's three-level rule (written out
//!   here from main's source as the oracle) and the one-voxel level is never kept, and the
//!   shader's base weights are [`weights`].
//! - **On**: below the far band's low end (`FAR_LO_RATIO` of the threshold) only the one-voxel
//!   level is kept; at or past the threshold it is not.
//!
//! The shader's weight is mirrored on the CPU from `rcore_fine.wgsl`'s `rcFineVert`; the test
//! first checks the shader still holds the mirrored lines, so the mirror cannot drift. Its
//! inputs come from a real [`cover_entry`] (its `cast`, `pos.w` and `sway.w`). A few footprints
//! are worked by hand, placed by their relation to the bands so a retune of `BANDS` does not
//! break them (a fixture check says so if it would).
#![forbid(unsafe_code)]

use super::super::meadow::{BANDS, FAR_LO_RATIO, far_band, visible_with_far, weights};
use super::{EntryGpu, Model, cover_entry};
use crate::fine::{Colour, Fill, Grid, ModelSpec};

const WGSL: &str = include_str!("../../../shaders/rcore_fine.wgsl");

/// WGSL's `smoothstep` (its definition, for `lo < hi`).
fn smoothstep(lo: f32, hi: f32, x: f32) -> f32 {
    let t = ((x - lo) / (hi - lo)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// `rcFineVert`'s layered weight for entry `e` at a root `px` pixels a voxel (the lines
/// [`the_shader_holds_the_mirrored_weight`] finds).
fn shader_weight(e: &EntryGpu, px: f32) -> f32 {
    let cast = e.cast;
    let mid = smoothstep(cast[0], cast[1], px);
    let near = smoothstep(cast[2], cast[3], px);
    let far_hi = e.sway[3];
    let far = if far_hi > 0.0 { smoothstep(far_hi * 0.65, far_hi, px) } else { 1.0 };
    let w = e.pos[3];
    let base = if w < 0.25 { near } else if w < 0.5 { mid - near } else { 1.0 - mid };
    if w >= 1.0 { 1.0 - far } else { base * far }
}

/// Main's cull before FAR-LOOKS (`meadow::visible` on main), the oracle for "off is today".
fn main_visible(cell: f32, min_px: f32, max_px: f32) -> bool {
    if cell < 0.25 {
        max_px > BANDS[2]
    } else if cell < 0.5 {
        max_px > BANDS[0] && min_px < BANDS[3]
    } else {
        min_px < BANDS[1]
    }
}

/// A flat 8 x 8 cover brick with the four levels, 0.125 to 1.0.
fn brick() -> Model {
    let m = Model::build(
        &ModelSpec { name: "cover".into(), finest: 0.125, anchor: [0.0; 3], levels: 4, fill: Fill::Ball, rigged: false },
        Grid::from_cells((0..8).flat_map(|x| (0..8).map(move |z| ([x, 0, z], 0u16, 0u8)))),
        vec![Colour { base: [0.2, 0.7, 0.3], emit: None }],
    )
    .unwrap();
    assert_eq!(m.levels.iter().map(|l| l.size).collect::<Vec<_>>(), [0.125, 0.25, 0.5, 1.0], "fixture: the four levels");
    m
}

/// The four levels' entries at threshold `far_px`.
fn entries(m: &Model, far_px: f32) -> Vec<EntryGpu> {
    (0..4u8).map(|level| cover_entry(m, level, [3.0, 2.0, 5.0], false, 900.0, 0, 0, false, 0, far_px)).collect()
}

/// Thresholds below, at and above the bands' edges (and between them), and off.
fn thresholds() -> Vec<f32> {
    let [b0, b1, b2, b3] = BANDS;
    vec![0.0, 1.0, 0.9 * b0, b0, b0 / 0.8, 0.5 * (b0 + b1), b1, b1 / FAR_LO_RATIO, b2, b3, 1.5 * b3]
}

/// Footprints over 0.05 .. 48 px a voxel, with every edge (bands and far band) and a hair
/// either side of it.
fn footprints(far_px: f32) -> Vec<f32> {
    let mut px: Vec<f32> = (1..=960).map(|i| i as f32 * 0.05).collect();
    let [lo, hi] = far_band(far_px);
    for edge in BANDS.into_iter().chain([lo, hi]).filter(|&e| e > 0.0) {
        px.extend([edge * 0.999, edge, edge * 1.001]);
    }
    px
}

#[test]
fn the_shader_holds_the_mirrored_weight() {
    let ratio = format!("{FAR_LO_RATIO}");
    for line in [
        "let mid = smoothstep(e.sunCast.x, e.sunCast.y, px);".to_string(),
        "let near = smoothstep(e.sunCast.z, e.sunCast.w, px);".to_string(),
        "let farHi = e.sway.w;".to_string(),
        format!("let far = select(1.0, smoothstep(farHi * {ratio}, farHi, px), farHi > 0.0);"),
        "let baseWeight = select(select(1.0 - mid, mid - near, e.pos.w < 0.5), near, e.pos.w < 0.25);".to_string(),
        "let weight = select(baseWeight * far, 1.0 - far, e.pos.w >= 1.0);".to_string(),
    ] {
        assert!(WGSL.contains(&line), "rcore_fine.wgsl no longer holds `{line}`: the CPU mirror here (and the cull's far band, FAR_LO_RATIO {ratio}) must follow it");
    }
    // The entry hands the shader the bands, its level's edge and the threshold.
    let m = brick();
    for far_px in [0.0, 4.5] {
        for (level, e) in entries(&m, far_px).iter().enumerate() {
            assert_eq!(e.cast, BANDS);
            assert_eq!(e.pos[3], m.levels[level].size);
            assert_eq!(e.sway[3], far_px);
            assert!(e.sway[2] < -1.5, "a layered entry");
        }
        assert_eq!(far_band(far_px), if far_px > 0.0 { [far_px * FAR_LO_RATIO, far_px] } else { [0.0, 0.0] });
    }
}

/// **Hand-worked weights.** In the middle of the far band the far blend is one half
/// (smoothstep at t = 0.5), so the one-voxel level weighs 0.5 and the rest is the base weights
/// halved: a band wholly below `BANDS[0]` gives the half level 0.5; one wholly between
/// `BANDS[1]` and `BANDS[2]` gives the quarter level 0.5; one straddling `BANDS[0]` splits
/// the other half between quarter and half by `mid`. Off, the base weights are [`weights`] and
/// the one-voxel level weighs nothing.
#[test]
fn hand_worked_weights_in_the_far_band() {
    let m = brick();
    let [b0, b1, b2, _] = BANDS;
    let at = |far_px: f32, px: f32| -> [f32; 4] {
        let e = entries(&m, far_px);
        std::array::from_fn(|k| shader_weight(&e[k], px))
    };
    let close = |got: [f32; 4], want: [f32; 4], what: &str| {
        for k in 0..4 {
            assert!((got[k] - want[k]).abs() < 1e-5, "{what}: level {k}: {got:?} vs {want:?}");
        }
    };
    let middle = |f: f32| 0.5 * (FAR_LO_RATIO * f + f);
    // Wholly below BANDS[0]: F = BANDS[0].
    close(at(b0, middle(b0)), [0.0, 0.0, 0.5, 0.5], "far band below BANDS[0]");
    // Wholly in [BANDS[1], BANDS[2]]: F = BANDS[2], if its low end is past BANDS[1].
    assert!(FAR_LO_RATIO * b2 >= b1, "fixture: the far band at F = BANDS[2] no longer sits past BANDS[1]");
    close(at(b2, middle(b2)), [0.0, 0.5, 0.0, 0.5], "far band between BANDS[1] and BANDS[2]");
    // Straddling BANDS[0]: F = BANDS[0] / 0.7 puts BANDS[0] inside the far band, below its middle.
    let f = b0 / 0.7;
    let px = middle(f);
    assert!(FAR_LO_RATIO * f < b0 && b0 < px && px < b1, "fixture: the straddle");
    let mid = { let t = (px - b0) / (b1 - b0); t * t * (3.0 - 2.0 * t) };
    assert!(mid > 0.01, "fixture: the quarter level has weight here");
    close(at(f, px), [0.0, 0.5 * mid, 0.5 * (1.0 - mid), 0.5], "far band straddling BANDS[0]");
    // Off: the base weights, the far level nothing.
    for px in [0.5 * b0, 0.5 * (b0 + b1), 0.5 * (b1 + b2), b2 + 1.0, 40.0] {
        let [n, md, h] = weights(px);
        close(at(0.0, px), [n, md, h, 0.0], &format!("off at {px}"));
    }
    // On, past the threshold: the base weights unchanged (the far blend is one).
    close(at(b2, b2 * 1.5), { let [n, md, h] = weights(b2 * 1.5); [n, md, h, 0.0] }, "on, nearer than the threshold");
}

/// **No popping, a brick at one footprint.** For each threshold and footprint: every level
/// with a non-zero weight is kept, the kept weights sum to one (each in 0..=1), below the far
/// band's low end only the one-voxel level is kept, at or past the threshold it is not, and
/// off the cull is main's with the one-voxel level never kept.
#[test]
fn a_brick_at_one_footprint_keeps_every_level_it_draws_and_they_sum_to_one() {
    let m = brick();
    for far_px in thresholds() {
        let e = entries(&m, far_px);
        let [lo, hi] = far_band(far_px);
        for px in footprints(far_px) {
            let what = format!("threshold {far_px}, {px} px");
            let mut sum = 0.0;
            for (k, lv) in m.levels.iter().enumerate() {
                let w = shader_weight(&e[k], px);
                let kept = visible_with_far(lv.size, px, px, far_px);
                assert!((-1e-6..=1.0 + 1e-6).contains(&w), "{what}: level {k} weight {w}");
                assert!(w <= 1e-6 || kept, "{what}: level {k} weighs {w} but is culled");
                if kept {
                    sum += w;
                }
                if far_px == 0.0 {
                    let today = lv.size < 1.0 && main_visible(lv.size, px, px);
                    assert_eq!(kept, today, "{what}: level {k} off is not today's cull");
                } else if px < lo * 0.999 {
                    assert_eq!(kept, lv.size >= 1.0, "{what}: below the far band only the one-voxel level is kept (level {k})");
                } else if px >= hi && lv.size >= 1.0 {
                    assert!(!kept, "{what}: the one-voxel level is kept at or past the threshold");
                }
            }
            assert!((sum - 1.0).abs() < 1e-5, "{what}: kept weights sum to {sum}");
        }
    }
}

/// **No popping, a brick whose sphere spans footprints `[a, b]`.** Any level that weighs
/// anything at some footprint in the span is kept, so no root of the brick loses a level
/// it draws; this is the straddle the cull exists for (a near edge and a far edge of one brick
/// either side of the far band, or of a band edge).
#[test]
fn a_brick_spanning_footprints_keeps_every_level_any_of_its_roots_draws() {
    let m = brick();
    for far_px in thresholds() {
        let e = entries(&m, far_px);
        let [lo, hi] = far_band(far_px);
        let edges: Vec<f32> = BANDS.into_iter().chain([lo, hi]).filter(|&x| x > 0.0).collect();
        for a in (0..120).map(|i| 0.1 * 1.05f32.powi(i)) {
            for r in [1.02f32, 1.3, 1.8, 3.0] {
                let b = a * r;
                let mut samples: Vec<f32> = (0..=24).map(|i| a + (b - a) * i as f32 / 24.0).collect();
                samples.extend(edges.iter().flat_map(|&x| [x * 0.999, x * 1.001]).filter(|&x| x > a && x < b));
                for (k, lv) in m.levels.iter().enumerate() {
                    let draws = samples.iter().find(|&&px| shader_weight(&e[k], px) > 1e-6);
                    if let Some(px) = draws {
                        assert!(visible_with_far(lv.size, a, b, far_px),
                            "threshold {far_px}: a brick spanning {a}..{b} px culls level {k}, which weighs {} at {px}",
                            shader_weight(&e[k], *px));
                    }
                }
            }
        }
    }
}

/// **A brick straddling the far band keeps both levels.** Its far edge below the band's low
/// end, its near edge past the threshold: the half level (drawn at the near edge while under
/// `BANDS[1]`) and the one-voxel level (drawn at the far edge) are both kept, for a threshold
/// under `BANDS[1]` and one well past it (where the near edge draws the quarter level).
#[test]
fn a_brick_straddling_the_far_band_keeps_both_sides() {
    let [b0, b1, _, _] = BANDS;
    // Under BANDS[1]: its near edge, 1.2 F, still draws the half level.
    let f = 0.5 * (b0 + b1);
    assert!(1.2 * f < b1, "fixture: the near edge is under BANDS[1]");
    let (a, b) = (0.5 * FAR_LO_RATIO * f, 1.2 * f);
    assert!(visible_with_far(0.5, a, b, f), "the half level is dropped from a straddling brick");
    assert!(visible_with_far(1.0, a, b, f), "the one-voxel level is dropped from a straddling brick");
    // Past BANDS[1]: the quarter level and the one-voxel level.
    let f = 2.0 * b1;
    let (a, b) = (0.5 * FAR_LO_RATIO * f, 1.2 * f);
    assert!(visible_with_far(0.25, a, b, f), "the quarter level is dropped from a straddling brick");
    assert!(visible_with_far(1.0, a, b, f), "the one-voxel level is dropped from a straddling brick");
}

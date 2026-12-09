//! FINE-GLOW-TESTS (independent pass over FINE-GLOW): **a fine plant's glow share eases in and
//! out linearly over the pass's glow fade, and a glowing texel draws `glow x on + (1 - on) x lit
//! pigment`.**
//!
//! Requirement (Wrysk, 2026-12-08, "4 s for both"): the fine model's glow comes on over the far
//! model's fade (`[light] colour_fade_s`, which the stand side hands the pass as
//! `PlantTiming::glow_fade_s`; `cubarium`'s `fine_glow_indep_*` tests check that hand-over),
//! linearly; a glow switched off eases out over the same time; a zero fade switches at once.
//!
//! Oracle, free of the tone map and the light: the candle. A plant's glow `e` is its glowing
//! rows' emit by their shares, times the instance's glow (`PlantMorph::glow`, the candle). With
//! every pigment black, the texel's lit part is nothing, so a change whose new state's glow share
//! is `s` must draw the same picture as the glowing state standing alone with its candle at `s`.
//! A fixture check confirms the black pigment draws black. Then, with lit pigments, a glow that
//! is whole (`on = 1`) must draw the glow alone, whatever the pigments are.
//!
//! The pass's glow fade here is 3 s; the frames give each state's `since` directly.
//! A child of `plant_visibility` (its audit fixture), GPU only; skips without an adapter.
#![forbid(unsafe_code)]

use super::*;
use crate::fine::{Colour, Fill, Grid, Model, ModelSpec};
use crate::wgpu_backend::render_core::fine::{MorphState, PlantMorph, PlantTiming, MORPH_STATES};
use crate::wgpu_backend::render_core::{FineInstance, FinePlace, FineScene};

/// The pass's glow fade, seconds (an explicit test value).
const FADE: f32 = 3.0;
/// The glowing row's emit: moderate, so a whole glow and a half one differ well inside 8 bits.
const EMIT: [f32; 3] = [0.6, 0.4, 0.15];
const BLACK: [f32; 3] = [0.0; 3];
/// Levels (of 255) two frames meant to be the same may differ by: the candle reaches the pass in
/// 16 bits (a share off by under 1e-4), and the 8-bit picture rounds.
const SAME: u8 = 2;

/// One world voxel of finest voxels (an eighth of a voxel), centred on its root cell. Its one
/// colour tuple has two looks: row 0 (`plain`, never glowing) and row 1 (`glowing`, base
/// `glow_base`, emitting [`EMIT`]).
fn block(plain: [f32; 3], glow_base: [f32; 3]) -> Model {
    let cells = (0..8).flat_map(|x| (0..8).flat_map(move |y| (0..8).map(move |z| ([x, y, z], 0u16, 0u8))));
    Model::build(
        &ModelSpec { name: "fine-glow-indep block".into(), finest: 0.125, anchor: [-0.5, 0.0, -0.5], levels: 1, fill: Fill::Ball, rigged: false },
        Grid::from_cells(cells),
        vec![Colour { base: plain, emit: None }, Colour { base: glow_base, emit: Some(EMIT) }],
    )
    .unwrap()
}

fn state(look: u32, since: f32, weight: f32) -> MorphState {
    MorphState { look, weight, model_state: 0, fill: [0; 4], since }
}

/// Look `look` standing alone, its candle at `glow`.
fn standing(look: u32, glow: f32) -> PlantMorph {
    let mut states = [MorphState::default(); MORPH_STATES];
    states[0] = state(look, 1.0e6, 1.0);
    PlantMorph { states, count: 1, stride: 1, thins: false, id: 0x61_0E, top: 1.0, radius: 0.5, glow, handover: 1.0 }
}

/// A change from look `from` to look `to`, `since` seconds in, the colour weights `1 - w`, `w`;
/// the candle steady. Both states hold every voxel (model state 0), so nothing grows or shrinks.
fn change(from: u32, to: u32, since: f32, w: f32) -> PlantMorph {
    let mut states = [MorphState::default(); MORPH_STATES];
    states[0] = state(from, 1.0e6, 1.0 - w);
    states[1] = state(to, since, w);
    PlantMorph { states, count: 2, ..standing(from, 1.0) }
}

fn timing(glow_fade_s: f32) -> PlantTiming {
    PlantTiming { window: 0.0, grow_s: 0.0, jitter: 0.0, centre_out: false, glow_fade_s }
}

struct Glow {
    audit: Audit,
    view: CoreView,
}

impl Glow {
    fn new() -> Option<Glow> {
        let mut audit = Audit::new()?;
        audit.publish(&[stand(wood([20, 4, 10]), 0.0)]);
        let view = perspective([20.5, 4.5, 10.5], 33.0, 24.0, 4.0);
        Some(Glow { audit, view })
    }

    /// The picture's RGBA with the plant drawn from `model` as `morph` under `t`.
    fn draw(&mut self, model: &Model, morph: PlantMorph, t: PlantTiming) -> Vec<u8> {
        let instance = FineInstance { key: 0x0F16, model: 0, place: FinePlace::Grown { root: [20.0, 4.0, 10.0], quarter: 0, plant: Some(0), exponent: 1.0, top: 1.0, morph } };
        self.audit.core.set_fine(&self.audit.rig.gpu, &self.audit.rig.r, Some(FineScene { models: vec![model.clone()], instances: vec![instance], level: Some(0), ..Default::default() })).unwrap();
        self.audit.core.set_fine_plant_timing(t);
        let f = self.audit.frame(&self.view);
        let st = self.audit.core.fine_stats().expect("a fine pass");
        assert_eq!(st.plants_drawn, 1, "the plant is drawn fine ({st:?})");
        // The plant layer's fine samples (kind 6 or 7 in a sample's first word's low bits).
        let fine = f.samples.chunks_exact(8).filter(|w| u32::from_le_bytes(w[..4].try_into().unwrap()) & 7 >= 6).count();
        assert!(fine >= 16, "fixture: the plant shows in the plant layer ({fine} fine samples)");
        // Diagnostics: the mean colour of the pixels holding a fine sample.
        let w = 2 * PIC.0 as usize;
        let mut px: Vec<usize> = f.samples.chunks_exact(8).enumerate().filter(|(_, s)| u32::from_le_bytes(s[..4].try_into().unwrap()) & 7 >= 6).map(|(i, _)| (i / w / 2) * PIC.0 as usize + (i % w) / 2).collect();
        px.dedup();
        let mean: Vec<f32> = (0..3).map(|c| px.iter().map(|&i| f32::from(f.image.rgba[4 * i + c])).sum::<f32>() / px.len().max(1) as f32).collect();
        eprintln!("fine-glow-indep draw: {fine} fine samples, {} pixels, their mean rgb {mean:?}", px.len());
        f.image.rgba
    }
}

/// The largest channel difference between two pictures, and where.
fn worst(a: &[u8], b: &[u8]) -> (u8, usize) {
    a.chunks_exact(4).zip(b.chunks_exact(4)).enumerate().map(|(i, (p, q))| ((0..3).map(|c| p[c].abs_diff(q[c])).max().unwrap(), i)).max().unwrap_or((0, 0))
}

fn same(what: &str, got: &[u8], want: &[u8]) {
    let (d, i) = worst(got, want);
    assert!(d <= SAME, "{what}: pixel {:?} differs by {d} levels ({:?} vs {:?})", (i as u32 % PIC.0, i as u32 / PIC.0), &got[4 * i..4 * i + 3], &want[4 * i..4 * i + 3]);
}

/// **Requirements 1, 3 and 4 on the device: the glow share is `since / fade`, linear, clamped,
/// and whole at once with no fade.** Black pigments, so a change drawn with the new state's
/// share `s` is the glowing look standing with its candle at `s`:
/// - a ripening at 0, 0.75, 1.5, 3 and 6 s of a 3 s fade: shares 0, 1/4, 1/2, 1, 1;
/// - a glow switched off 0.75 s and 1.5 s in: 3/4 and 1/2 of the old glow left;
/// - a zero fade, 0 s in: whole.
/// The colour weights are set against the glow (the new state's at `1 - s`), so a shade that
/// eased the glow by the colour weights is seen. The fixture checks that black draws black, that
/// a whole glow is well apart from none, and that the candle's quarter steps are told apart.
/// Rejects a share read from another word (the window, the grow), eased (smoothstep, squared)
/// rather than linear, not clamped at 1, stalled at 0 with no fade, or an eased-out glow that
/// drops at once.
#[test]
fn fine_glow_indep_the_share_eases_linearly_over_the_fade_in_and_out() {
    let Some(mut g) = Glow::new() else { return };
    let m = block(BLACK, BLACK);
    let dark = g.draw(&m, standing(0, 1.0), timing(FADE));
    let lit = g.draw(&m, standing(1, 1.0), timing(FADE));
    let glow_px: Vec<usize> = (0..dark.len() / 4).filter(|&i| (0..3).any(|c| lit[4 * i + c].abs_diff(dark[4 * i + c]) > 24)).collect();
    assert!(glow_px.len() >= 20, "fixture: a whole glow lights the plant ({} pixels more than 24 levels over no glow)", glow_px.len());
    let candle: Vec<Vec<u8>> = [0.0f32, 0.25, 0.5, 0.75, 1.0].iter().map(|&s| g.draw(&m, standing(1, s), timing(FADE))).collect();
    same("fixture: a candle at 0 draws as the plain look (black pigment adds nothing)", &candle[0], &dark);
    same("fixture: a candle at 1 is the steady glow", &candle[4], &lit);
    for k in 0..4 {
        assert!(worst(&candle[k], &candle[k + 1]).0 > 2 * SAME, "fixture: the candle at {} and {} draw apart", k as f32 / 4.0, (k + 1) as f32 / 4.0);
    }
    for (since, k) in [(0.0f32, 0usize), (0.75, 1), (1.5, 2), (3.0, 4), (6.0, 4)] {
        let s = k as f32 / 4.0;
        let got = g.draw(&m, change(0, 1, since, 1.0 - s), timing(FADE));
        same(&format!("glow coming on, {since} s into a {FADE} s fade: the share is {s}"), &got, &candle[k]);
    }
    for (since, k) in [(0.75f32, 3usize), (1.5, 2)] {
        let got = g.draw(&m, change(1, 0, since, 0.5), timing(FADE));
        same(&format!("glow going off, {since} s into a {FADE} s fade: {} of it left", k as f32 / 4.0), &got, &candle[k]);
    }
    let got = g.draw(&m, change(0, 1, 0.0, 0.0), timing(0.0));
    same("no fade: the glow is whole at once", &got, &candle[4]);
    g.audit.finish();
}

/// **Requirement 5: a whole glow draws the glow alone, not mixed with any pigment** (`on = 1`
/// leaves nothing of the lit pigment), and a glow at no share draws the lit pigment alone. The
/// glowing row's base (a dark seam pigment, or a bright one) and the other state's pigment are
/// varied: standing glowing, and a change 6 s into a 3 s fade with the colour weights half and
/// half, all draw as the glowing look on black. And a change 0 s in (no glow yet) draws as the
/// plain look standing, its glowing row's base unseen when its colour weight is 0. Rejects a glow
/// added on top of the lit pigment, blended with the glowing row's base, or a pigment that shows
/// through a whole glow.
#[test]
fn fine_glow_indep_a_whole_glow_draws_the_glow_alone() {
    let Some(mut g) = Glow::new() else { return };
    let reference = g.draw(&block(BLACK, BLACK), standing(1, 1.0), timing(FADE));
    let seam = [0.08, 0.05, 0.04];
    let bright = [0.85, 0.8, 0.7];
    let pale = [0.7, 0.75, 0.9];
    for (label, plain, glow_base) in [("dark seam pigment", pale, seam), ("bright pigment", pale, bright), ("black plain, bright glowing row", BLACK, bright)] {
        let m = block(plain, glow_base);
        let off = g.draw(&m, standing(0, 1.0), timing(FADE));
        assert!(worst(&off, &reference).0 > 24, "fixture ({label}): the plain look's pigment is seen apart from the glow");
        same(&format!("{label}: standing glowing"), &g.draw(&m, standing(1, 1.0), timing(FADE)), &reference);
        same(&format!("{label}: 6 s into a {FADE} s fade, colours half and half"), &g.draw(&m, change(0, 1, 6.0, 0.5), timing(FADE)), &reference);
        same(&format!("{label}: 0 s into the change, no glow yet, the plain pigment alone"), &g.draw(&m, change(0, 1, 0.0, 0.0), timing(FADE)), &off);
    }
    g.audit.finish();
}

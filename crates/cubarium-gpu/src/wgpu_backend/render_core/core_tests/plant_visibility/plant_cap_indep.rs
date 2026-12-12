//! PLANT-CAP-TESTS (independent pass): **a grown plant the fine pass does not draw is drawn by
//! its coarse cells, through the plant pass's cull, and plants keep their place ahead of other
//! models.** Requirements (the PLANT-CAP brief): a plant is never drawn by nothing (a stand cut
//! by any cap shows its coarse cells, at full cover, not through a hand-over's dither); caps keep
//! the nearest plants first, and plants do not lose their place to animals, buildings or cover.
//!
//! Oracle: the pick. The fixture's front coarse cell (plant 0) stands in front of a rear one
//! (plant 1) on the view's axis, so the front cell's footprint picks plant 0 while its coarse
//! cell is drawn and plant 1 where it is hidden or dithered away. The fine model of plant 0
//! stands elsewhere in view (off the axis), so it never covers the footprint: what the
//! footprint shows is the coarse cell's fate alone. The caps are read from the pass
//! ([`PLANT_ENTRIES`], [`max_entries`]) and the crowds sized from them; nothing pins a value.
//!
//! A child of `plant_visibility` (its audit fixture), GPU only; skips without an adapter.
#![forbid(unsafe_code)]

use super::*;
use crate::fine::{Colour, Fill, Grid, Model, ModelSpec};
use crate::wgpu_backend::render_core::fine::{PLANT_ENTRIES, PlantMorph, max_entries};
use crate::wgpu_backend::render_core::{FineInstance, FinePlace, FineScene};

/// One quarter-voxel cube: the fine model every instance here draws.
fn speck() -> Model {
    Model::build(
        &ModelSpec { name: "plant-cap speck".into(), finest: 0.25, anchor: [0.0; 3], levels: 1, fill: Fill::Ball, rigged: false },
        Grid::from_cells([([0, 0, 0], 0, 0)]),
        vec![Colour { base: [0.1, 0.3, 0.9], emit: None }],
    )
    .unwrap()
}

/// A grown plant of plant-pass slot `slot`, rooted at `root`, `handover` of the way from its
/// coarse cells to its fine model (1: fine alone).
fn grown(key: u64, slot: u32, root: [f32; 3], handover: f32) -> FineInstance {
    FineInstance {
        key,
        model: 0,
        place: FinePlace::Grown { root, quarter: 0, plant: Some(slot), exponent: 1.0, top: 1.0, morph: PlantMorph { handover, ..PlantMorph::standing(0, [0; 4]) } },
    }
}

/// The root (a cell's low corner: the pass places a plant at its middle) of a point `ahead`
/// voxels along the view's axis from the eye and `side` across it, at the eye's height.
fn root_at(view: &CoreView, focus: [f32; 3], ahead: f32, side: f32) -> [f32; 3] {
    let e = view.eye;
    let f = [focus[0] - e[0], 0.0, focus[2] - e[2]];
    let n = (f[0] * f[0] + f[2] * f[2]).sqrt();
    let f = [f[0] / n, 0.0, f[2] / n];
    let across = [f[2], 0.0, -f[0]];
    [e[0] + f[0] * ahead + across[0] * side - 0.5, e[1], e[2] + f[2] * ahead + across[2] * side - 0.5]
}

struct Fixture {
    audit: Audit,
    view: CoreView,
    /// The pixels the front coarse cell (plant 0) covers with the fine pass off.
    footprint: Vec<(u32, u32)>,
    /// Plant 0's fine model's root: in view, off the axis, `FAR` voxels ahead.
    target: [f32; 3],
    /// Where the crowd stands: in view, off the axis the other way, nearer than the target.
    near: [f32; 3],
}

const FOCUS_AT: [f32; 3] = [20.5, 8.5, 11.0];

impl Fixture {
    fn new() -> Option<Fixture> {
        let mut audit = Audit::new()?;
        audit.publish(&[stand(wood([20, 8, 10]), 0.0), stand(wood([20, 8, 11]), 0.0)]);
        let view = perspective(FOCUS_AT, 0.0, 0.0, 10.0);
        audit.core.set_cull_life(true);
        assert!(audit.core.culls_life(&view), "fixture: the plant pass culls this view (its hidden list is used)");
        let off = audit.frame(&view);
        let footprint: Vec<(u32, u32)> = (0..PIC.1).flat_map(|y| (0..PIC.0).map(move |x| (x, y))).filter(|&(x, y)| off.pick_at(x, y) == Some(0)).collect();
        assert!(footprint.contains(&(PIC.0 / 2, PIC.1 / 2)) && footprint.len() >= 9, "fixture: the front cell covers the picture's middle ({} pixels)", footprint.len());
        let target = root_at(&view, FOCUS_AT, 6.0, -2.0);
        let near = root_at(&view, FOCUS_AT, 3.0, 1.5);
        Some(Fixture { audit, view, footprint, target, near })
    }

    /// One frame with `instances` (each at the speck's one level), the pick read back.
    fn frame(&mut self, instances: Vec<FineInstance>) -> Frame {
        let a = &mut self.audit;
        a.core.set_fine(&a.rig.gpu, &a.rig.r, Some(FineScene { models: vec![speck()], instances, level: Some(0), ..Default::default() })).unwrap();
        a.frame(&self.view)
    }

    /// The footprint's pixels that do not pick plant 0 (its coarse cell hidden or dithered).
    fn missing(&self, f: &Frame) -> Vec<(u32, u32)> {
        self.footprint.iter().copied().filter(|&(x, y)| f.pick_at(x, y) != Some(0)).collect()
    }

    /// The footprint's pixels that pick plant 0.
    fn shown(&self, f: &Frame) -> usize {
        self.footprint.len() - self.missing(f).len()
    }
}

/// **A plant past the plant layer's room shows its coarse cells, whole, through the plant
/// pass's cull.** Plant 0 alone is drawn fine (its coarse cell hidden: the footprint shows the
/// rear plant). With [`PLANT_ENTRIES`] grown plants nearer than it (at least one entry each, so
/// the layer's room is full before plant 0's turn) plant 0 is cut, and its coarse cell must
/// show in every footprint pixel. Plant 0 handing over (half its share fine) dithers its coarse
/// cell while it is drawn fine; cut by the same crowd, nothing of it is drawn fine, so its
/// coarse cell must show whole, its dither dropped.
#[test]
fn plant_cap_indep_a_plant_past_the_plant_layers_room_shows_its_whole_coarse_cells() {
    let Some(mut fx) = Fixture::new() else { return };
    let (target, near) = (fx.target, fx.near);
    let crowd = || (0..PLANT_ENTRIES).map(move |k| grown(1000 + u64::from(k), 2 + k, near, 1.0));

    let alone = fx.frame(vec![grown(1, 0, target, 1.0)]);
    let st = fx.audit.core.fine_stats().expect("a fine pass");
    assert!(fx.audit.core.fine_plant_copies(0).is_some(), "fixture: plant 0's fine model is in the fine pass's view");
    assert_eq!(st.plants_drawn, 1, "fixture: plant 0 alone is drawn fine ({st:?})");
    assert_eq!(fx.shown(&alone), 0, "drawn fine: its coarse cell is hidden, the rear plant shows through the whole footprint");

    let cut = fx.frame(crowd().chain([grown(1, 0, target, 1.0)]).collect());
    assert!(fx.audit.core.fine_plant_copies(0).is_some(), "fixture: plant 0 is still a candidate in view");
    let missing = fx.missing(&cut);
    assert!(missing.is_empty(), "plant 0, cut by the plant layer's room, is drawn by nothing at {} of {} footprint pixels: {:?}", missing.len(), fx.footprint.len(), &missing[..missing.len().min(8)]);

    let handing = fx.frame(vec![grown(1, 0, target, 0.5)]);
    assert!(!fx.missing(&handing).is_empty(), "fixture: a plant handing over dithers its coarse cell (the rear plant shows through it somewhere)");

    let cut_handing = fx.frame(crowd().chain([grown(1, 0, target, 0.5)]).collect());
    let missing = fx.missing(&cut_handing);
    assert!(missing.is_empty(), "plant 0, cut while handing over, keeps its hand-over dither: {} of {} footprint pixels show the rear plant: {:?}", missing.len(), fx.footprint.len(), &missing[..missing.len().min(8)]);
    fx.audit.finish();
}

/// **Plants keep their place ahead of nearer models past the fine pass's instance room.** As
/// many free models (animals' and buildings' kind) as the pass's room ([`max_entries`]), all
/// nearer than plant 0's fine model and in view, and plant 0 past them: the requirement keeps
/// the plant drawn fine (its coarse cell hidden) and leaves a free model out instead.
#[test]
fn plant_cap_indep_plants_keep_their_place_ahead_of_nearer_models_past_the_instance_room() {
    let Some(mut fx) = Fixture::new() else { return };
    let (target, near) = (fx.target, fx.near);
    let pos = [near[0] + 0.5, near[1], near[2] + 0.5];
    let others = (0..max_entries()).map(|k| FineInstance { key: 1_000_000 + k as u64, model: 0, place: FinePlace::Free { pos, heading: 0.0 } });
    let f = fx.frame(others.chain([grown(1, 0, target, 1.0)]).collect());
    let st = fx.audit.core.fine_stats().expect("a fine pass");
    assert!(st.dropped >= 1, "fixture: the instances overflow the pass's room ({st:?})");
    assert_eq!(st.plants_drawn, 1, "plant 0 lost its place to nearer free models ({} seen, {} drawn, {} dropped)", st.plants_seen, st.plants_drawn, st.dropped);
    assert_eq!(fx.shown(&f), 0, "plant 0 drawn fine hides its coarse cell");
    fx.audit.finish();
}

/// Look straight at the middle of the quarter-voxel cube. The coarse cell's front
/// face is closer, so it wins any overlap. A gap leaves an empty sample.
fn handover_scene(plants: &[Plant]) -> Option<(Audit, CoreView)> {
    let mut audit = Audit::new()?;
    audit.publish(plants);
    let mut cube = speck();
    for face in &mut cube.levels[0].faces {
        face[1] |= 1 << 28; // visible in PlantMorph::standing's state 0
    }
    let scene = FineScene { models: vec![cube], level: Some(0), ..Default::default() };
    audit.core.set_fine(&audit.rig.gpu, &audit.rig.r, Some(scene)).unwrap();
    Some((audit, perspective([20.625, 8.125, 10.625], 0.0, 0.0, 3.0)))
}

/// One full Bayer period starting at the centre of the 2x sample layer.
/// Face tags 6 and 7 are fine, 0 through 5 coarse.
fn centre_tile(frame: &Frame) -> [String; 4] {
    let (x, y) = (PIC.0 as usize, PIC.1 as usize);
    std::array::from_fn(|row| {
        (0..4).map(|col| {
            let i = (y + row) * (2 * x) + x + col;
            let sample = &frame.samples[8 * i..8 * i + 8];
            if sample == &[0; 8] { '.' } else if sample[0] & 7 >= 6 { 'f' } else { 'c' }
        }).collect()
    })
}

#[test]
fn plant_cap_indep_last_handover_partitions_every_sample_then_clears() {
    // The previous list stopped after 1,365 slots. Every lower slot is also handing over.
    const LAST: u32 = 1365;
    let crowd = (0..LAST).map(|_| stand(wood([22, 8, 10]), 0.0));
    let plants: Vec<_> = crowd.chain([stand(wood([20, 8, 10]), 0.0)]).collect();
    let Some((mut audit, view)) = handover_scene(&plants) else { return };
    let other = |slot, alpha| grown(u64::from(slot), slot, [22.0, 8.0, 10.0], alpha);

    // Rank 7 (column 1, row 3) stays coarse at its centre 7.5/16.
    for (alpha, bottom) in [(0.4687, "cccf"), (0.46875, "cccf"), (0.4688, "cfcf")] {
        let target = grown(u64::from(LAST), LAST, [20.0, 8.0, 10.0], alpha);
        let instances = (0..LAST).map(|slot| other(slot, 0.5)).chain([target]).collect();
        audit.core.set_fine_instances(instances, Default::default(), Some(0));
        let frame = audit.frame(&view);
        assert_eq!(audit.core.fine_stats().unwrap().plants_drawn, LAST + 1);
        assert_eq!(frame.pick_at(PIC.0 / 2, PIC.1 / 2), Some(LAST));
        assert_eq!(centre_tile(&frame), ["fcfc", "cfcf", "fcfc", bottom], "alpha {alpha}");
    }
    audit.core.set_fine_instances(vec![other(0, 1.0)], Default::default(), Some(0));
    let coarse = audit.frame(&view);
    assert_eq!(centre_tile(&coarse), ["cccc"; 4], "stale mask after the last handover");
    audit.finish();
}

#[test]
fn plant_cap_indep_a_departing_tree_stays_visible_without_picking_slot_zero() {
    let Some((mut audit, view)) = handover_scene(&[stand(wood([22, 8, 10]), 0.0)]) else { return };
    let mut old = grown(7, 0, [20.0, 8.0, 10.0], 0.75);
    let FinePlace::Grown { plant, .. } = &mut old.place else { unreachable!() };
    *plant = None;
    audit.core.set_fine_instances(vec![old], Default::default(), Some(0));
    let frame = audit.frame(&view);
    assert!(frame.picked(0), "the new tree in slot 0 must still be pickable");
    assert_eq!(centre_tile(&frame), ["ffff", ".f.f", "ffff", ".f.f"]);
    for y in PIC.1 / 2..PIC.1 / 2 + 2 {
        for x in PIC.0 / 2..PIC.0 / 2 + 2 {
            assert_eq!(frame.pick_at(x, y), None, "the old tree picked a live slot at {x},{y}");
        }
    }
    audit.finish();
}

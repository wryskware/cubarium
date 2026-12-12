//! **FINE-MOVE: the cover bricks' walk.** A cover brick (a layered meadow instance in the
//! ring's base lap, its model settled) is a resident model at a fixed place: what a frame
//! draws of it is the camera's part alone (which laps are in view, the levels its distance
//! shows, how far it is from the eye). Its row ([`CoverRow`]: its tile, its sphere and the
//! sphere its screen bounds take) is kept between frames and made again only when the
//! instance or its model changes ([`super::MeadowGrid::refresh`]); a frame walks the bricks
//! in runs of [`CHUNK`] of the draw order at once on the presenter's helpers, each run into
//! its own lists, joined in the order's order (the frame is the same whatever the threads).
//! An entry is a candidate's (instance, lap, level) until the cap has kept the nearest: only
//! those kept are written out ([`Cands::entry_at`]).

use rustc_hash::FxHashMap;

use super::super::CoreView;
use super::super::camera::transform;
use super::super::layer_b::Need;
use super::{
    copy_shifts, ideal_level, skin_spheres, Cands, FineInstance, FinePick, FinePlace, MeadowGrid, Model,
    InstanceHistory, ModelGpu, ModelSwap, CULL_MARGIN,
};

/// Draw-order positions a run of the walk takes (one helper's share at a time).
pub(super) const CHUNK: usize = 128;

/// **What a cover brick's frames share whatever the camera**: its tile, its model's sphere
/// in the world and the cull radius round it, and the radius of the sphere that bounds its
/// faces on screen ([`skin_spheres`] of no bones). Kept by instance in [`MeadowGrid`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct CoverRow {
    pub(super) centre: [f32; 3],
    /// The lap cull's radius ([`CULL_MARGIN`] past the model's sphere).
    pub(super) r: f32,
    /// The finest level's edge (its screen sphere's corner pad).
    pub(super) edge: f32,
}

impl CoverRow {
    pub(super) fn new(pos: [f32; 3], m: &Model) -> CoverRow {
        let identity = [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]];
        let centre = [0, 1, 2].map(|k| pos[k] + identity[0][k] * m.centre[0] + identity[1][k] * m.centre[1] + identity[2][k] * m.centre[2]);
        // The walk's own: the larger of its model's radius and the arriving one's past their
        // centres' distance (one model, no distance), the margin past it.
        let apart = 0f32;
        CoverRow { centre, r: m.radius.max(apart + m.radius) + CULL_MARGIN, edge: m.levels.first().map_or(0.0, |l| l.size) }
    }
}

/// One cover candidate of a run: its draw key, squared distance from the eye, lap and level.
#[derive(Clone, Copy, Debug)]
pub(super) struct CoverCand {
    pub(super) key: u64,
    pub(super) dist: f32,
    pub(super) lap: u16,
    pub(super) level: u8,
}

/// What the walk made of one draw-order position.
#[derive(Clone, Copy, Debug)]
pub(super) enum CoverOut {
    /// Not a settled cover brick (or its bounds not made yet): the frame's own walk takes it.
    General,
    /// Its tile is out of view on every lap.
    Passed,
    /// Tested on its tile's laps: in view on none.
    Hidden,
    /// In view: the run's lists up to these ends are its own (from the last drawn's ends),
    /// its candidates by level band, and its pick.
    Drawn { cands: u32, spheres: u32, needs: u32, bands: [u32; 4], pick: FinePick },
}

/// One run's lists, kept between frames for their room.
#[derive(Default)]
pub(super) struct CoverChunk {
    pub(super) out: Vec<CoverOut>,
    pub(super) cands: Vec<CoverCand>,
    pub(super) spheres: Vec<([f32; 3], f32)>,
    pub(super) needs: Vec<Need>,
}

/// What a frame's cover walk reads (all shared, nothing written).
pub(super) struct CoverWalk<'a> {
    pub(super) instances: &'a [FineInstance],
    pub(super) models: &'a [Model],
    pub(super) gpu_models: &'a [ModelGpu],
    pub(super) grid: &'a MeadowGrid,
    pub(super) history: &'a FxHashMap<u64, InstanceHistory>,
    pub(super) tile_seen: &'a [u64],
    /// Whether tiles out of view are passed over ([`super::FinePass::tiles`]).
    pub(super) tiles: bool,
    pub(super) view: &'a CoreView,
    pub(super) size: (u32, u32),
    pub(super) lod_size: (u32, u32),
    pub(super) laps: &'a [(i32, i32)],
    pub(super) period: (f32, f32),
    pub(super) wrap_z: bool,
    pub(super) target_px: f32,
    pub(super) eye: [f32; 3],
    /// The layered levels' projection: px * clip w, and the clip w a voxel of depth spans.
    pub(super) focal: f32,
    pub(super) depth_scale: f32,
    /// The side the pixels a voxel spans are measured along ([`super::view_side`]).
    pub(super) side: [f32; 3],
    /// Whether the frame asks for the screen rectangles its faces need.
    pub(super) needs: bool,
    /// Off: every instance walks the general walk ([`super::FinePass::cover_walk`]).
    pub(super) on: bool,
    /// FAR-LOOKS: output pixels per world voxel below which cover bricks switch to 1-voxel blocks (`0` off).
    pub(super) cover_far_px: f32,
}

impl CoverWalk<'_> {
    /// The draw-order positions `order` (one run) into `out`.
    pub(super) fn run(&self, order: &[usize], out: &mut CoverChunk) {
        out.out.clear();
        out.cands.clear();
        out.spheres.clear();
        out.needs.clear();
        let mut shifts: Vec<(usize, f32, f32)> = Vec::new();
        for &index in order {
            let o = self.one(index, out, &mut shifts);
            out.out.push(o);
        }
    }

    fn one(&self, index: usize, out: &mut CoverChunk, in_laps: &mut Vec<(usize, f32, f32)>) -> CoverOut {
        let inst = &self.instances[index];
        if !self.on {
            return CoverOut::General;
        }
        let Some(tile) = self.grid.tile_of(index) else { return CoverOut::General };
        let FinePlace::Meadow { pos, layered: true, .. } = inst.place else { return CoverOut::General };
        let Some(model) = self.models.get(inst.model) else { return CoverOut::General };
        // Settled: the model it shows is its own, nothing fades (a switch walks as before).
        if self.history.get(&inst.key).and_then(|h| h.swap) != Some(ModelSwap::new(inst.model)) {
            return CoverOut::General;
        }
        if self.needs && self.gpu_models.get(inst.model).is_none_or(|g| g.bounds.is_none()) {
            return CoverOut::General;
        }
        let tile_laps = if self.tiles { self.tile_seen[tile as usize] } else { u64::MAX };
        if tile_laps == 0 {
            return CoverOut::Passed;
        }
        let row = &self.grid.rows[index - self.grid.first];
        let (centre, r) = (row.centre, row.r);
        in_laps.clear();
        in_laps.extend(copy_shifts(pos, self.period, self.wrap_z, self.laps).filter(|&(i, dx, dz)| {
            if tile_laps >> i.min(63) & 1 == 0 {
                return false;
            }
            let (x, z) = (centre[0] + dx, centre[2] + dz);
            crate::wgpu_backend::mesh_core::in_view_of(self.view, [x - r, centre[1] - r, z - r], [x + r, centre[1] + r, z + r])
        }));
        if in_laps.is_empty() {
            return CoverOut::Hidden;
        }
        // The pick: the copy the viewer sees nearest (FINE-SEAM) and the level it would ask.
        let (seen_at, anchor_px) = in_laps
            .iter()
            .map(|&(_, dx, dz)| {
                let q = [pos[0] + dx, pos[1], pos[2] + dz];
                (q, super::px_along(self.view, self.lod_size, q, self.side))
            })
            .reduce(|best, c| if c.1 > best.1 { c } else { best })
            .expect("a lap in view");
        let ideal = ideal_level(anchor_px, model.finest, self.target_px);
        let ndc = transform(&self.view.view_proj, seen_at, 1.0);
        let pick = FinePick {
            key: inst.key,
            model: inst.model,
            level: 0,
            ideal,
            px: anchor_px,
            ndc: if ndc[3] > 1e-6 { [ndc[0] / ndc[3], ndc[1] / ndc[3]] } else { [f32::NAN; 2] },
        };
        // Its screen spheres, one a lap (no bones: the model's sphere and the corner pad).
        let identity = [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]];
        for &(_, dx, dz) in in_laps.iter() {
            let base = [pos[0] + dx, pos[1], pos[2] + dz];
            skin_spheres(model.centre, model.radius, identity, base, &[], row.edge, |c, r| out.spheres.push((c, r)));
        }
        if self.needs {
            let bounds = self.gpu_models[inst.model].bounds.as_ref().expect("bounds checked");
            let shape = bounds[0].project(self.view, identity, None, 0.0);
            for &(_, dx, dz) in in_laps.iter() {
                out.needs.push(shape.screen(self.view, self.size, [pos[0] + dx, pos[1], pos[2] + dz]));
            }
        }
        let mut bands = [0u32; 4];
        for &(lap, dx, dz) in in_laps.iter() {
            let p = [centre[0] + dx, centre[1], centre[2] + dz];
            let depth = transform(&self.view.view_proj, p, 1.0)[3];
            let span = r * self.depth_scale;
            let min_px = self.focal / (depth + span).max(1e-5);
            let max_px = self.focal / (depth - span).max(1e-5);
            let dist = super::eye_dist2(self.eye, p);
            for (level, lv) in model.levels.iter().enumerate() {
                if !super::super::meadow::visible_with_far(lv.size, min_px, max_px, self.cover_far_px) {
                    continue;
                }
                bands[super::band(lv.size)] += 1;
                out.cands.push(CoverCand { key: Cands::pack((inst.model, level as u8, false)), dist, lap: lap as u16, level: level as u8 });
            }
        }
        CoverOut::Drawn { cands: out.cands.len() as u32, spheres: out.spheres.len() as u32, needs: out.needs.len() as u32, bands, pick }
    }
}

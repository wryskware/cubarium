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

use super::super::CoreView;
use super::super::camera::transform;
use super::super::layer_b::Need;
use super::super::vine_bounds::ProjectedBox;
use super::{
    ideal_level, px_from_clip, skin_spheres, Cands, FineInstance, FinePick, FinePlace, MeadowGrid, Model,
    Histories, ModelSwap, CULL_MARGIN,
};

/// Draw-order positions a run of the walk takes (one helper's share at a time).
pub(super) const CHUNK: usize = 128;

/// Visit only the laps marked by the tile, in draw order. Bit 63 also stands
/// for every later lap. With tile culling off the mask has all bits set.
fn marked_laps(mut mask: u64, count: usize) -> impl Iterator<Item = usize> {
    let end = if mask >> 63 != 0 { count } else { 64 };
    std::iter::from_fn(move || {
        if mask == 0 { return None; }
        let i = mask.trailing_zeros() as usize;
        mask &= mask - 1;
        (i < count).then_some(i)
    }).chain(64..end)
}

/// **What a cover brick's frames share whatever the camera**: its tile, its model's sphere
/// in the world and the cull radius round it, and the radius of the sphere that bounds its
/// faces on screen ([`skin_spheres`] of no bones). Kept by instance in [`MeadowGrid`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct CoverRow {
    pub(super) centre: [f32; 3],
    /// The lap cull's radius ([`CULL_MARGIN`] past the model's sphere).
    pub(super) r: f32,
    /// The unposed screen sphere's radius, including its finest level's corner pad.
    screen_r: f32,
}

impl CoverRow {
    pub(super) fn new(pos: [f32; 3], m: &Model) -> CoverRow {
        let identity = [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]];
        let edge = m.levels.first().map_or(0.0, |l| l.size);
        let mut row = CoverRow { r: m.radius + CULL_MARGIN, ..Default::default() };
        skin_spheres(m.centre, m.radius, identity, pos, &[], edge, |centre, r| {
            row.centre = centre;
            row.screen_r = r;
        });
        row
    }
}

/// A layered patch draws several grids together. Its bone bytes encode blade
/// heights, never joints. Bound the nonempty grids, including the coarse ones
/// whose caps can extend past the finest grid. Use the lap cull's margin for
/// wind, cap widening and the retreat of the blades toward their roots.
pub(super) fn project_patch(view: &CoreView, model: &Model) -> ProjectedBox {
    let mut lo = [f32::INFINITY; 3];
    let mut hi = [f32::NEG_INFINITY; 3];
    for level in &model.levels {
        if level.faces.is_empty() { continue; }
        for k in 0..3 {
            lo[k] = lo[k].min(level.origin[k]);
            hi[k] = hi[k].max(level.origin[k] + level.size * level.dims[k] as f32);
        }
    }
    if lo[0] > hi[0] { return ProjectedBox::Empty; }
    ProjectedBox::Corners(std::array::from_fn(|corner| {
        let p = [0, 1, 2].map(|i| {
            if corner & (1 << i) == 0 { lo[i] - CULL_MARGIN }
            else if i == 1 { hi[i] }
            else { hi[i] + CULL_MARGIN }
        });
        transform(&view.view_proj, p, 0.0)
    }))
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
    /// Not a settled cover brick: the frame's own walk takes it.
    General,
    /// Its tile is out of view on every lap.
    Passed,
    /// Tested on its tile's laps: in view on none.
    Hidden,
    /// In view: the run's lists up to these ends are its own (from the last drawn's ends),
    /// its candidates by level band, and its pick.
    Drawn { cands: u32, spheres: u32, bands: [u32; 4], pick: FinePick },
}

/// One run's lists, kept between frames for their room.
#[derive(Default)]
pub(super) struct CoverChunk {
    pub(super) out: Vec<CoverOut>,
    pub(super) cands: Vec<CoverCand>,
    pub(super) spheres: Vec<([f32; 3], f32)>,
    /// When requested, one rectangle per sphere in the same order.
    pub(super) needs: Vec<Need>,
}

/// What a frame's cover walk reads (all shared, nothing written).
pub(super) struct CoverWalk<'a> {
    pub(super) instances: &'a [FineInstance],
    pub(super) models: &'a [Model],
    pub(super) grid: &'a MeadowGrid,
    pub(super) tile_seen: &'a [u64],
    /// Whether tiles out of view are passed over ([`super::FinePass::tiles`]).
    pub(super) tiles: bool,
    /// FINE-BOOKS C4: the view's planes, widened by the list's guard ([`super::GuardPlanes`]).
    pub(super) planes: &'a super::GuardPlanes<'a>,
    pub(super) size: (u32, u32),
    pub(super) lod_size: (u32, u32),
    /// Every patch admitted by MeadowGrid lies in the base lap. It can
    /// use the tile test's shifts directly, with no per-patch wrapping.
    pub(super) shifts: &'a [(f32, f32)],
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
    /// A patch in a model transition needs the general walk.
    pub(super) fn settled(&self, history: &Histories, index: usize) -> bool {
        history.at(index).swap == Some(ModelSwap::new(self.instances[index].model))
    }

    /// Kept in scene order like the grid rows, even when some patches are changing models.
    pub(super) fn snapshot(&self, history: &Histories, flags: &mut Vec<bool>) {
        use rayon::prelude::*;
        (self.grid.first..self.instances.len()).into_par_iter().with_min_len(CHUNK)
            .map(|i| self.settled(history, i)).collect_into_vec(flags);
    }

    pub(super) fn parallel(&self, order: &[usize], chunks: &mut [CoverChunk], settled: impl Fn(usize) -> bool + Sync) {
        use rayon::prelude::*;
        order.par_chunks(CHUNK).zip(chunks.par_iter_mut()).for_each(|(o, c)| self.run(o, c, &settled));
    }

    /// The draw-order positions `order` (one run) into `out`.
    pub(super) fn run(&self, order: &[usize], out: &mut CoverChunk, settled: impl Fn(usize) -> bool) {
        out.out.clear();
        out.cands.clear();
        out.spheres.clear();
        out.needs.clear();
        for &index in order {
            let o = self.one(index, out, &settled);
            out.out.push(o);
        }
    }

    fn one(&self, index: usize, out: &mut CoverChunk, settled: &impl Fn(usize) -> bool) -> CoverOut {
        let inst = &self.instances[index];
        if !self.on {
            return CoverOut::General;
        }
        let Some(tile) = self.grid.tile_of(index) else { return CoverOut::General };
        let FinePlace::Meadow { pos, layered: true, .. } = inst.place else { return CoverOut::General };
        let Some(model) = self.models.get(inst.model) else { return CoverOut::General };
        // Settled: the model it shows is its own, nothing fades (a switch walks as before).
        if !settled(index) {
            return CoverOut::General;
        }
        let tile_laps = if self.tiles { self.tile_seen[tile as usize] } else { u64::MAX };
        if tile_laps == 0 {
            return CoverOut::Passed;
        }
        let row = &self.grid.rows[index - self.grid.first];
        let (centre, r) = (row.centre, row.r);
        // FINE-BOOKS C4: a guard camera's depth of any point of the sphere is within the
        // guard's pad of the list camera's (zero exact), so its band of levels is within this.
        let span = r * self.depth_scale;
        let mut bands = [0u32; 4];
        let mut nearest = None;
        let mut shape = None;
        let view = self.planes.view;
        for lap in marked_laps(tile_laps, self.shifts.len()) {
            let (dx, dz) = self.shifts[lap];
            let (x, y, z) = (centre[0] + dx, centre[1], centre[2] + dz);
            if !self.planes.in_view([x - r, y - r, z - r], [x + r, y + r, z + r]) {
                continue;
            }
            // FINE-SEAM: keep the anchor with the most pixels per voxel,
            // retaining the first lap on ties and its clip position for picking.
            let base = [pos[0] + dx, pos[1], pos[2] + dz];
            let clip = transform(&view.view_proj, base, 1.0);
            let px = px_from_clip(view, self.lod_size, base, self.side, clip);
            if nearest.is_none_or(|(_, best)| px > best) {
                nearest = Some((clip, px));
            }
            // As in skin_spheres, add the model offset after moving the base
            // onto this lap. The cull and distance instead shift the centre.
            let screen = [0, 1, 2].map(|k| base[k] + model.centre[k]);
            out.spheres.push((screen, row.screen_r));
            if self.needs {
                let shape = shape.get_or_insert_with(|| project_patch(view, model));
                out.needs.push(shape.screen(view, self.size, base));
            }
            let p = [x, y, z];
            let depth = transform(&view.view_proj, p, 1.0)[3];
            let pad = self.planes.sphere_pad(p, r);
            let span = if pad == 0.0 { span } else { span + pad * self.depth_scale };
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
        let Some((ndc, anchor_px)) = nearest else { return CoverOut::Hidden };
        let ideal = ideal_level(anchor_px, model.finest, self.target_px);
        let pick = FinePick {
            key: inst.key,
            model: inst.model,
            level: 0,
            ideal,
            px: anchor_px,
            ndc: if ndc[3] > 1e-6 { [ndc[0] / ndc[3], ndc[1] / ndc[3]] } else { [f32::NAN; 2] },
        };
        CoverOut::Drawn { cands: out.cands.len() as u32, spheres: out.spheres.len() as u32, bands, pick }
    }
}

#[test]
fn cover_walk_follows_tile_bits_including_the_shared_last_bit() {
    let seen = (1 << 3) | (1 << 24) | (1 << 63);
    assert!(marked_laps(seen, 67).eq([3, 24, 63, 64, 65, 66]));
    assert!(marked_laps(seen, 63).eq([3, 24]));
    assert!(marked_laps(u64::MAX, 5).eq(0..5));
    assert!(marked_laps(u64::MAX, 0).next().is_none());
}

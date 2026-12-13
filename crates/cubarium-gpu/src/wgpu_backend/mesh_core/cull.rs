//! CPU-only column culling. Parents reject work; children retain the original order.
use super::*;

const SIDE: u32 = 4;

#[derive(Clone, Copy)]
struct Bounds {
    lo: [f32; 3],
    hi: [f32; 3],
}

#[derive(Default)]
pub(super) struct Cull {
    pub(super) sun: SunCull,
    pub(super) out: Draws,
    gargs: Vec<[u32; 5]>,
    bounds: Vec<Bounds>,
    visible: Vec<bool>,
    key: Option<([u32; 3], u32)>,
}

/// The chunks whose bounds can project onto the map's receiver tiles, per lap.
/// A slot can move in the vertex pool or gain a new mesh without moving its box.
/// Only entering or leaving the list of nonempty slots changes the selection.
#[derive(Default)]
pub(super) struct SunCull {
    key: Option<(SunFrame, u32)>,
    live: Vec<u32>,
    ends: Vec<usize>,
    casters: Vec<u32>,
}

impl SunCull {
    pub(super) fn select(
        &mut self, world: [u32; 3], dims: [u32; 3], slots: &[Slot],
        frame: &SunFrame, top: u32, vp: &Mat4,
    ) {
        // The mesh owns this list and its fixed dimensions. The sun frame
        // determines vp, laps and receiver axes, even when the eye turns.
        let live = || slots.iter().enumerate().filter_map(|(i, s)| (s.quads > 0).then_some(i as u32));
        if self.key.as_ref().is_some_and(|(prev, cut)| *cut == top && prev == frame)
            && self.live.iter().copied().eq(live())
        {
            return;
        }
        self.key = Some((frame.clone(), top));
        self.live.clear();
        self.live.extend(live());
        self.ends.clear();
        self.casters.clear();
        let [nx, ny, _] = dims;
        for &(x, z) in &frame.laps {
            let dx = x as f32 * world[0] as f32;
            let dz = z as f32 * world[2] as f32;
            for &i in &self.live {
                let y = (i % ny) * CHUNK;
                if y >= top { continue; }
                let lo = [
                    dx + ((i / ny % nx) * CHUNK) as f32,
                    y as f32,
                    dz + ((i / (ny * nx)) * CHUNK) as f32,
                ];
                let hi = lo.map(|v| v + CHUNK as f32);
                if frame.reaches(lo, hi) && in_view(vp, lo, hi) {
                    self.casters.push(i);
                }
            }
            self.ends.push(self.casters.len());
        }
    }

    pub(super) fn lap(&self, i: usize) -> &[u32] {
        let start = if i == 0 { 0 } else { self.ends[i - 1] };
        &self.casters[start..self.ends[i]]
    }
}

impl Cull {
    fn bounds(&mut self, world: [u32; 3], top: u32) {
        // Today's children span y=0..top even when their mesh is empty. Remeshing
        // cannot change these boxes; only the slice height (or world size) can.
        if self.key == Some((world, top)) {
            return;
        }
        self.key = Some((world, top));
        self.bounds.clear();
        let [w, _, d] = world;
        let nx = w.div_ceil(CHUNK);
        let nz = d.div_ceil(CHUNK);
        for gz in (0..nz).step_by(SIDE as usize) {
            for gx in (0..nx).step_by(SIDE as usize) {
                // The union of the same endpoints the child tests use, including
                // partial groups on worlds that are not a multiple of four chunks.
                self.bounds.push(Bounds {
                    lo: [(gx * CHUNK) as f32, 0.0, (gz * CHUNK) as f32],
                    hi: [
                        ((gx + SIDE).min(nx) * CHUNK).min(w) as f32,
                        top as f32,
                        ((gz + SIDE).min(nz) * CHUNK).min(d) as f32,
                    ],
                });
            }
        }
        self.visible.resize(self.bounds.len(), false);
    }

    pub(super) fn draws(
        &mut self,
        world: [u32; 3],
        c: [u32; 3],
        slots: &[Slot],
        wrap_z: bool,
        view: &CoreView,
        top: u32,
        glyphs: bool,
    ) {
        self.bounds(world, top);
        let [w, _, d] = world;
        let wf = w as f32;
        let levels = top.div_ceil(CHUNK).min(c[1]);
        let out = &mut self.out;
        out.laps.clear();
        out.glyph_laps.clear();
        out.args.clear();
        out.quads = 0;
        let gargs = &mut self.gargs;
        gargs.clear();
        let dims = [wf, top as f32, d as f32];
        let laps = laps_2d(view, dims, wrap_z, 0.0);
        let groups_x = c[0].div_ceil(SIDE);
        for (lap, lz) in laps.in_view(view, dims, 0.0) {
            let dx = lap as f32 * wf;
            let dz = lz as f32 * d as f32;
            let entry = lap_entry(wrap_z, lap, lz);
            let (first, gfirst) = (out.args.len(), gargs.len());
            for (b, visible) in self.bounds.iter().zip(&mut self.visible) {
                *visible = super::in_view_of(
                    view,
                    [dx + b.lo[0], b.lo[1], dz + b.lo[2]],
                    [dx + b.hi[0], b.hi[1], dz + b.hi[2]],
                );
            }
            // Keep cz/cx/cy order: visiting all 16 children of each parent in
            // succession would reorder rows and alter adjacent-slot merging.
            for cz in 0..c[2] {
                let z0 = dz + (cz * CHUNK) as f32;
                let z1 = dz + ((cz + 1) * CHUNK).min(d) as f32;
                for gx in 0..groups_x {
                    if !self.visible[((cz / SIDE) * groups_x + gx) as usize] {
                        continue;
                    }
                    for cx in gx * SIDE..((gx + 1) * SIDE).min(c[0]) {
                        let x0 = dx + (cx * CHUNK) as f32;
                        let x1 = dx + ((cx + 1) * CHUNK).min(w) as f32;
                        // VIEW-DISTANCE: a column wholly past the full haze is sky: not drawn.
                        if !super::in_view_of(view, [x0, 0.0, z0], [x1, top as f32, z1])
                            || !super::haze_reach(view, [x0, 0.0, z0], [x1, top as f32, z1])
                        {
                            continue;
                        }
                        for cy in 0..levels {
                            let s = slots[((cz * c[0] + cx) * c[1] + cy) as usize];
                            if s.quads > 0 {
                                out.quads += u64::from(s.quads);
                                push_draw(&mut out.args, first, s.base, s.quads);
                            }
                            if glyphs && s.glyphs > 0 {
                                out.quads += u64::from(s.glyphs);
                                push_draw(gargs, gfirst, s.base + 4 * s.quads, s.glyphs);
                            }
                        }
                    }
                }
            }
            if out.args.len() > first {
                out.laps
                    .push((entry, first as u32, (out.args.len() - first) as u32));
            }
            if gargs.len() > gfirst {
                out.glyph_laps
                    .push((entry, gfirst as u32, (gargs.len() - gfirst) as u32));
            }
        }
        let n = out.args.len() as u32;
        for l in &mut out.glyph_laps {
            l.1 += n;
        }
        out.args.extend_from_slice(gargs);
    }

    pub(super) fn cpu_heap_bytes(&self, path: &str, visit: &mut crate::memory::Visitor<'_>) {
        crate::memory::vec(visit, &format!("{path}.cull.laps"), &self.out.laps);
        crate::memory::vec(
            visit,
            &format!("{path}.cull.glyph_laps"),
            &self.out.glyph_laps,
        );
        crate::memory::vec(visit, &format!("{path}.cull.args"), &self.out.args);
        crate::memory::vec(visit, &format!("{path}.cull.gargs"), &self.gargs);
        crate::memory::vec(visit, &format!("{path}.cull.bounds"), &self.bounds);
        crate::memory::vec(visit, &format!("{path}.cull.visible"), &self.visible);
        let sun = &self.sun;
        crate::memory::vec(visit, &format!("{path}.cull.sun.live"), &sun.live);
        crate::memory::vec(visit, &format!("{path}.cull.sun.ends"), &sun.ends);
        crate::memory::vec(visit, &format!("{path}.cull.sun.casters"), &sun.casters);
        if let Some((frame, _)) = &sun.key {
            crate::memory::vec(visit, &format!("{path}.cull.sun.laps"), &frame.laps);
            if let Some((xs, zs)) = &frame.receiver_axes {
                crate::memory::vec(visit, &format!("{path}.cull.sun.x"), xs);
                crate::memory::vec(visit, &format!("{path}.cull.sun.z"), zs);
            }
        }
    }
}

#[cfg(test)]
#[path = "cull_tests.rs"]
mod tests;

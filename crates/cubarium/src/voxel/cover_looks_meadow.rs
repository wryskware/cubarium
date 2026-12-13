//! Painted springturf. The substrate and the sickles sample one field at the
//! support face. AG-8 carries that field through two broader clump silhouettes.
use super::{Cell, CoverLook, Env, FaceIn, Level, Neighbours, blend, face_hash, mix, step, unit};
use super::patch_field::{Contrast, PatchField};
use cubarium_voxel_flora::Species;

#[derive(Clone, Copy, Debug)]
pub struct Meadow {
    /// COVER-MERGE: the shared octave colour sampler with the grass's own wavelengths
    /// (world voxels), amplitudes (zero omits an octave), wrap and smooth contrast.
    pub field: PatchField,
    /// AG-8 carries the full crown into two coarser, authored silhouettes.
    pub layered: bool,
}

pub static PAINTED: Meadow = Meadow {
    field: PatchField { scales: [32.0, 9.0, 2.5], weights: [0.52, 0.34, 0.14], periods: [0; 2], contrast: Contrast::Smooth },
    layered: false,
};

pub static LAYERED: Meadow = Meadow {
    layered: true, field: PatchField { weights: [0.45, 0.32, 0.23], ..PAINTED.field }
};

impl Meadow {
    fn octave(&self, p: [f32; 2], scale: f32, octave: usize) -> f32 {
        self.field.octave(p, scale, octave)
    }

    pub fn field(&self, x: f32, z: f32) -> f32 {
        self.field.field(x, z)
    }

    /// COVER-CHURN: **what a face's drawing reads of its place alone**: the patch field at
    /// the face's middle, the fine octave there and the habit octave. Made once for a face
    /// that stays; the `_with` drawings draw from it what the plain ones draw.
    pub fn noise(&self, site: cubarium_voxel_flora::Site) -> [f32; 3] {
        let p = [site.x as f32 + 0.5, site.z as f32 + 0.5];
        [self.field(p[0], p[1]), self.octave(p, self.field.scales[2], 2), self.octave(p, 5.5, 1)]
    }

    fn paint(&self, f: &FaceIn, noise: &[f32; 3]) -> (f32, u32) {
        let field = noise[0];
        let rgb = if f.cured {
            step(f.colours.straw, -0.54 + 0.60 * field)
        } else {
            blend(f.colours.wood, f.colours.crown, 0.17 + 0.77 * field)
        };
        let rgb = if self.layered && !f.cured {
            // The fine patches pull toward the species' greener heart or bluer wood.
            let fine = noise[1] - 0.5;
            let amplitude = self.field.weights[2] / self.field.weights.iter().sum::<f32>().max(1e-6);
            blend(rgb, if fine > 0.0 { f.colours.heart } else { f.colours.wood },
                (fine.abs() * amplitude * 2.2).min(0.4))
        } else { rgb };
        (field, rgb)
    }

    // A grazed crown retreats into its rhizome. Shed, dormant leaves retain a standing straw rank.
    fn stock(f: &FaceIn) -> f32 {
        let leaf = if f.cured { 0.54 + 0.46 * f.fill } else { f.fill };
        f.size.clamp(0.0, 1.0).powf(0.25) * (0.12 + 0.88 * leaf.clamp(0.0, 1.0))
    }

    /// A split quarter-voxel crown at mid distance, a single half-voxel tuft
    /// in the denser patches at far, or a one-voxel block at very far range (`scale == 1`).
    /// All grow from the same root as the sickles.
    pub fn clump(&self, f: &FaceIn, scale: i32, out: &mut Vec<Cell>) {
        self.clump_with(f, scale, &self.noise(f.site), out);
    }

    /// [`Meadow::clump`] from the face's [`Meadow::noise`].
    pub fn clump_with(&self, f: &FaceIn, scale: i32, noise: &[f32; 3], out: &mut Vec<Cell>) {
        debug_assert!(matches!(scale, 1 | 2 | 4));
        if f.cover <= 0.0 || f.size <= 0.0 { return; }
        let seed = face_hash(f.site, 709);
        let rank = unit(mix(seed ^ 0x652c));
        let stock = Self::stock(f);
        let density = f.cover * stock;
        let (field, paint) = self.paint(f, noise);
        let habit = noise[2];
        let root = [2 + (seed % 4) as i32, 2 + ((seed >> 8) % 4) as i32];
        let tip = if f.cured { f.colours.straw } else { f.colours.heart };
        let height = stock * f.cover.sqrt() * (0.65 + 0.36 * habit + 0.15 * unit(mix(seed)));
        let mid = scale == 4;
        // One coarse cap covers several fine leaves, including their darker
        // roots and the spaces between tips. Give it their average colour.
        let tip_share = if mid { 0.12 } else { 0.05 };
        let cap = blend(paint, tip, tip_share * (0.7 + 0.3 * field));
        if scale == 1 {
            if 0.08 + rank * 1.36 >= density { return; }
            let rgb = blend(step(paint, -0.14), cap, 0.75);
            out.push(Cell { at: [0, 0, 0], rgb });
            return;
        }
        let columns = if mid { 2 } else { 1 };
        let turn = ((seed >> 13) & 3) as usize;
        let sides = [(1,0), (0,1), (-1,0), (0,-1)];
        for j in 0..columns {
            let threshold = if mid { rank * 0.85 + 0.12 * j as f32 } else { 0.08 + rank * 1.36 };
            if threshold >= density { continue; }
            let (dx, dz) = if j == 0 { (0,0) } else { sides[(turn+j-1) % 4] };
            let x = (root[0] * scale / 8 + dx).clamp(0, scale-1);
            let z = (root[1] * scale / 8 + dz).clamp(0, scale-1);
            let tiers = (height * scale as f32 * (1.0 - j as f32 * 0.43)).ceil() as i32;
            for y in 0..tiers {
                let t = (y as f32 + 0.5) / tiers as f32;
                let rgb = blend(step(paint, -0.14), cap, t);
                out.push(Cell { at: [x,y,z], rgb });
            }
        }
    }

    /// sRGB in the low bytes and the terrain mix in the high byte. Zero leaves the support alone.
    pub fn ground(&self, f: &FaceIn) -> u32 {
        self.ground_with(f, &self.noise(f.site))
    }

    /// [`Meadow::ground`] from the face's [`Meadow::noise`].
    pub fn ground_with(&self, f: &FaceIn, noise: &[f32; 3]) -> u32 {
        if f.cover <= 0.0 || f.size <= 0.0 { return 0; }
        let (field, rgb) = self.paint(f, noise);
        let stock = Self::stock(f);
        let amount = f.cover.clamp(0.0, 1.0) * stock * (0.55 + 0.43 * field);
        let alpha = (amount * 255.0).round() as u32;
        if alpha == 0 { 0 } else { rgb | (alpha << 24) }
    }
}

impl CoverLook for Meadow {
    fn name(&self) -> &'static str { if self.layered { "AG-8" } else { "AG-7" } }
    fn title(&self) -> &'static str { "Painted sickles" }
    fn species(&self) -> &'static [Species] { &[Species::Springturf] }
    fn meadow(&self) -> Option<&Meadow> { Some(self) }

    fn cells(&self, f: &FaceIn, _: &Neighbours, level: Level, _: &Env<'_>, out: &mut Vec<Cell>) {
        if level == Level::Mid { return; }
        self.cells_with(f, &self.noise(f.site), out);
    }
}

impl Meadow {
    /// [`CoverLook::cells`] at [`Level::Near`] from the face's [`Meadow::noise`].
    pub fn cells_with(&self, f: &FaceIn, noise: &[f32; 3], out: &mut Vec<Cell>) {
        if f.cover <= 0.0 || f.size <= 0.0 { return; }
        let (field, paint) = self.paint(f, noise);
        let stock = Self::stock(f);
        let density = f.cover * stock.sqrt();
        let seed = face_hash(f.site, 709);
        let root = [2 + (seed % 4) as i32, 2 + ((seed >> 8) % 4) as i32];
        let dirs = [(1,0), (0,1), (-1,0), (0,-1)];
        let turn = (seed >> 13) as usize & 3;
        let tip = if f.cured { step(f.colours.straw, 0.18) } else { f.colours.heart };
        let colours = [
            step(paint, -0.30), paint,
            blend(paint, if f.cured { f.colours.straw } else { f.colours.crown }, 0.35),
            blend(paint, tip, 0.26 + 0.16 * field),
        ];
        let habit = noise[2];
        // Neighbouring roots in one crown retreat together. Some grazed faces open
        // completely while a few retain a clutch of short leaves.
        let clump_rank = unit(mix(seed ^ 0x652c));
        for i in 0..4 {
            let blade = mix(seed ^ i as u64);
            let blade_rank = (i as f32 + unit(blade)) / 4.0;
            if 0.68 * clump_rank + 0.32 * blade_rank >= density { continue; }
            let (dx, dz) = dirs[(turn + i) % 4];
            // Uneven cut lengths break the four matching petals on grazed crowns.
            let cut = if self.layered && !f.cured {
                (1.0 - f.fill.clamp(0.0, 1.0)) * (1.0 - unit(mix(blade ^ 0x513))) * 3.4
            } else { 0.0 };
            let height = (stock * f.cover.sqrt() * (4.5 + 4.0 * habit + 2.0 * unit(mix(blade))) - cut).ceil().max(1.0) as i32;
            for y in 0..height {
                let reach = 1 + y / 3;
                let x = root[0] + dx * reach;
                let z = root[1] + dz * reach;
                let rgb = colours[(4 * y / height) as usize];
                out.push(Cell { at: [x,y,z], rgb });
                // Join the inside of each outward step to the previous tier by a face.
                if y > 0 && y % 3 == 0 {
                    out.push(Cell { at: [x-dx,y,z-dz], rgb });
                }
                if y >= 2 && y + 1 < height {
                    out.push(Cell { at: [x-dz,y,z+dx], rgb });
                }
                if y + 1 == height && height >= 5 {
                    out.push(Cell { at: [x+dx,y,z+dz], rgb: colours[3] });
                    out.push(Cell { at: [x+dx,y-1,z+dz], rgb: colours[2] });
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::voxel::cover_looks::Colours;
    use cubarium_voxel_flora::Site;

    #[test]
    fn drifts_join_at_bricks_and_wrapped_world_edges() {
        // Deliberately incommensurate periods, including a world smaller than a broad drift.
        for setting in [PAINTED, LAYERED] {
            let m = Meadow { field: PatchField { periods: [73, 23], ..setting.field }, ..setting };
            check_wrapped_field(&m);
        }
    }

    fn check_wrapped_field(m: &Meadow) {
        for x in [0.0, 8.0, 16.0, 73.0] {
            for z in [0.0, 8.0, 23.0] {
                let s = m.field(x, z);
                assert_eq!(s, m.field(x + 73.0, z - 23.0));
                assert!((s - m.field(x - 0.001, z + 0.001)).abs() < 0.005);
                assert_eq!(s, m.field(x, z));
            }
        }
    }

    #[test]
    fn four_full_sickles_are_face_connected_to_their_roots_in_every_colour_setting() {
        use std::collections::HashSet;
        let f = FaceIn { site: Site { x: 13, y: 9, z: 2 }, species: Species::Springturf,
            cover: 1.0, fill: 1.0, size: 1.0, cured: false, stripped: false,
            moisture: 1.0, defence: 0.0, parcel: 0.0, colours: Colours { wood: 1, crown: 2, heart: 3, straw: 4 } };
        let positions = |m: Meadow| {
            let mut cells = Vec::new();
            m.cells(&f, &Neighbours::alone(), Level::Near, &Env::default(), &mut cells);
            cells.into_iter().map(|c| c.at).collect::<HashSet<_>>()
        };
        let mut remaining = positions(PAINTED);
        assert_eq!(remaining, positions(LAYERED));
        assert_eq!(remaining, positions(Meadow { field: PatchField { weights: [0.0; 3], ..PAINTED.field }, ..PAINTED }));
        let mut todo: Vec<_> = remaining.iter().copied().filter(|p| p[1] == 0).collect();
        assert_eq!(todo.len(), 4);
        while let Some(p) = todo.pop() {
            if remaining.remove(&p) {
                for axis in 0..3 {
                    for delta in [-1, 1] {
                        let mut next = p;
                        next[axis] += delta;
                        if remaining.contains(&next) { todo.push(next); }
                    }
                }
            }
        }
        assert!(remaining.is_empty());
    }

    #[test]
    fn stock_never_shortens_a_clump_or_hides_a_stem_at_any_scale() {
        let mut f = FaceIn { site: Site { x: 4, y: 7, z: 12 }, species: Species::Springturf,
            cover: 1.0, fill: 1.0, size: 1.0, moisture: 1.0, cured: false, stripped: false,
            defence: 0.0, parcel: 0.0, colours: Colours { wood: 1, crown: 2, heart: 3, straw: 4 } };
        for scale in [2,4,8] {
            let mut occupied = false;
            for x in 0..16 {
                f.site.x = x;
                for axis in 0..3 {
                    (f.cover, f.size, f.fill) = (1.0, 1.0, 1.0);
                    let mut previous = (0,0);
                    for k in 0..=20 {
                        let v = k as f32 / 20.0;
                        match axis { 0 => f.cover = v, 1 => f.size = v, _ => f.fill = v }
                        let mut c = Vec::new();
                        if scale == 8 { LAYERED.cells(&f, &Neighbours::alone(), Level::Near, &Env::default(), &mut c); }
                        else { LAYERED.clump(&f, scale, &mut c); }
                        let next = (c.iter().map(|c| c.at[1]+1).max().unwrap_or(0), c.iter().filter(|c| c.at[1]==0).count());
                        assert!(next.0 >= previous.0 && next.1 >= previous.1);
                        if k == 0 && axis != 2 { assert!(c.is_empty()); }
                        previous = next;
                    }
                    occupied |= previous.0 > 0;
                }
            }
            assert!(occupied);
        }
    }

    #[test]
    fn stock_adds_blades_and_height_and_bare_faces_draw_nothing() {
        let mut f = FaceIn { site: Site { x: 4, y: 7, z: 12 }, species: Species::Springturf,
            cover: 1.0, fill: 1.0, size: 1.0, moisture: 1.0, cured: false, stripped: false,
            defence: 0.0, parcel: 0.0, colours: Colours { wood: 1, crown: 2, heart: 3, straw: 4 } };
        let cells = |f: &FaceIn, level| {
            let mut out = Vec::new();
            PAINTED.cells(f, &Neighbours::alone(), level, &Env::default(), &mut out);
            out
        };
        for axis in 0..3 {
            (f.cover, f.fill, f.size) = (1.0, 1.0, 1.0);
            let mut prev = (0, 0, 0);
            for k in 0..=100 {
                let v = k as f32 / 100.0;
                match axis { 0 => f.cover = v, 1 => f.fill = v, _ => f.size = v }
                let c = cells(&f, Level::Near);
                let next = (c.iter().filter(|c| c.at[1] == 0).count(),
                    c.iter().map(|c| c.at[1]+1).max().unwrap_or(0), PAINTED.ground(&f) >> 24);
                assert!(next.0 >= prev.0 && next.1 >= prev.1 && next.2 >= prev.2);
                if k == 0 && axis != 1 { assert!(c.is_empty() && PAINTED.ground(&f) == 0); }
                prev = next;
            }
            assert!(prev.0 > 1 && prev.1 > 2);
            assert!(cells(&f, Level::Mid).is_empty());
        }
    }
}

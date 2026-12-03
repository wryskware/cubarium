//! Second springturf specimens. A living or cured stand occupies the same ground.
//! The coarse tuft samples the colour and habit of the same colony as its fine leaves.
use super::{Cell, CoverLook, Env, FaceIn, Level, Neighbours, blend, face_hash, grass::gc_patch, step, unit};
use cubarium_voxel_flora::Species;

#[derive(Clone, Copy)]
enum Sward { Sickle, Fountain, Shingle }

pub(super) static LOOKS: &[&dyn CoverLook] = &[&Sward::Sickle, &Sward::Fountain, &Sward::Shingle];

/// Turn the common drawing frame toward a covered neighbour at a thinning edge.
/// Within a meadow the handedness changes in patches, with individual variation.
fn turn(f: &FaceIn, n: &Neighbours, habit: u32) -> u32 {
    let neighbour = |x: usize, z: usize| {
        if n.rise[z][x].abs_diff(0) <= 1 { n.cover[z][x] } else { 0.0 }
    };
    let dx = neighbour(2, 1) - neighbour(0, 1);
    let dz = neighbour(1, 2) - neighbour(1, 0);
    if f.cover < 1.0 && dx.abs().max(dz.abs()) > 0.1 {
        if dx.abs() > dz.abs() { if dx > 0.0 { 0 } else { 2 } }
        else if dz > 0.0 { 1 } else { 3 }
    } else { habit % 4 }
}

struct Turf<'a> {
    out: &'a mut Vec<Cell>,
    rotation: u32,
    offset: [i32; 2],
    // The occupied span in each row, biased toward the nearest covered neighbour.
    span: [(i32, i32); 8],
    body: u32,
    blade: u32,
    tip: u32,
}

impl Turf<'_> {
    fn put(&mut self, u: i32, y: i32, v: i32, rgb: u32) {
        let (u, v) = (u + self.offset[0], v + self.offset[1]);
        if !(0..8).contains(&v) { return; }
        let (lo, hi) = self.span[v as usize];
        if !(lo..hi).contains(&u) { return; }
        let (x, z) = match self.rotation {
            0 => (u, v), 1 => (7 - v, u), 2 => (7 - u, 7 - v), _ => (v, 7 - u),
        };
        self.out.push(Cell { at: [x, y, z], rgb });
    }

    /// Two narrow leaves fold back at unequal heights. Blades in a swath share their lean.
    fn sickles(&mut self, h: i32, seed: u64) {
        for (root, row, height) in [
            (((seed >> 9) % 3) as i32, (seed % 4) as i32, h),
            (2 + ((seed >> 12) % 2) as i32, 4 + ((seed >> 15) % 3) as i32, (h * 2 / 3).max(1)),
        ] {
            for y in 1..=height {
                let bend = (y - 1) * 3 / height.max(3);
                self.put(root + bend, y, row, if y <= height / 2 { self.body } else { self.blade });
                if y < height { self.put(root + bend + 1, y, row, self.blade); }
            }
            if height >= 4 {
                let end = root + (height - 1) * 3 / height + 1;
                self.put(end, height, row, self.tip);
                self.put(end, height - 1, row + 1, self.tip);
            }
        }
    }

    /// A central fold opens into three diverging points: a little grass fountain.
    fn fountain(&mut self, h: i32, seed: u64) {
        let x = 2 + (seed % 4) as i32;
        let z = 1 + ((seed >> 9) % 4) as i32;
        for (i, (dx, dz)) in [(1, 0), (-1, 0), (0, 1)].into_iter().enumerate() {
            let height = (h - i as i32).max(1);
            for y in 1..=height {
                let spread = 1 + 3 * (y - 1) / height.max(2);
                let rgb = if y == height { self.tip } else if i == 1 || y <= height / 2 { self.body } else { self.blade };
                self.put(x + dx * spread, y, z + dz * spread, rgb);
                if height >= 4 && y <= height / 2 {
                    self.put(x + dx * spread + dz, y, z + dz * spread - dx, self.blade);
                }
            }
        }
    }

    /// Two staggered, spoon-shaped leaves. Broad blades roof over the mat in steps;
    /// only the leading lip narrows to a point.
    fn shingles(&mut self, h: i32, seed: u64) {
        let stagger = ((seed >> 8) % 3) as i32;
        for (u, row, length) in [(stagger, 1 + (seed & 1) as i32, 6 - stagger / 2),
                                 (1, 5 + ((seed >> 3) & 1) as i32, 4 + ((seed >> 16) % 3) as i32)] {
            for i in 0..length {
                let height = 1 + i * (h - 1).min(4) / (length - 1);
                let breadth = if i < 2 || i + 1 == length { 0 } else { 1 };
                for dv in -breadth..=breadth {
                    let rgb = if dv == 0 && i >= length / 2 { self.tip } else { self.blade };
                    self.put(u + i, height, row + dv, rgb);
                    if height > 1 { self.put(u + i, height - 1, row + dv, self.body); }
                }
            }
        }
    }
}

impl CoverLook for Sward {
    fn name(&self) -> &'static str {
        match self { Self::Sickle => "AG-4", Self::Fountain => "AG-5", Self::Shingle => "AG-6" }
    }
    fn title(&self) -> &'static str {
        match self { Self::Sickle => "Sickle blades", Self::Fountain => "Fountain tussocks", Self::Shingle => "Shingle fronds" }
    }
    fn species(&self) -> &'static [Species] { &[Species::Springturf] }

    fn cells(&self, f: &FaceIn, n: &Neighbours, level: Level, _: &Env<'_>, out: &mut Vec<Cell>) {
        if f.cover <= 0.0 { return; }
        let x = f.site.x as f32 + 0.5;
        let z = f.site.z as f32 + 0.5;
        let seed = face_hash(f.site, 419);
        let broad = gc_patch(x, z);
        // Long bent swaths; compact tall tussocks; low overlapping shoals.
        let patch = match self {
            Self::Sickle => 0.83 * gc_patch(x * 0.44 + z * 0.19, z * 1.35 + broad * 5.0) + 0.17 * gc_patch(x * 1.5, z * 2.0),
            Self::Fountain => gc_patch(x * 2.15 + z * 0.95 + broad * 6.0, z * 1.8 - x * 0.91),
            Self::Shingle => {
                let folds = gc_patch(x * 1.33 - z * 0.73, z * 1.21 + broad * 7.0);
                (0.60 * (2.0 * folds - 1.0).abs() + 0.40 * broad).clamp(0.0, 1.0)
            }
        };
        let growth = if f.cured {
            0.66 + 0.34 * f.fill
        } else if f.stripped { 0.0 } else { f.fill.sqrt() };
        let vigour = growth * (0.6 + 0.4 * f.size.sqrt());
        let height = match self {
            Self::Sickle => 1.0 + vigour * (3.4 + 3.4 * patch + 1.4 * unit(seed)),
            Self::Fountain => 1.0 + vigour * (1.5 + 9.0 * patch * patch),
            Self::Shingle => 1.0 + vigour * (1.4 + 3.5 * patch),
        }.round() as i32;
        let light = match self {
            Self::Sickle => 0.37 + 0.50 * patch,
            Self::Fountain => 0.27 + 0.64 * patch,
            Self::Shingle => 0.40 + 0.44 * patch,
        };
        let body = if f.cured {
            step(f.colours.straw, -0.53 + 0.48 * light)
        } else {
            blend(f.colours.wood, f.colours.crown, light * (0.80 + 0.16 * vigour))
        };
        let leaf = if f.cured { f.colours.straw } else { f.colours.crown };
        let blade = blend(body, leaf, 0.09 + 0.31 * vigour);
        let glint = if f.cured { step(leaf, 0.12) } else { f.colours.heart };
        let tip = blend(blade, glint, vigour * if f.parcel >= 1.0 { 0.21 } else { 0.10 });

        if level == Level::Mid {
            // A coherent patch boundary at world-voxel resolution. Full cover always passes.
            let fringe = 0.12 + 0.76 * gc_patch(x * 3.0, z * 3.0) + 0.12 * unit(seed);
            if f.cover < 1.0 {
                let adjacent = [(1, 0), (1, 2), (0, 1), (2, 1)].into_iter().map(|(i, j)| {
                    if n.rise[j][i].abs_diff(0) <= 1 { n.cover[j][i] } else { 0.0 }
                }).sum::<f32>() * 0.25;
                if f.cover + (adjacent - f.cover) * f.cover * (1.0 - f.cover) <= fringe { return; }
            }
            let crown = blend(body, blade, match self { Self::Sickle => 0.29, Self::Fountain => 0.24, Self::Shingle => 0.48 });
            out.push(Cell { at: [0, 0, 0], rgb: crown });
            if height >= 10 { out.push(Cell { at: [0, 1, 0], rgb: crown }); }
            return;
        }

        let individual_turn = match self { Self::Sickle => seed % 3 == 0, Self::Fountain => true, Self::Shingle => seed % 5 < 3 };
        let rotation = turn(f, n, if individual_turn { (seed >> 20) as u32 } else { (4.0 * broad) as u32 });
        let width = 8.0 * f.cover.sqrt();
        let centre = 4.0 + (unit(seed) - 0.5) * (8.0 - width);
        let span = std::array::from_fn(|row| {
            let edge = (row as f32 + 0.5 - centre).abs();
            if edge >= 0.5 * width { return (0, 0); }
            let taper = 0.75 * (2.0 * edge / width).powi(2) * (1.0 - f.cover);
            ((8.0 - width + taper).round() as i32, 8)
        });
        let mut turf = Turf { out, rotation, offset: [0, 0], span, body, blade, tip };
        for v in 0..8 {
            let (lo, hi) = span[v as usize];
            for u in lo..hi { turf.put(u, 0, v, body); }
        }
        turf.offset = [(4.0 - width * 0.5).round() as i32, (centre - 4.0).round() as i32];
        match self {
            Self::Sickle => turf.sickles(height, seed),
            Self::Fountain => turf.fountain(height, seed),
            Self::Shingle => turf.shingles(height, seed),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::voxel::cover_looks::Colours;
    use cubarium_voxel_flora::Site;
    use std::collections::HashSet;

    fn specimen(out: &mut Vec<Cell>) -> Turf<'_> {
        Turf { out, rotation: 0, offset: [0, 0], span: [(0, 8); 8], body: 1, blade: 2, tip: 3 }
    }

    #[test]
    fn a_sickle_turns_down_one_eighth_beyond_its_high_tip() {
        let mut cells = Vec::new();
        specimen(&mut cells).sickles(6, 0);
        assert!(cells.contains(&Cell { at: [3, 6, 0], rgb: 3 }));
        assert!(cells.contains(&Cell { at: [3, 5, 1], rgb: 3 }));
    }

    #[test]
    fn a_fountain_parts_in_three_directions_around_its_root() {
        let mut cells = Vec::new();
        specimen(&mut cells).fountain(6, 1);
        let tips: Vec<_> = cells.iter().filter(|c| c.rgb == 3).map(|c| c.at).collect();
        assert_eq!(tips, [[6, 6, 1], [0, 5, 1], [3, 4, 4]]);
    }

    #[test]
    fn a_shingle_has_a_broad_shoulder_and_a_single_raised_nose() {
        let mut cells = Vec::new();
        specimen(&mut cells).shingles(4, 0);
        assert!(cells.contains(&Cell { at: [4, 3, 0], rgb: 2 }));
        assert!(cells.contains(&Cell { at: [5, 4, 1], rgb: 3 }));
        assert!(!cells.iter().any(|c| c.at == [5, 4, 0]));
    }

    #[test]
    fn full_swards_keep_their_ground_when_grazed_or_cured() {
        for look in LOOKS {
            for (fill, stripped, cured) in [(1.0, false, false), (0.0, true, false), (0.2, true, true)] {
                let f = FaceIn {
                    site: Site { x: 3, y: 2, z: 1 }, species: Species::Springturf,
                    fill, stripped, cured, cover: 1.0, size: 1.0, moisture: 0.0, defence: 0.0, parcel: 1.0,
                    colours: Colours { wood: 1, crown: 2, heart: 3, straw: 4 },
                };
                let mut cells = Vec::new();
                look.cells(&f, &Neighbours::alone(), Level::Near, &Env::default(), &mut cells);
                let mut roots = HashSet::new();
                for Cell { at: [x, y, z], .. } in &cells {
                    assert!(*y >= 0 && (0..8).contains(x) && (0..8).contains(z));
                    if *y == 0 { roots.insert((x, z)); }
                }
                assert!(roots.len() >= 56, "{} has exposed ground at full cover", look.name());
                let top = cells.iter().map(|c| c.at[1]).max().unwrap();
                if cured { assert!(top > 1, "standing straw"); }
                if stripped && !cured { assert!(top <= 1, "cropped lawn"); }
            }
        }
    }
}

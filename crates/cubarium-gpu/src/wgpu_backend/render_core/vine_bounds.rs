//! Conservative bounds of the geometry submitted to the animal raster this frame.
//! Keep them in model space until the draw's actual bone rows and lap are known.
use super::CoreView;
use super::layer_b::{Cover, Need};
use crate::{figures::FigureVoxel, fine::Level};
use std::collections::BTreeMap;

type Point = [f32; 3];
type Bone = [[f32; 4]; 3];

#[derive(Clone, Copy)]
struct Bounds {
    lo: Point,
    hi: Point,
}

impl Bounds {
    fn point(p: Point) -> Self {
        Self { lo: p, hi: p }
    }

    fn include(&mut self, b: Self) {
        for i in 0..3 {
            self.lo[i] = self.lo[i].min(b.lo[i]);
            self.hi[i] = self.hi[i].max(b.hi[i]);
        }
    }

    fn pad(self, d: Point) -> Self {
        Self {
            lo: std::array::from_fn(|i| self.lo[i] - d[i]),
            hi: std::array::from_fn(|i| self.hi[i] + d[i]),
        }
    }

    /// Affine image, bounded in the destination axes. Each signed coefficient
    /// selects the end of the input interval contributing to each extremum.
    fn moved(self, rows: &Bone) -> Self {
        let mut lo = rows.map(|r| r[3]);
        let mut hi = lo;
        for i in 0..3 {
            for j in 0..3 {
                let a = rows[i][j] * self.lo[j];
                let b = rows[i][j] * self.hi[j];
                lo[i] += a.min(b);
                hi[i] += a.max(b);
            }
        }
        Self { lo, hi }
    }
}

/// Clip-space offsets shared by all wrap copies of this posed draw.
pub(super) enum ProjectedBox {
    Corners([[f32; 4]; 8]),
    Empty,
    Full,
}

impl ProjectedBox {
    pub fn screen(&self, view: &CoreView, size: (u32, u32), base: Point) -> Need {
        match self {
            Self::Full => Need::Full,
            Self::Empty => Need::None,
            Self::Corners(offsets) => {
                let origin = super::camera::transform(&view.view_proj, base, 1.0);
                let mut cover = Cover::new(size);
                cover.clip_box(offsets.map(|q| std::array::from_fn(|i| origin[i] + q[i])));
                cover.need()
            }
        }
    }
}

pub(super) struct ModelBounds {
    baked: Option<Bounds>,
    bones: BTreeMap<u8, Bounds>,
    /// After skinning, the widening shader keeps each face within this distance
    /// of its blended centre along each posed model axis.
    skin_pad: f32,
    valid: bool,
}

impl ModelBounds {
    fn new() -> Self {
        Self {
            baked: None,
            bones: BTreeMap::new(),
            skin_pad: 0.0,
            valid: true,
        }
    }

    fn bone(&mut self, k: u8, b: Bounds) {
        self.bones
            .entry(k)
            .and_modify(|old| old.include(b))
            .or_insert(b);
    }

    fn baked(&mut self, b: Bounds) {
        if let Some(hull) = &mut self.baked {
            hull.include(b);
        } else {
            self.baked = Some(b);
        }
    }

    pub fn coarse(cells: &[FigureVoxel]) -> Self {
        let mut model = Self::new();
        for cell in cells {
            let [x, y, z] = cell.offset().map(f32::from);
            let b = Bounds {
                lo: [x - 0.5, y, z - 0.5],
                hi: [x + 0.5, y + 1.0, z + 0.5],
            };
            model.baked(b);
            model.bone(cell.bone(), b);
        }
        model
    }

    pub fn fine(level: &Level) -> Self {
        let mut model = Self::new();
        for (i, &[word, flags]) in level.faces.iter().enumerate() {
            let lo = crate::fine::word_voxel(word).map(|v| v as f32);
            let lo = std::array::from_fn(|k| level.origin[k] + lo[k] * level.size);
            let b = Bounds {
                lo,
                hi: lo.map(|v| v + level.size),
            };
            model.baked(b);
            if let Some(skin) = level.skin.get(i) {
                let weights = skin[1].to_le_bytes();
                // A normalized blend is in the hull of its joint-transformed centres.
                model.valid &= weights.iter().map(|&w| u32::from(w)).sum::<u32>() == 255;
                let centre = Bounds::point(lo.map(|v| v + 0.5 * level.size));
                for (joint, weight) in skin[0].to_le_bytes().into_iter().zip(weights) {
                    if weight != 0 {
                        model.bone(joint, centre);
                    }
                }
                model.skin_pad = 1.5 * level.size;
            } else {
                model.bone(((flags >> 12) & 63) as u8, b);
            }
        }
        model
    }

    pub fn project(
        &self,
        view: &CoreView,
        axes: [Point; 3],
        pose: Option<&[Bone]>,
        settle: f32,
    ) -> ProjectedBox {
        let pad = [0.0, settle, 0.0];
        let bounds = if let Some(rows) = pose {
            if !self.valid {
                return ProjectedBox::Full;
            }
            let mut hull: Option<Bounds> = None;
            for (&joint, b) in &self.bones {
                let Some(row) = rows.get(usize::from(joint)) else {
                    return ProjectedBox::Full;
                };
                let b = b.pad(pad).moved(row);
                hull.get_or_insert(b).include(b);
            }
            hull.map(|b| b.pad([self.skin_pad; 3]))
        } else {
            self.baked.map(|b| b.pad(pad))
        };
        let Some(b) = bounds else {
            return ProjectedBox::Empty;
        };
        // The projected oriented box is tighter than a world-axis box around a
        // turned model. A lap changes only its translation.
        ProjectedBox::Corners(std::array::from_fn(|corner| {
            let local = [0, 1, 2].map(|k| {
                if corner & (1 << k) == 0 {
                    b.lo[k]
                } else {
                    b.hi[k]
                }
            });
            let world = [0, 1, 2]
                .map(|i| axes[0][i] * local[0] + axes[1][i] * local[1] + axes[2][i] * local[2]);
            super::camera::transform(&view.view_proj, world, 0.0)
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wgpu_backend::render_core::CoreCamera;

    #[test]
    fn vine_skin_bounds_include_a_blended_centre_and_a_widened_rotated_face() {
        let level = Level {
            size: 1.,
            origin: [-0.5; 3],
            dims: [1; 3],
            voxels: 1,
            faces: vec![[0; 2]],
            skin: vec![[0x0100, 0x7f80, 0, 0]],
            quads: Vec::new(),
        };
        let model = ModelBounds::fine(&level);
        let size = (120, 120);
        let view = CoreCamera::orthographic([0.; 3], 0., 0., 12.).view(size);
        let rows = [
            [[1., 0., 0., -3.], [0., 1., 0., 0.], [0., 0., 1., 0.]],
            [[1., 0., 0., 3.], [0., 1., 0., 0.], [0., 0., 1., 0.]],
        ];
        let axes = [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]];
        let Need::Rect([left, top, right, bottom]) = model
            .project(&view, axes, Some(&rows), 0.)
            .screen(&view, size, [0.; 3])
        else {
            panic!("two visible joints give a finite bound")
        };
        // The joints straddle x=0. A face stretched to twice its width can
        // reach one model unit above/below their blended centre (10 px/unit).
        assert!(left < 60 && right > 60 && top <= 50 && bottom > 70);
    }

    #[test]
    fn vine_bounds_follow_the_occupied_bone_and_keep_baked_fallback() {
        let size = (120, 120);
        let view = CoreCamera::orthographic([0.; 3], 0., 0., 12.).view(size);
        let axes = [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]];
        let model = ModelBounds::coarse(&[FigureVoxel::default().with_bone(1)]);
        let rows = [
            [[1., 0., 0., -100.], [0., 1., 0., 0.], [0., 0., 1., 0.]],
            [[1., 0., 0., 3.], [0., 1., 0., 0.], [0., 0., 1., 0.]],
        ];
        let rect = |pose| {
            model
                .project(&view, axes, pose, 0.)
                .screen(&view, size, [0.; 3])
        };
        let Need::Rect([x0, _, x1, _]) = rect(Some(&rows)) else {
            panic!("posed cell in view")
        };
        let Need::Rect([l, _, r, _]) = rect(None) else {
            panic!("baked cell in view")
        };
        assert!(x1 < l || r < x0);
        assert_eq!(rect(Some(&rows[..1])), Need::Full);
    }
}

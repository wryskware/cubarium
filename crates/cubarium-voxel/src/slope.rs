//! **The ground's real slope** (VINE-SLOPE, Wrysk 2026-12-14, `design/flora.md`
//! "Latticevine"): a rolling hillside is one sloped surface that the grid stores as treads
//! and one-voxel risers. A face of the ground reads the slope of the land it belongs to: the
//! solid/air field blurred over a uniform ball of [`SLOPE_RADIUS`] voxels round the face's
//! centre, its gradient taken there. The gradient of a uniformly blurred density is the sum,
//! over the ball's air cells, of their offsets from the centre: it points out of the ground.
//! The angle of that direction from straight up is the slope: 0 level ground, 90 a wall,
//! above 90 an overhang.
//!
//! Soil holds on ground gentler than its holding angle ([`crate::Config::soil_hold_deg`])
//! and slides off steeper ground ([`VoxelView::soil_holds`]). The latticevine takes only
//! ground too steep for soil; water running off, light and footing may read the same slope.
//!
//! Out of the world: below the floor counts as solid; above the top, and past a ring's
//! wall (a `z` off a world that does not wrap in `z`), as air. `x` wraps.
//!
//! Computed on demand from the column solid bits ([`VoxelView::is_solid`]), [`SLOPE_CELLS`]
//! reads a face; a reader that asks often keeps its answers ([`crate::edit_log`] says where
//! the terrain changed).

use std::sync::LazyLock;

use crate::VoxelView;

/// The radius, in voxels, of the ball the solid field is blurred over. Three voxels: the
/// scale of a step and the treads either side of it, so a stair of one-voxel risers reads as
/// the slope it draws and a wall reads as a wall (the VINE-STEPS study compared 2, 3 and 4;
/// their angles on vine faces agreed within a few degrees). A measuring choice, not ecology.
pub const SLOPE_RADIUS: f64 = 3.0;

/// One cell of the ball: its offset in voxels from the face's voxel (`k`, the voxel in
/// front of a positive face being `+1` along the normal axis, as for a negative face the
/// face's own voxel is `0`), and its centre's offset from the face's centre.
#[derive(Clone, Copy)]
struct BallCell {
    k: [i64; 3],
    off: [f64; 3],
}

/// The ball's cells for a face whose normal lies along axis 0 (x), 1 (y) or 2 (z): along the
/// normal the cell `b + k` (b the face's plane) sits at `k + 0.5`, across it at whole steps.
static BALLS: LazyLock<[Vec<BallCell>; 3]> = LazyLock::new(|| {
    let r = SLOPE_RADIUS.ceil() as i64 + 1;
    std::array::from_fn(|axis| {
        let mut v = Vec::new();
        for a in -r..=r {
            for b in -r..=r {
                for e in -r..=r {
                    let k = [a, b, e];
                    let off: [f64; 3] = std::array::from_fn(|i| if i == axis { k[i] as f64 + 0.5 } else { k[i] as f64 });
                    if off.iter().map(|o| o * o).sum::<f64>() <= SLOPE_RADIUS * SLOPE_RADIUS {
                        v.push(BallCell { k, off });
                    }
                }
            }
        }
        v
    })
});

/// The cells a slope reads: the ball's size (110 at radius 3).
pub fn slope_cells() -> usize {
    BALLS[0].len()
}

/// [`slope_cells`] at the default radius, for readers that count reads.
pub const SLOPE_CELLS: usize = 110;

impl VoxelView<'_> {
    /// **The real slope of the ground at a face**, in degrees from level: the face of voxel
    /// `(x, y, z)` looking along `normal` (one of the six unit steps, `(dx, dy, dz)`). 0 is
    /// level ground, 90 a wall, above 90 an overhang. `None` where the blurred gradient
    /// vanishes (the ball as much ground one way as the other). The module doc has the rule.
    pub fn ground_slope_deg(&self, x: u32, y: u32, z: u32, normal: (i64, i64, i64)) -> Option<f64> {
        let o = [normal.0, normal.1, normal.2];
        let axis = o.iter().position(|&d| d != 0)?;
        let mut base = [i64::from(x), i64::from(y), i64::from(z)];
        if o[axis] > 0 {
            base[axis] += 1;
        }
        let c = self.config;
        let (h, wrap) = (i64::from(c.height), c.wrap());
        let ball = &BALLS[axis];
        #[cfg(feature = "profile")]
        {
            crate::profile::add_fine(crate::profile::Count::SlopeQueries, 1);
            crate::profile::add_fine(crate::profile::Count::SlopeCells, ball.len() as u64);
        }
        let mut n = [0.0f64; 3];
        for cell in ball.iter() {
            let (cx, cy, cz) = (base[0] + cell.k[0], base[1] + cell.k[1], base[2] + cell.k[2]);
            let solid = if cy < 0 {
                true
            } else if cy >= h {
                false
            } else {
                match wrap.z(cz) {
                    Some(z) => self.is_solid(cx, cy as u32, z),
                    None => false,
                }
            };
            if !solid {
                n[0] += cell.off[0];
                n[1] += cell.off[1];
                n[2] += cell.off[2];
            }
        }
        let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        (len > 1e-9).then(|| (n[1] / len).clamp(-1.0, 1.0).acos().to_degrees())
    }

    /// **Whether soil holds on the ground at a face**: its real slope
    /// ([`VoxelView::ground_slope_deg`]) is gentler than the soil's holding angle
    /// ([`crate::Config::soil_hold_deg`]). Ground with no slope to read (a vanishing
    /// gradient) holds none. A holding angle of 0 or less holds soil nowhere and reads
    /// nothing.
    pub fn soil_holds(&self, x: u32, y: u32, z: u32, normal: (i64, i64, i64)) -> bool {
        let hold = self.config.soil_hold_deg;
        hold > 0.0 && self.ground_slope_deg(x, y, z, normal).is_some_and(|a| a < hold)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Command, Config, Material, World};

    /// A world `w × 16 × 1` (a ring: off the slab is air) with ground up to row 2 and, for
    /// each `x`, the column solid up to `2 + rise(x)`.
    fn profile(w: u32, rise: impl Fn(u32) -> u32) -> World {
        profile_held(w, Config::default().soil_hold_deg, rise)
    }

    /// [`profile`] with the soil's holding angle `hold`.
    fn profile_held(w: u32, hold: f64, rise: impl Fn(u32) -> u32) -> World {
        let mut world = World::empty(Config { width: w, height: 16, depth: 1, soil_hold_deg: hold, ..Config::default() });
        for x in 0..w {
            for y in 0..=2 + rise(x) {
                world.apply(Command::SetMaterial { x: i64::from(x), y, z: 0, material: Material::Rock });
            }
        }
        world
    }

    #[test]
    fn the_ball_holds_the_cells_within_the_radius() {
        assert_eq!(slope_cells(), SLOPE_CELLS);
        for b in BALLS.iter() {
            assert_eq!(b.len(), SLOPE_CELLS);
        }
    }

    #[test]
    fn level_ground_reads_zero_and_a_tall_wall_ninety() {
        // Flat ground: the top face of a floor voxel.
        let flat = profile(24, |_| 0);
        let a = flat.view().ground_slope_deg(10, 2, 0, (0, 1, 0)).unwrap();
        assert!(a.abs() < 1e-9, "level ground {a}");
        // A wall 10 voxels tall at x >= 12: its west face halfway up is vertical.
        let wall = profile(24, |x| if (12..20).contains(&x) { 10 } else { 0 });
        let a = wall.view().ground_slope_deg(12, 8, 0, (-1, 0, 0)).unwrap();
        assert!((a - 90.0).abs() < 1e-9, "a wall's middle {a}");
        // Mirrored: its east face.
        let a = wall.view().ground_slope_deg(19, 8, 0, (1, 0, 0)).unwrap();
        assert!((a - 90.0).abs() < 1e-9, "the east face {a}");
    }

    #[test]
    fn an_overhangs_underside_reads_past_ninety() {
        // A slab roof at rows 10..=11 over x in 8..16, held by a pillar at x = 15.
        let mut w = profile(24, |x| if x == 15 { 9 } else { 0 });
        for x in 8..16 {
            for y in 10..=11 {
                w.apply(Command::SetMaterial { x, y, z: 0, material: Material::Rock });
            }
        }
        let a = w.view().ground_slope_deg(10, 10, 0, (0, -1, 0)).unwrap();
        assert!(a > 90.0, "an underside {a}");
    }

    #[test]
    fn soil_holds_below_the_angle_and_not_at_it() {
        // A one-voxel step on flat ground is gentle; a wall is not.
        let rise = |x: u32| u32::from(x >= 12);
        let step = profile(24, rise);
        let a = step.view().ground_slope_deg(12, 3, 0, (-1, 0, 0)).unwrap();
        assert!(a < 45.0, "a lone one-voxel step {a}");
        assert!(step.view().soil_holds(12, 3, 0, (-1, 0, 0)), "under the default angle");
        let at = profile_held(24, a, rise);
        assert!(!at.view().soil_holds(12, 3, 0, (-1, 0, 0)), "at the angle soil slides");
        let above = profile_held(24, a + 1e-6, rise);
        assert!(above.view().soil_holds(12, 3, 0, (-1, 0, 0)), "just past it, it holds");
        let none = profile_held(24, 0.0, rise);
        assert!(!none.view().soil_holds(10, 2, 0, (0, 1, 0)), "a zero angle holds soil nowhere");
    }
}

//! AM-3 shares cushions across support faces. SC-3 grows paired, cleft leaves
//! from small offset centres. All samples use world coordinates, including the
//! crowns and marks that straddle a brick or a wrapped edge.
use super::super::patch_field::PatchField;
use super::super::{Cell, CoverLook, Env, FaceIn, Level, NEAR, Neighbours, mix, unit};
use super::{column, shade};
use cubarium_voxel_flora::Species;

#[derive(Clone, Copy)]
pub struct Cushions {
    pub id: &'static str,
    pub species: Species,
    pub field: PatchField,
    /// Probability per occupied eighth-square at full stock.
    pub speckle_density: f32,
    pub speckle_blue: u32,
    /// Eighths from the highest occupied cube to the speckle cube.
    pub speckle_height: i32,
    /// Mean distance between cushion or leaf-pair centres, in world voxels.
    pub spacing: f32,
}

pub const VELVET: Cushions = Cushions {
    id: "AM-3",
    species: Species::Velvetpad,
    field: PatchField {
        scales: [12., 2.8, 0.6],
        weights: [0.47, 0.34, 0.19],
        periods: [0; 2],
    },
    speckle_density: 0.026,
    speckle_blue: 0x4594f0,
    speckle_height: 1,
    spacing: 1.5,
};
pub const BLUE: Cushions = Cushions {
    id: "AM-3-blue",
    speckle_density: 0.065,
    ..VELVET
};
pub const STONE: Cushions = Cushions {
    id: "SC-3",
    species: Species::Stonecushion,
    spacing: 1.04,
    ..VELVET
};

pub fn preset(id: &str) -> Option<Cushions> {
    [VELVET, BLUE, STONE].into_iter().find(|look| look.id == id)
}

fn blend(a: u32, b: u32, mix: f32) -> u32 {
    let channel = |s| {
        let (x, y) = (((a >> s) & 255u32) as f32, ((b >> s) & 255u32) as f32);
        (x + mix.clamp(0., 1.) * (y - x)).round() as u32
    };
    (channel(16) << 16) | (channel(8) << 8) | channel(0)
}

fn stock(f: &FaceIn) -> f32 {
    // The grazing floor is already reflected in fill. Crossing the stripped
    // classification must not cause an extra step down in the silhouette.
    f.cover.clamp(0., 1.) * f.size.clamp(0., 1.).powf(0.12) * f.fill.clamp(0., 1.).powf(0.86)
}

fn hash(x: i32, z: i32, salt: u64) -> u64 {
    mix(((u64::from(x as u32) << 32) | u64::from(z as u32)) ^ salt)
}

/// One jittered centre per field tile. Scale the tiles to fit the actual world
/// circumference; ghost tiles use the same seeds and translate their centres.
#[derive(Clone, Copy)]
struct Centre {
    x: f32,
    z: f32,
    cos: f32,
    sin: f32,
    bud: f32,
    width: f32,
}

impl Cushions {
    fn centres(&self, f: &FaceIn) -> Vec<Centre> {
        let axis = |period: u32, site: u32| {
            let n = (period as f32 / self.spacing).round().max(1.) as i32;
            let step = if period == 0 {
                self.spacing
            } else {
                period as f32 / n as f32
            };
            let start = (site as f32 / step).floor() as i32;
            let end = ((site as f32 + 1.) / step).floor() as i32;
            (step, if period == 0 { 0 } else { n }, start - 1..=end + 1)
        };
        let (sx, nx, xs) = axis(self.field.periods[0], f.site.x);
        let (sz, nz, zs) = axis(self.field.periods[1], f.site.z);
        let wrap = |k: i32, n: i32| if n == 0 { k } else { k.rem_euclid(n) };
        let mut centres = Vec::new();
        for j in zs {
            for i in xs.clone() {
                let seed = hash(wrap(i, nx), wrap(j, nz), 0x5573);
                let angle = unit(mix(seed ^ 7)) * std::f32::consts::TAU;
                let (sin, cos) = angle.sin_cos();
                centres.push(Centre {
                    x: (i as f32 + 0.14 + 0.72 * unit(seed)) * sx - f.site.x as f32,
                    z: (j as f32 + 0.14 + 0.72 * unit(mix(seed))) * sz - f.site.z as f32,
                    cos,
                    sin,
                    bud: unit(mix(seed ^ 11)),
                    width: 0.76 + 0.45 * unit(mix(seed ^ 13)),
                });
            }
        }
        centres
    }

    /// A rounded crest follows the distance to the nearest seed. The meeting
    /// line of two cushions is low, and opens first under grazing.
    fn velvet(&self, centres: &[Centre], x: f32, z: f32, amount: f32) -> (i32, f32) {
        let (mut nearest, mut second) = (f32::MAX, f32::MAX);
        for c in centres {
            let d = ((x - c.x).powi(2) + 1.12 * (z - c.z).powi(2)) / c.width;
            if d < nearest {
                second = nearest;
                nearest = d;
            } else if d < second {
                second = d;
            }
        }
        let crest = 1. - (nearest / second.max(1e-7)).sqrt();
        let relief = crest - (1. - 0.96 * amount);
        if relief <= 0. {
            return (0, 0.);
        }
        (
            (0.65 + 2.5 * relief.sqrt() * amount).round().max(1.) as i32,
            crest,
        )
    }

    /// A fleshy unequal pair with upward-facing outer lobes and a low, dark
    /// joining cleft. Density, breadth and rise all follow the same stock.
    fn succulent(&self, centres: &[Centre], x: f32, z: f32, amount: f32) -> (i32, f32) {
        let (mut height, mut light) = (0, 0.);
        for c in centres {
            if c.bud >= amount.powf(0.7) {
                continue;
            }
            let (dx, dz) = (x - c.x, z - c.z);
            let scale = self.spacing * c.width * (0.36 + 0.64 * amount.sqrt());
            let u = (dx * c.cos + dz * c.sin) / scale;
            let v = (dz * c.cos - dx * c.sin) / scale;
            let outer = if u < 0. { 0.27 } else { 0.33 };
            let lobe = 1. - ((u.abs() - outer) / 0.26).powi(2) - ((v - 0.23 * u) / 0.30).powi(2);
            let root = 1. - (u / 0.22).powi(2) - (v / 0.23).powi(2);
            if lobe <= 0. && root <= 0. {
                continue;
            }
            let rise = lobe.max(0.).sqrt() * (1.25 + 2.9 * u.abs());
            let h = (0.48 + amount * rise).ceil() as i32;
            let tone = (0.05 + lobe.max(0.) * 0.55 + u.abs() * 0.86).min(1.);
            if h > height || (h == height && tone > light) {
                height = h;
                light = tone;
            }
        }
        (height, light)
    }

    fn palette(&self, f: &FaceIn, patch: f32, relief: f32) -> u32 {
        let (dark, mid, high) = if f.cured {
            (
                shade(f.colours.straw, 51),
                f.colours.straw,
                shade(f.colours.straw, 116),
            )
        } else if self.species == Species::Stonecushion {
            (0x561470, 0x9a68d5, 0xdabbfd)
        } else {
            (
                f.colours.wood,
                f.colours.crown,
                blend(f.colours.crown, f.colours.heart, 0.62),
            )
        };
        let t = ((0.56 * patch + 0.44 * relief).clamp(0., 1.) * 14.).round() / 14.;
        if t < 0.5 {
            blend(dark, mid, t * 2.)
        } else {
            blend(mid, high, t * 2. - 1.)
        }
    }

    fn speckle(&self, x: i32, z: i32, amount: f32) -> bool {
        let key = |x: i32, p: u32| {
            if p == 0 {
                x
            } else {
                x.rem_euclid(p as i32 * NEAR)
            }
        };
        unit(hash(
            key(x, self.field.periods[0]),
            key(z, self.field.periods[1]),
            0xb10e,
        )) < self.speckle_density * amount
    }
}

impl CoverLook for Cushions {
    fn name(&self) -> &'static str {
        self.id
    }
    fn title(&self) -> &'static str {
        if self.species == Species::Stonecushion {
            "Cleft lilac leaves"
        } else {
            "Blue-speckled hummocks"
        }
    }
    fn species(&self) -> &'static [Species] {
        if self.species == Species::Stonecushion {
            &[Species::Stonecushion]
        } else {
            &[Species::Velvetpad]
        }
    }
    fn ground_colour(&self, f: &FaceIn, uv: [f32; 2]) -> Option<u32> {
        let amount = stock(f);
        if amount <= 0. || f.species != self.species {
            return Some(0);
        }
        let p = self
            .field
            .field(f.site.x as f32 + uv[0], f.site.z as f32 + uv[1]);
        let strength = if self.species == Species::Stonecushion {
            0.53
        } else {
            0.88
        };
        let alpha = (255. * strength * amount.powf(1.6) * (0.67 + 0.33 * p)).round() as u32;
        Some((alpha << 24) | self.palette(f, p, 0.32))
    }
    fn cells(&self, f: &FaceIn, nb: &Neighbours, level: Level, _: &Env<'_>, out: &mut Vec<Cell>) {
        let amount = stock(f);
        if level == Level::Mid || f.species != self.species || amount <= 0. {
            return;
        }
        let centres = self.centres(f);
        for z in 0..NEAR {
            for x in 0..NEAR {
                let (u, v) = (
                    (x as f32 + 0.5) / NEAR as f32,
                    (z as f32 + 0.5) / NEAR as f32,
                );
                let gx = f.site.x as i32 * NEAR + x;
                let gz = f.site.z as i32 * NEAR + z;
                let wx = f.site.x as f32 + u;
                let wz = f.site.z as f32 + v;
                let patch = self.field.field(wx, wz);
                let (h, relief) = if self.species == Species::Stonecushion {
                    self.succulent(&centres, u, v, amount)
                } else {
                    let rim = [(u, 1, 0), (1. - u, 1, 2), (v, 0, 1), (1. - v, 2, 1)]
                        .into_iter()
                        .map(|(d, j, i)| {
                            let cover = if nb.rise[j][i] == 0 {
                                nb.cover[j][i]
                            } else {
                                0.
                            };
                            (1. - cover) * (0.18 - d).max(0.)
                        })
                        .fold(0., f32::max);
                    // Warp the meeting lines so the full cushions nest like lobes.
                    let bend_x = 0.65 * (self.field.octave([wx, wz], 1.2, 1) - 0.5);
                    let bend_z = 0.45 * (self.field.octave([wx, wz], 1.8, 2) - 0.5);
                    self.velvet(&centres, u + bend_x, v + bend_z, (amount - rim).max(0.))
                };
                if h == 0 {
                    continue;
                }
                column(
                    out,
                    x,
                    z,
                    h,
                    self.palette(f, patch, 0.17 + relief * 0.29),
                    self.palette(f, patch, relief),
                );
                if self.species == Species::Velvetpad && !f.cured && self.speckle(gx, gz, amount) {
                    out.push(Cell {
                        at: [x, h - 1 + self.speckle_height, z],
                        rgb: self.speckle_blue,
                    });
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::Colours;
    use super::*;
    use cubarium_voxel_flora::Site;
    use std::collections::BTreeMap;

    fn face(look: Cushions, x: u32, z: u32) -> FaceIn {
        FaceIn {
            site: Site { x, y: 5, z },
            species: look.species,
            cover: 1.,
            fill: 1.,
            size: 1.,
            cured: false,
            moisture: 1.,
            defence: 0.,
            stripped: false,
            parcel: 0.,
            colours: Colours {
                wood: 0x24184b,
                crown: 0x7054bd,
                heart: 0xc2aeff,
                straw: 0xa08954,
            },
        }
    }

    fn draw(look: Cushions, f: &FaceIn, level: Level) -> Vec<Cell> {
        let mut cells = Vec::new();
        look.cells(
            f,
            &Neighbours {
                cover: [[1.; 3]; 3],
                rise: [[0; 3]; 3],
            },
            level,
            &Env::default(),
            &mut cells,
        );
        cells
    }

    #[test]
    fn losing_stock_never_adds_columns_height_or_blue_marks() {
        for look in [VELVET, BLUE, STONE] {
            for axis in 0..3 {
                let mut previous = BTreeMap::new();
                let mut last_blue = 0;
                for k in 0..=16 {
                    let mut heights = BTreeMap::new();
                    let mut blue = 0;
                    for x in 0..3 {
                        for z in 0..3 {
                            let mut f = face(look, x, z);
                            let stock = k as f32 / 16.;
                            match axis {
                                0 => f.cover = stock,
                                1 => f.fill = stock,
                                _ => f.size = stock,
                            }
                            let cells = draw(look, &f, Level::Near);
                            if k == 0 {
                                assert!(cells.is_empty());
                                assert_eq!(look.ground_colour(&f, [0.5; 2]), Some(0));
                            }
                            for cell in cells {
                                let key = (x as i32 * 8 + cell.at[0], z as i32 * 8 + cell.at[2]);
                                heights
                                    .entry(key)
                                    .and_modify(|h: &mut i32| *h = (*h).max(cell.at[1] + 1))
                                    .or_insert(cell.at[1] + 1);
                                blue += usize::from(cell.rgb == look.speckle_blue);
                            }
                            assert!(draw(look, &f, Level::Mid).is_empty());
                        }
                    }
                    assert!(previous.iter().all(|(key, h)| heights.get(key) >= Some(h)));
                    assert!(blue >= last_blue);
                    previous = heights;
                    last_blue = blue;
                }
                assert!(previous.values().any(|&h| h > 1));
            }
        }
    }

    #[test]
    fn field_centres_and_marks_share_brick_and_wrapped_coordinates() {
        let mut look = VELVET;
        look.field.periods = [37, 19];
        look.speckle_density = 0.5;
        for (x, z) in [(0, 0), (7, 8), (8, 7), (36, 18)] {
            let f = face(look, x, z);
            let lap = face(look, x + 37, z + 19);
            assert_eq!(draw(look, &f, Level::Near), draw(look, &lap, Level::Near));
            assert_eq!(
                look.ground_colour(&f, [0.5; 2]),
                look.ground_colour(&lap, [0.5; 2])
            );
            for dx in -1..=1 {
                for dz in -1..=1 {
                    let (i, j) = (x as i32 * 8 + dx, z as i32 * 8 + dz);
                    assert_eq!(
                        look.speckle(i, j, 1.),
                        look.speckle(i + 37 * 8, j - 19 * 8, 1.)
                    );
                }
            }
        }
        for (x, z) in [(0., 0.), (8., 16.), (37., 19.)] {
            let p = look.field.field(x, z);
            assert_eq!(p, look.field.field(x - 37., z + 19.));
            assert!((p - look.field.field(x - 0.0001, z + 0.0001)).abs() < 0.002);
        }
        // Evaluate the identical boundary point from each face's centre list.
        for x in [7, 36] {
            let left = look.centres(&face(look, x, 3));
            let right = look.centres(&face(look, (x + 1) % 37, 3));
            for k in 0..8 {
                let z = (k as f32 + 0.5) / 8.;
                let (lh, lr) = look.velvet(&left, 1., z, 1.);
                let (rh, rr) = look.velvet(&right, 0., z, 1.);
                assert_eq!(lh, rh);
                assert!((lr - rr).abs() < 0.0001);
            }
        }
    }

    #[test]
    fn blue_is_one_cube_per_selected_column_at_the_chosen_offset() {
        let look = Cushions {
            speckle_density: 1.,
            speckle_height: 2,
            ..VELVET
        };
        let cells = draw(look, &face(look, 1, 1), Level::Near);
        let mut tops = BTreeMap::new();
        let mut marks = BTreeMap::new();
        for c in cells {
            let key = (c.at[0], c.at[2]);
            if c.rgb == look.speckle_blue {
                assert!(marks.insert(key, c.at[1]).is_none());
            } else {
                tops.entry(key)
                    .and_modify(|h: &mut i32| *h = (*h).max(c.at[1]))
                    .or_insert(c.at[1]);
            }
        }
        assert!(!tops.is_empty());
        assert_eq!(marks.len(), tops.len());
        assert!(tops.into_iter().all(|(key, h)| marks[&key] == h + 2));
    }

    #[test]
    fn a_leaf_pair_has_two_fleshy_lobes_above_one_dark_cleft() {
        let c = Centre {
            x: 0.,
            z: 0.,
            cos: 1.,
            sin: 0.,
            bud: 0.,
            width: 1.,
        };
        let (mid, heart) = STONE.succulent(&[c], 0., 0., 1.);
        assert!(mid > 0);
        for tip in [-0.27, 0.33] {
            let (h, tone) = STONE.succulent(&[c], tip * STONE.spacing, 0., 1.);
            assert!(h > mid && tone > heart);
        }
    }
}

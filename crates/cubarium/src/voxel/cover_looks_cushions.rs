//! AM-3 shares cushions across support faces. SC-3 grows fleshy leaves
//! from small offset centres. All samples use world coordinates, including the
//! crowns and marks that straddle a brick or a wrapped edge.
use super::super::patch_field::{Contrast, PatchField};
use super::super::{Cell, CoverLook, Env, FaceIn, Level, NEAR, Neighbours, mix, unit};
use super::{HummockBed, column, hummock_field, shade};
use cubarium_voxel_flora::Species;

#[derive(Clone, Copy, PartialEq)]
pub enum Surface {
    Seeded,
    FoldedRosette,
    /// Largest AM-1 breadth at full stock. Smaller stocks trace AM-1's original shapes.
    Hummocks { full_breadth: f32 },
}

#[derive(Clone, Copy)]
pub struct Cushions {
    pub id: &'static str,
    pub species: Species,
    pub surface: Surface,
    pub field: PatchField,
    /// Probability per occupied eighth-square at full stock.
    pub speckle_density: f32,
    pub speckle_blue: u32,
    /// Eighths from the highest occupied cube to the speckle cube.
    pub speckle_height: i32,
    /// Mean distance between cushion or leaf-pair centres, in world voxels.
    pub spacing: f32,
    /// Number of fleshy leaves around a stonecushion heart.
    pub leaves: u8,
}

pub const VELVET: Cushions = Cushions {
    id: "AM-3",
    species: Species::Velvetpad,
    surface: Surface::Seeded,
    field: PatchField {
        scales: [12., 2.8, 0.6],
        weights: [0.47, 0.34, 0.19],
        periods: [0; 2],
        contrast: Contrast::Linear(1.7),
    },
    speckle_density: 0.026,
    speckle_blue: 0x4594f0,
    speckle_height: 1,
    spacing: 1.5,
    leaves: 0,
};
pub const BLUE: Cushions = Cushions {
    id: "AM-3-blue",
    speckle_density: 0.065,
    ..VELVET
};
pub const STONE: Cushions = Cushions {
    id: "SC-3",
    species: Species::Stonecushion,
    spacing: 1.22,
    leaves: 3,
    ..VELVET
};
pub const PAIR: Cushions = Cushions {
    id: "SC-3-pair",
    leaves: 2,
    spacing: 1.04,
    ..STONE
};

pub const MAT: Cushions = Cushions {
    id: "AM-4",
    surface: Surface::Hummocks { full_breadth: 0.79 },
    ..VELVET
};

pub const FOLDED: Cushions = Cushions {
    id: "SC-4",
    surface: Surface::FoldedRosette,
    spacing: 1.5 * STONE.spacing,
    ..STONE
};
pub const LARGE: Cushions = Cushions {
    id: "SC-4-large",
    spacing: 2. * STONE.spacing,
    ..FOLDED
};

pub fn preset(id: &str) -> Option<Cushions> {
    [VELVET, BLUE, STONE, PAIR, MAT, FOLDED, LARGE].into_iter().find(|look| look.id == id)
}

/// Preserve the gaps between raised crowns when the fine mesh is coarsened.
/// Shallower material is already represented on the underlying terrain.
pub fn coarse_occupancy(id: &str) -> Option<f32> {
    match preset(id)?.surface {
        // A refuge hummock is one eighth high. Keep its broad interior even
        // when it occupies just one of a half-voxel's four layers.
        Surface::Hummocks { .. } => Some(0.23),
        Surface::FoldedRosette => Some(0.60),
        Surface::Seeded => None,
    }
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
    // Reconstruct AM-1's stripped silhouette at refuge and its unstripped
    // silhouette halfway to full stock. Above that point flood the same contour.
    fn hummock_growth(f: &FaceIn, full_breadth: f32) -> (f32, f32) {
        let fill = f.fill.clamp(0., 1.);
        let original = ((fill - 0.30) / 0.35).clamp(0., 1.);
        let extra = ((fill - 0.65) / 0.35).clamp(0., 1.);
        let breadth = (0.13 + 0.33 * original.sqrt() + 0.11 * f.size + (full_breadth - 0.57) * extra)
            * f.cover.sqrt() * (fill / 0.30).min(1.);
        (breadth, original)
    }

    fn hummock_top(ridge: f32, original: f32) -> (i32, f32) {
        if ridge <= 0. { return (0, 0.); }
        let h = 1 + i32::from(original > 0.20 && ridge > 0.17)
            + i32::from(original > 0.60 && ridge > 0.37)
            + i32::from(ridge > 0.58) + i32::from(ridge > 0.65);
        (h, (0.12 + 1.25 * ridge).min(1.))
    }

    fn centres(&self, f: &FaceIn) -> Vec<Centre> {
        self.centres_at(f.site)
    }

    fn centres_at(&self, site: cubarium_voxel_flora::Site) -> Vec<Centre> {
        let folded = self.surface == Surface::FoldedRosette;
        let axis = |period: u32, site: u32| {
            let n = (period as f32 / self.spacing).round().max(1.) as i32;
            let step = if period == 0 {
                self.spacing
            } else {
                period as f32 / n as f32
            };
            let site = if period > 0 { site % period } else { site };
            let start = (site as f32 / step).floor() as i32;
            let end = ((site as f32 + 1.) / step).floor() as i32;
            let pad = if folded {
                let mature = 1.06 * 1.21 * self.spacing / step;
                mature.max(0.58 + 0.51 * mature).ceil() as i32
            } else { 1 };
            (site as f32, step, if period == 0 { 0 } else { n }, start - pad..=end + pad)
        };
        let (x0, sx, nx, xs) = axis(self.field.periods[0], site.x);
        let (z0, sz, nz, zs) = axis(self.field.periods[1], site.z);
        let wrap = |k: i32, n: i32| if n == 0 { k } else { k.rem_euclid(n) };
        let mut centres = Vec::new();
        for j in zs {
            for i in xs.clone() {
                let seed = hash(wrap(i, nx), wrap(j, nz), 0x5573);
                let angle = unit(mix(seed ^ 7)) * std::f32::consts::TAU;
                let (sin, cos) = angle.sin_cos();
                let centre = Centre {
                    x: (i as f32 + 0.14 + 0.72 * unit(seed)) * sx - x0,
                    z: (j as f32 + 0.14 + 0.72 * unit(mix(seed))) * sz - z0,
                    cos,
                    sin,
                    bud: unit(mix(seed ^ 11)),
                    width: 0.76 + 0.45 * unit(mix(seed ^ 13)),
                };
                centres.push(centre);
                // Offsets bud from a parent's flank. Smaller sockets and a
                // different orientation keep them readable in the interstices.
                if self.surface == Surface::FoldedRosette && centre.bud < 0.42 {
                    centres.push(Centre {
                        x: centre.x - 0.58 * centre.sin * sx,
                        z: centre.z + 0.58 * centre.cos * sz,
                        cos: -centre.sin,
                        sin: centre.cos,
                        width: centre.width * (0.35 + 0.16 * unit(mix(seed ^ 67))),
                        bud: 0.52 + 0.46 * centre.bud,
                    });
                }
            }
        }
        if folded {
            // Beyond this radius the plant can neither grow into the face nor
            // darken a neighbour's contact seam (0.94 / sqrt(0.8) < 1.06).
            centres.retain(|c| {
                let dx = c.x - c.x.clamp(0., 1.);
                let dz = c.z - c.z.clamp(0., 1.);
                dx * dx + dz * dz <= (1.06 * self.spacing * c.width).powi(2)
            });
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

    /// Keep the heart and ridges fixed as a plant retracts. Every surviving
    /// column gets shorter with grazing, including where crowns overlap.
    fn succulent(&self, centres: &[Centre], x: f32, z: f32, amount: f32) -> (i32, f32) {
        let mut highest = (0, 0.);
        let survival = amount.powf(0.7);
        let reach = 0.77 * (0.18 + 0.82 * amount.sqrt());
        for c in centres {
            if c.bud >= survival { continue; }
            let (dx, dz) = (x - c.x, z - c.z);
            let scale = self.spacing * c.width;
            let u = (dx * c.cos + dz * c.sin) / scale;
            let v = (dz * c.cos - dx * c.sin) / scale;
            if u * u + v * v > reach * reach { continue; }
            let sample = if self.leaves == 3 {
                Self::rosette(u, v, amount)
            } else {
                Self::leaf_pair(u, v, amount)
            };
            if sample > highest { highest = sample; }
        }
        highest
    }

    /// Two swollen shoulders flank the crease on each curving leaf. A small
    /// basal whorl joins the three leaves around the low, dark growing point.
    fn folded_rosette(u: f32, v: f32, vertical: f32) -> (i32, f32) {
        let radius2 = u * u + v * v;
        if radius2 > 0.94 * 0.94 { return (0, 0.); }
        let mut top = if radius2 < 0.30 * 0.30 {
            (1 + (vertical * radius2 * 8.).round() as i32, 0.05 + 1.25 * radius2)
        } else { (0, 0.) };
        if radius2 < 0.11 * 0.11 { return top; }
        for (ax, az, length) in [(1., 0., 0.90), (-0.5, 0.866, 0.78), (-0.5, -0.866, 0.69)] {
            let along = (u * ax + v * az) / length;
            if !(0.0..1.0).contains(&along) { continue; }
            let belly = (4. * along * (1. - along)).sqrt();
            if belly == 0. { continue; }
            let centreline = 0.18 * along * along;
            let across = (v * ax - u * az - centreline) / (0.41 * belly);
            if across.abs() >= 1. { continue; }
            let round = (1. - across * across).sqrt();
            let crease = (1. - across.abs() / 0.26).max(0.) * belly;
            let lift = (0.50 + 3.7 * along) * belly * round - 0.83 * crease;
            let height = 1 + (vertical * lift.max(0.)).round() as i32;
            let light = (0.075 + 0.95 * along + 0.29 * belly * round - 0.46 * crease).clamp(0., 1.);
            if (height, light) > top { top = (height, light); }
        }
        top
    }

    fn folded_colony(&self, centres: &[Centre], x: f32, z: f32, amount: f32) -> (i32, f32) {
        // A growing leaf yields to the adjoining rosette. Fixed territories
        // leave its socket visible and keep grazing from moving another plant.
        let mut owner = None;
        let (mut nearest, mut second) = (f32::MAX, f32::MAX);
        for c in centres {
            let scale = self.spacing * c.width;
            let (dx, dz) = ((x - c.x) / scale, (z - c.z) / scale);
            let d = dx * dx + dz * dz;
            if d < nearest {
                second = nearest;
                nearest = d;
                owner = Some((c, dx, dz));
            } else {
                second = second.min(d);
            }
        }
        let Some((c, dx, dz)) = owner else { return (0, 0.); };
        let reach = 0.94 * (0.12 + 0.88 * amount.sqrt());
        if c.bud >= amount.powf(0.85) || nearest > reach * reach { return (0, 0.); }
        let u = dx * c.cos + dz * c.sin;
        let v = dz * c.cos - dx * c.sin;
        let seam = (5. * (1. - nearest / second.max(1e-7))).clamp(0., 1.);
        let lift = (0.86 * self.spacing * c.width).min(2.15) * amount * (0.69 + 0.31 * seam);
        let (h, light) = Self::folded_rosette(u, v, lift);
        (h, light * (0.35 + 0.65 * seam))
    }

    /// Successively shorter blades turn sideways as they rise away from the throat.
    fn rosette(u: f32, v: f32, amount: f32) -> (i32, f32) {
        // A dark socket wide enough to survive eighth-voxel sampling.
        let radius2 = u * u + v * v;
        if radius2 < 0.025 { return (1, 0.); }
        let heart = radius2 < 0.048;
        let mut highest = (i32::from(heart), 0.);
        for (axis_x, axis_z, length) in [(1., 0., 0.74), (-0.5, 0.866, 0.65), (-0.5, -0.866, 0.57)] {
            let along = (u * axis_x + v * axis_z) / length;
            if !(0.0..1.0).contains(&along) { continue; }
            let across = v * axis_x - u * axis_z - 0.16 * along * along;
            let bulge = 1. - ((along - 0.47) / 0.53).powi(2) - (across / (0.18 + 0.16 * along)).powi(2);
            if bulge <= 0. { continue; }
            let tip = bulge.sqrt() * (0.25 + 3.25 * along);
            let height = 1 + (tip * amount).round() as i32;
            let light = (0.04 + 0.96 * along + 0.10 * bulge).min(1.);
            if (height, light) > highest { highest = (height, light); }
        }
        highest
    }

    /// A fleshy unequal pair with upward-facing outer lobes and a low joining cleft.
    fn leaf_pair(u: f32, v: f32, amount: f32) -> (i32, f32) {
        let outer = if u < 0. { 0.27 } else { 0.33 };
        let lobe = 1. - ((u.abs() - outer) / 0.26).powi(2) - ((v - 0.23 * u) / 0.30).powi(2);
        let root = 1. - (u / 0.22).powi(2) - (v / 0.23).powi(2);
        if lobe <= 0. && root <= 0. { return (0, 0.); }
        let rise = lobe.max(0.).sqrt() * (1.25 + 2.9 * u.abs());
        let height = (0.48 + amount * rise).ceil() as i32;
        let light = (0.05 + lobe.max(0.) * 0.55 + u.abs() * 0.86).min(1.);
        (height, light)
    }

    fn palette(&self, f: &FaceIn, patch: f32, relief: f32) -> u32 {
        self.palette_step(f, self.step_of(patch, relief))
    }

    /// COVER-CHURN: the palette's fifteen steps for a face, `step_of`'s order.
    fn palette_table(&self, f: &FaceIn) -> [u32; 15] {
        std::array::from_fn(|n| self.palette_step(f, n as f32))
    }

    /// Which of the fifteen palette steps (`0..=14`, a whole number) `patch` and `relief` take.
    fn step_of(&self, patch: f32, relief: f32) -> f32 {
        let patch_weight = if self.species == Species::Stonecushion { 0.26 } else { 0.56 };
        ((patch_weight * patch + (1. - patch_weight) * relief).clamp(0., 1.) * 14.).round()
    }

    /// The colour of palette step `n` ([`Cushions::step_of`]).
    fn palette_step(&self, f: &FaceIn, n: f32) -> u32 {
        let (dark, mid, high) = if f.cured {
            (
                shade(f.colours.straw, 51),
                f.colours.straw,
                shade(f.colours.straw, 116),
            )
        } else if self.species == Species::Stonecushion {
            (0x300d45, 0x8042ae, 0xc393e6)
        } else {
            (
                f.colours.wood,
                f.colours.crown,
                blend(f.colours.crown, f.colours.heart, 0.62),
            )
        };
        let t = n / 14.;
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
        if matches!(self.surface, Surface::Hummocks { .. }) {
            "Cloud hummock mat"
        } else if self.surface == Surface::FoldedRosette {
            "Folded lilac rosettes"
        } else if self.leaves == 3 {
            "Spiral lilac rosettes"
        } else if self.species == Species::Stonecushion {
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
        let crest = if matches!(self.surface, Surface::Hummocks { .. }) {
            hummock_field((f.site.x as f32 + uv[0]) * 8., (f.site.z as f32 + uv[1]) * 8., self.field.periods)
        } else { 0. };
        let centres = if matches!(self.surface, Surface::Hummocks { .. }) || self.species != Species::Stonecushion {
            Vec::new()
        } else {
            self.centres(f)
        };
        Some(self.ground_at(f, uv, amount, p, crest, &centres, |p, tone| self.palette(f, p, tone)))
    }
    fn cells(&self, f: &FaceIn, nb: &Neighbours, level: Level, _: &Env<'_>, out: &mut Vec<Cell>) {
        let amount = stock(f);
        if level == Level::Mid || f.species != self.species || amount <= 0. {
            return;
        }
        let bed = match self.surface {
            Surface::Hummocks { full_breadth } => {
                Some((HummockBed::new(f, nb, self.field.periods), Self::hummock_growth(f, full_breadth)))
            }
            Surface::Seeded | Surface::FoldedRosette => None,
        };
        let centres = if bed.is_none() { self.centres(f) } else { Vec::new() };
        let table = self.palette_table(f);
        for z in 0..NEAR {
            for x in 0..NEAR {
                let (u, v) = (
                    (x as f32 + 0.5) / NEAR as f32,
                    (z as f32 + 0.5) / NEAR as f32,
                );
                let wx = f.site.x as f32 + u;
                let wz = f.site.z as f32 + v;
                let patch = self.field.field(wx, wz);
                let crest = match &bed {
                    Some((bed, _)) => bed.crest(x, z),
                    None => 0.,
                };
                self.cell_at(f, nb, x, z, amount, patch, crest, bed.as_ref(), &centres, &table, out);
            }
        }
    }
}

/// COVER-CHURN: **what a face's drawing reads of its place alone** (its site and the world's
/// wrap, never its stock): the patch field and the hummock crest at each eighth, the same two
/// at the ground paint's sixteen quarter centres, and the cushion centres around it. Made once
/// for a face that stays; [`Cushions::cells_with`] and [`Cushions::ground_with`] draw from it
/// exactly what [`CoverLook::cells`] and [`CoverLook::ground_colour`] draw.
#[derive(Clone)]
pub struct Noise {
    /// Per eighth, `x + 8 z`: the patch field and the crest (hummocks; else 0).
    cells: [[f32; 2]; 64],
    /// Per quarter centre `k` (`uv = ([k % 4, k / 4] + 0.5) / 4`): the same two.
    ground: [[f32; 2]; 16],
    /// The cushion centres (seeded and folded surfaces; else none).
    centres: Vec<Centre>,
}

impl Noise {
    /// The heap bytes it holds beyond its own size.
    pub fn heap_bytes(&self) -> usize {
        self.centres.capacity() * std::mem::size_of::<Centre>()
    }
}

/// The quarter centre `k` of the ground paint.
pub fn quarter(k: usize) -> [f32; 2] {
    [k % 4, k / 4].map(|n| (n as f32 + 0.5) / 4.)
}

impl Cushions {
    /// The face at `site`'s [`Noise`].
    pub fn noise(&self, site: cubarium_voxel_flora::Site) -> Noise {
        let hummocks = matches!(self.surface, Surface::Hummocks { .. });
        let bed = HummockBed::at(site, self.field.periods);
        let cells = std::array::from_fn(|i| {
            let (x, z) = ((i % 8) as i32, (i / 8) as i32);
            let (u, v) = ((x as f32 + 0.5) / NEAR as f32, (z as f32 + 0.5) / NEAR as f32);
            let patch = self.field.field(site.x as f32 + u, site.z as f32 + v);
            [patch, if hummocks { bed.crest(x, z) } else { 0. }]
        });
        let ground = std::array::from_fn(|k| {
            let uv = quarter(k);
            let p = self.field.field(site.x as f32 + uv[0], site.z as f32 + uv[1]);
            let crest = if hummocks {
                hummock_field((site.x as f32 + uv[0]) * 8., (site.z as f32 + uv[1]) * 8., self.field.periods)
            } else { 0. };
            [p, crest]
        });
        let centres = if hummocks { Vec::new() } else { self.centres_at(site) };
        Noise { cells, ground, centres }
    }

    /// [`CoverLook::cells`] at [`Level::Near`] from the face's [`Noise`].
    pub fn cells_with(&self, f: &FaceIn, nb: &Neighbours, noise: &Noise, out: &mut Vec<Cell>) {
        let amount = stock(f);
        if f.species != self.species || amount <= 0. {
            return;
        }
        let bed = match self.surface {
            Surface::Hummocks { full_breadth } => {
                Some((HummockBed::new(f, nb, self.field.periods), Self::hummock_growth(f, full_breadth)))
            }
            Surface::Seeded | Surface::FoldedRosette => None,
        };
        let table = self.palette_table(f);
        for z in 0..NEAR {
            for x in 0..NEAR {
                let [patch, crest] = noise.cells[(x + NEAR * z) as usize];
                self.cell_at(f, nb, x, z, amount, patch, crest, bed.as_ref(), &noise.centres, &table, out);
            }
        }
    }

    /// [`CoverLook::ground_colour`] at the sixteen quarter centres ([`quarter`]) from the
    /// face's [`Noise`].
    pub fn ground_with(&self, f: &FaceIn, noise: &Noise) -> [u32; 16] {
        let amount = stock(f);
        if amount <= 0. || f.species != self.species {
            return [0; 16];
        }
        let table = self.palette_table(f);
        std::array::from_fn(|k| {
            let [p, crest] = noise.ground[k];
            self.ground_at(f, quarter(k), amount, p, crest, &noise.centres, |p, tone| table[self.step_of(p, tone) as usize])
        })
    }

    /// The ground paint at `uv` given the patch field `p` there, the crest (hummocks) and the
    /// centres (the stonecushion's surfaces).
    #[allow(clippy::too_many_arguments)]
    fn ground_at(&self, f: &FaceIn, uv: [f32; 2], amount: f32, p: f32, crest: f32, centres: &[Centre],
        palette: impl Fn(f32, f32) -> u32) -> u32 {
        if let Surface::Hummocks { full_breadth } = self.surface {
            let (breadth, original) = Self::hummock_growth(f, full_breadth);
            let (height, crown) = Self::hummock_top(crest + breadth - 1., original);
            // Keep soil in the channels. Its flecks use the same drift as the
            // cushion above it, with a wider range of tint in the open ground.
            let (strength, tone) = if height > 0 { (0.78 + 0.18 * p, crown) }
                else { (0.08 + 0.64 * p, (1.65 * p - 0.43).clamp(0., 1.)) };
            let alpha = (255. * strength * amount.sqrt()).round() as u32;
            return (alpha << 24) | palette(p, tone);
        }
        if self.surface == Surface::FoldedRosette {
            let (h, leaf) = self.folded_colony(centres, uv[0], uv[1], amount);
            let (opacity, tone) = if h == 0 {
                // Let the native rock through between the lilac mineral patches.
                // The substrate responds more slowly to grazing than a leaf.
                let drift = ((p - 0.20) * 1.7).clamp(0., 1.);
                ((0.12 + 0.66 * drift) * amount.sqrt(), 0.06 + 0.64 * drift)
            } else {
                (0.93 * amount.powf(0.85), leaf)
            };
            return (((255. * opacity).round() as u32) << 24) | palette(p, tone);
        }
        let (strength, ground_tone) = if self.species == Species::Stonecushion {
            let (h, tone) = self.succulent(centres, uv[0], uv[1], amount);
            // Retain the colour of the exposed rock between plants. The same
            // leaf footprint breaks up the tint when distant geometry fades.
            if h == 0 { (0.13, 0.15) } else { (0.82, 0.45 + 0.34 * tone) }
        } else {
            (0.88, 0.32)
        };
        let alpha = (255. * strength * amount.powf(1.6) * (0.67 + 0.33 * p)).round() as u32;
        (alpha << 24) | palette(p, ground_tone)
    }

    /// One eighth's column `(x, z)` given the patch field and the crest there.
    #[allow(clippy::too_many_arguments)]
    fn cell_at(&self, f: &FaceIn, nb: &Neighbours, x: i32, z: i32, amount: f32, patch: f32, crest: f32,
        bed: Option<&(HummockBed, (f32, f32))>, centres: &[Centre], table: &[u32; 15], out: &mut Vec<Cell>) {
        let (u, v) = (
            (x as f32 + 0.5) / NEAR as f32,
            (z as f32 + 0.5) / NEAR as f32,
        );
        let gx = f.site.x as i32 * NEAR + x;
        let gz = f.site.z as i32 * NEAR + z;
        let (h, relief) = if let Some((bed, (breadth, original))) = bed {
            Self::hummock_top(bed.ridge_from(x, z, crest, *breadth), *original)
        } else if self.surface == Surface::FoldedRosette {
            self.folded_colony(centres, u, v, amount)
        } else if self.species == Species::Stonecushion {
            self.succulent(centres, u, v, amount)
        } else {
            let wx = f.site.x as f32 + u;
            let wz = f.site.z as f32 + v;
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
            self.velvet(centres, u + bend_x, v + bend_z, (amount - rim).max(0.))
        };
        if h == 0 {
            return;
        }
        let side = table[self.step_of(patch, 0.17 + relief * 0.29) as usize];
        let crown = table[self.step_of(patch, relief) as usize];
        if self.species == Species::Stonecushion && relief > 0.94 && h >= 3 {
            // A raised, fleshy lip at the distal end. Its rootward
            // neighbour still reaches the rock.
            for y in 1..h {
                out.push(Cell { at: [x, y, z], rgb: if y + 1 == h { crown } else { side } });
            }
        } else {
            column(out, x, z, h, side, crown);
        }
        if self.species == Species::Velvetpad && !f.cured && self.speckle(gx, gz, amount) {
            out.push(Cell {
                at: [x, h - 1 + self.speckle_height, z],
                rgb: self.speckle_blue,
            });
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
        for look in [VELVET, BLUE, STONE, PAIR, MAT, FOLDED, LARGE] {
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
    fn each_rosette_leaf_rises_around_a_recessed_heart() {
        let (heart, cleft) = Cushions::rosette(0., 0., 1.);
        assert_eq!(heart, 1);
        // Walk from the heart out along each blade, then into the gap beyond it.
        for (x, z) in [(1., 0.), (-0.5, 0.866), (-0.5, -0.866)] {
            let (h, light) = Cushions::rosette(0.38 * x, 0.38 * z, 1.);
            assert!(h > heart && light > cleft);
            assert_eq!(Cushions::rosette(-0.50 * x, -0.50 * z, 1.).0, 0);
        }
    }

    #[test]
    fn succulent_silhouettes_meet_at_bricks_and_both_world_seams() {
        for mut look in [STONE, PAIR] {
            look.field.periods = [37, 19];
            for (x, z, dx, dz) in [(7, 15, 1, 0), (7, 15, 0, 1), (36, 4, 1, 0), (4, 18, 0, 1)] {
                let a = face(look, x, z);
                let b = face(look, (x + dx) % 37, (z + dz) % 19);
                for k in 0..8 {
                    let t = (k as f32 + 0.5) / 8.;
                    let (u, v) = if dx == 1 { (1., t) } else { (t, 1.) };
                    let uv = [u - dx as f32, v - dz as f32];
                    let (h, tone) = look.succulent(&look.centres(&a), u, v, 1.);
                    let (other_h, other_tone) = look.succulent(&look.centres(&b), uv[0], uv[1], 1.);
                    assert_eq!(h, other_h);
                    assert!((tone - other_tone).abs() < 1e-4);
                    assert_eq!(look.ground_colour(&a, [u, v]), look.ground_colour(&b, uv));
                }
            }
        }
    }

    #[test]
    fn am4_grazes_back_to_the_original_contours_cell_for_cell() {
        let mut look = MAT;
        look.field.periods = [512; 2];
        let flat = Neighbours { cover: [[1.; 3]; 3], rise: [[0; 3]; 3] };
        let mut edge = flat;
        edge.rise[2][1] = -1;
        let mut footprint = [0; 2];
        for z in 305..313 {
            for x in 396..408 {
                let f = face(look, x, z);
                for nb in [flat, edge, Neighbours::alone()] {
                    for (fill, stripped) in [(0.30, true), (0.65, false)] {
                        let original = FaceIn { stripped, ..f };
                        let mut expected = Vec::new();
                        super::super::draw_hummocks(&original, &nb, &mut expected);
                        let mut actual = Vec::new();
                        look.cells(&FaceIn { fill, stripped, ..f }, &nb, Level::Near, &Env::default(), &mut actual);
                        assert!(actual.iter().filter(|c| c.rgb != look.speckle_blue).map(|c| c.at)
                            .eq(expected.iter().map(|c| c.at)));
                    }
                }
                for (i, fill) in [0.65, 1.].into_iter().enumerate() {
                    let cells = draw(look, &FaceIn { fill, ..f }, Level::Near);
                    footprint[i] += cells.iter().filter(|c| c.at[1] == 0).count();
                }
            }
        }
        let covered = footprint[1] as f32 / (12. * 8. * 64.);
        assert!((0.80..=0.85).contains(&covered));
        assert!(footprint[1] > footprint[0]);
    }

    #[test]
    fn a_leaf_has_two_raised_shoulders_around_a_longitudinal_crease() {
        for look in [FOLDED, LARGE] {
            // Halfway down the longest leaf the centreline bends to 0.18 * 0.5².
            let section = |offset: f32| Cushions::folded_rosette(0.45, 0.045 + offset, look.spacing);
            let (groove, dark) = section(0.);
            for (shoulder, light) in [section(-0.14), section(0.14)] {
                assert!(shoulder > groove && light > dark);
            }
            assert!(groove > Cushions::folded_rosette(0., 0., look.spacing).0);
            assert_eq!(Cushions::folded_rosette(0.95, 0., look.spacing).0, 0);
        }
    }

    #[test]
    fn new_contours_marks_and_ground_meet_across_bricks_and_world_edges() {
        for mut look in [MAT, FOLDED, LARGE] {
            look.field.periods = [37, 19];
            for (x, z, dx, dz) in [(7, 13, 1, 0), (3, 7, 0, 1), (36, 3, 1, 0), (5, 18, 0, 1)] {
                let a = face(look, x, z);
                let b = face(look, (x + dx) % 37, (z + dz) % 19);
                let lap = face(look, x + 37, z + 19);
                assert_eq!(draw(look, &a, Level::Near), draw(look, &lap, Level::Near));
                for n in 0..8 {
                    let t = (n as f32 + 0.5) / 8.;
                    let [u, v] = if dx == 1 { [1., t] } else { [t, 1.] };
                    let uv = [u - dx as f32, v - dz as f32];
                    assert_eq!(look.ground_colour(&a, [u, v]), look.ground_colour(&b, uv));
                    if look.surface == Surface::FoldedRosette {
                        let (ha, ca) = look.folded_colony(&look.centres(&a), u, v, 1.);
                        let (hb, cb) = look.folded_colony(&look.centres(&b), uv[0], uv[1], 1.);
                        assert_eq!(ha, hb);
                        assert!((ca - cb).abs() < 1e-4);
                    } else {
                        let sample = |x, z| hummock_field(x, z, look.field.periods);
                        let (wx, wz) = ((x as f32 + u) * 8., (z as f32 + v) * 8.);
                        assert!((sample(wx - 0.001, wz) - sample(wx + 0.001, wz)).abs() < 0.002);
                        assert!((sample(wx, wz - 0.001) - sample(wx, wz + 0.001)).abs() < 0.002);
                    }
                }
            }
        }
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
        let (mid, heart) = PAIR.succulent(&[c], 0., 0., 1.);
        assert!(mid > 0);
        for tip in [-0.27, 0.33] {
            let (h, tone) = PAIR.succulent(&[c], tip * PAIR.spacing, 0., 1.);
            assert!(h > mid && tone > heart);
        }
    }
}

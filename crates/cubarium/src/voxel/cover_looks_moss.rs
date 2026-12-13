//! Velvetpad and stonecushion specimens. All fine heights are eighths above the support.
use super::{Cell, CoverLook, Env, FaceIn, Level, Neighbours, face_hash, mix, unit};
use cubarium_voxel_flora::{Site, Species};

#[derive(Clone, Copy)]
enum Shape {
    Billows,
    Capsules,
    Mosaic,
    Tint,
    Hummocks,
    Pillows,
    Dome,
}

struct Moss {
    id: &'static str,
    title: &'static str,
    shape: Shape,
    species: Species,
}

#[path = "cover_looks_cushions.rs"]
pub mod cushions;

use Shape::*;
use Species::{Stonecushion, Velvetpad};

pub static LOOKS: &[&dyn CoverLook] = &[
    &cushions::MAT,
    &cushions::FOLDED,
    &cushions::LARGE,
    &cushions::VELVET,
    &cushions::BLUE,
    &cushions::STONE,
    &cushions::PAIR,
    &Moss {
        id: "M-A",
        title: "Billow cushions",
        shape: Billows,
        species: Velvetpad,
    },
    &Moss {
        id: "M-B",
        title: "Capsule skin",
        shape: Capsules,
        species: Velvetpad,
    },
    &Moss {
        id: "M-C",
        title: "Patch mosaic",
        shape: Mosaic,
        species: Velvetpad,
    },
    &Moss {
        id: "M-D",
        title: "Ground tint",
        shape: Tint,
        species: Velvetpad,
    },
    &Moss {
        id: "AM-1",
        title: "Hummock mat",
        shape: Hummocks,
        species: Velvetpad,
    },
    &Moss {
        id: "AM-2",
        title: "Split pillows",
        shape: Pillows,
        species: Velvetpad,
    },
    &Moss {
        id: "S-A",
        title: "Rock dome",
        shape: Dome,
        species: Stonecushion,
    },
    &Moss {
        id: "S-B",
        title: "Lilac hummocks",
        shape: Hummocks,
        species: Stonecushion,
    },
];

/// Fixed steps keep the brick's material palette bounded even on a gradual cover edge.
fn shade(rgb: u32, percent: u32) -> u32 {
    let chan = |s: u32| (((rgb >> s) & 255) * percent / 100).min(255);
    (chan(16) << 16) | (chan(8) << 8) | chan(0)
}

fn leaf(f: &FaceIn) -> u32 {
    if f.cured {
        f.colours.straw
    } else {
        f.colours.crown
    }
}

fn tip(f: &FaceIn) -> u32 {
    if f.cured {
        shade(leaf(f), 110)
    } else {
        f.colours.heart
    }
}

fn vigour(f: &FaceIn) -> f32 {
    if f.stripped { 0.0 } else { f.fill }
}

fn column(out: &mut Vec<Cell>, x: i32, z: i32, h: i32, base: u32, surface: u32) {
    for y in 0..h {
        out.push(Cell {
            at: [x, y, z],
            rgb: if y + 1 == h { surface } else { base },
        });
    }
}

fn rotation(x: i32, z: i32, turn: u64) -> (i32, i32) {
    match turn % 4 {
        0 => (x, z),
        1 => (7 - z, x),
        2 => (7 - x, 7 - z),
        _ => (z, 7 - x),
    }
}

fn draw_billows(f: &FaceIn, out: &mut Vec<Cell>) {
    let h = face_hash(f.site, 13);
    let fullness = vigour(f);
    // Start in different quadrants so one hummock cannot swallow another.
    // Each lobe has a quarter-wide core, with a lower broken corner at its foot.
    let room = if f.stripped {
        1
    } else {
        2 + (2.0 * f.size).round() as usize
    };
    let mut first_lobe = true;
    for lobe in 0..room {
        let pick = mix(h ^ lobe as u64);
        if unit(pick) >= f.cover * (0.22 + 0.78 * fullness) {
            continue;
        }
        let tallest = first_lobe;
        first_lobe = false;
        let (ox, oz) = rotation((lobe % 2 * 4) as i32, (lobe / 2 * 4) as i32, h);
        let bx = (ox / 4) * 4 + ((pick >> 8) & 1) as i32;
        let bz = (oz / 4) * 4 + ((pick >> 9) & 1) as i32;
        let height = 1 + (fullness * (if tallest { 1. + f.size } else { 1. })).round() as i32;
        for (dx, dz, foot) in [
            (0, 0, false),
            (1, 0, false),
            (0, 1, false),
            (1, 1, true),
            (2, 0, true),
        ] {
            let y = if foot { (height - 1).max(1) } else { height };
            let colour = if tallest && !foot && dx == 0 && dz == 0 && height > 1 {
                tip(f)
            } else {
                leaf(f)
            };
            column(out, bx + dx, bz + dz, y, shade(leaf(f), 78), colour);
        }
    }
}

fn draw_skin(f: &FaceIn, out: &mut Vec<Cell>) {
    let seed = face_hash(f.site, 21);
    let full = vigour(f);
    let radius = f.cover.sqrt() * (1.3 + 2.9 * full.sqrt() + 0.8 * f.size);
    let (cx, cz) = (3 + ((seed >> 5) & 1) as i32, 3 + ((seed >> 6) & 1) as i32);
    let fruit = full > 0.3 && unit(mix(seed)) < 0.23 * f.moisture;
    for z in 0..8 {
        for x in 0..8 {
            let d = (x - cx).pow(2) + (z - cz).pow(2);
            let edge = radius + 0.8 * unit(mix(seed ^ (z * 8 + x) as u64)) - 0.4;
            if d as f32 >= edge.max(0.).powi(2) {
                continue;
            }
            let h = 1 + i32::from(full > 0.65 && (d as f32) < radius * radius * 0.38);
            column(out, x, z, h, shade(leaf(f), 83), leaf(f));
            if fruit && x == cx && z == cz {
                let top = 3 + (2.0 * f.size).round() as i32;
                for y in h..top {
                    out.push(Cell {
                        at: [x, y, z],
                        rgb: if y + 1 == top { tip(f) } else { f.colours.wood },
                    });
                }
            }
        }
    }
}

/// A rolling bed of joined hummocks. Level, covered neighbours
/// share its silhouette. The strokes roll down to the soil along a break in the colony.
fn hummock_field(x: f32, z: f32, periods: [u32; 2]) -> f32 {
    // AM-1's broad pillows, smaller crowns and intermittent creases.
    let noise = |x, z, salt, span| hummock_noise(x, z, salt, span, periods);
    let drift = 4. * noise(x, z, 72, 23.);
    let body = noise(x + drift, z, 74, 13.);
    let lobes = noise(x, z + drift, 93, 6.);
    let crease = (noise(x, z, 47, 10.) - 0.5).abs();
    (2.0 * (0.64 * body + 0.36 * lobes) - 0.43 - 0.18 * (1. - 9. * crease).max(0.)).clamp(0., 1.)
}

/// Keep AM-1's lattice points at their original positions. Only the last
/// interval on a wrapped axis changes width to meet the first lattice point.
fn hummock_noise(x: f32, z: f32, salt: u64, span: f32, periods: [u32; 2]) -> f32 {
    let axis = |coord: f32, period: u32| {
        let end = (period * 8) as f32;
        let p = if period > 0 { coord.rem_euclid(end) } else { coord };
        let n = (end / span).round().max(1.) as u32;
        let (i, j, t) = if period > 0 && p >= (n - 1) as f32 * span {
            let start = (n - 1) as f32 * span;
            (n - 1, 0, (p - start) / (end - start))
        } else {
            let u = p / span;
            (u.floor() as u32, u.floor() as u32 + 1, u.fract())
        };
        (i, j, t * t * (3. - 2. * t))
    };
    let (x0, x1, a) = axis(x, periods[0]);
    let (z0, z1, b) = axis(z, periods[1]);
    let corner = |x, z| unit(face_hash(Site { x, y: 0, z }, salt));
    let lerp = |l: f32, r: f32, t: f32| l + (r - l) * t;
    lerp(lerp(corner(x0, z0), corner(x1, z0), a), lerp(corner(x0, z1), corner(x1, z1), a), b)
}

struct HummockBed {
    origin: [f32; 2],
    periods: [u32; 2],
    rim: [f32; 4],
    lone_centre: Option<[f32; 2]>,
}

impl HummockBed {
    fn new(f: &FaceIn, nb: &Neighbours, periods: [u32; 2]) -> Self {
        let rim = [(1, 0), (1, 2), (0, 1), (2, 1)].map(|(z, x)| {
            if nb.rise[z][x] == 0 { nb.cover[z][x] } else { 0. }
        });
        let wrap = |x: u32, period| if period > 0 { x % period } else { x };
        let site = Site { x: wrap(f.site.x, periods[0]), z: wrap(f.site.z, periods[1]), ..f.site };
        let seed = face_hash(site, 32);
        Self {
            origin: [(site.x * 8) as f32, (site.z * 8) as f32],
            periods,
            rim,
            lone_centre: (rim == [0.; 4]).then_some([3. + (seed & 1) as f32, 3. + ((seed >> 2) & 1) as f32]),
        }
    }

    /// COVER-CHURN: the bed's place alone (no neighbours, no lone centre), enough for
    /// [`HummockBed::crest`].
    fn at(site: Site, periods: [u32; 2]) -> Self {
        let wrap = |x: u32, period| if period > 0 { x % period } else { x };
        let site = Site { x: wrap(site.x, periods[0]), z: wrap(site.z, periods[1]), ..site };
        Self { origin: [(site.x * 8) as f32, (site.z * 8) as f32], periods, rim: [0.; 4], lone_centre: None }
    }

    /// The hummock field at eighth `(x, z)`: what the ridge reads of the place alone.
    fn crest(&self, x: i32, z: i32) -> f32 {
        hummock_field(self.origin[0] + x as f32 + 0.5, self.origin[1] + z as f32 + 0.5, self.periods)
    }

    fn ridge(&self, x: i32, z: i32, breadth: f32) -> f32 {
        self.ridge_from(x, z, self.crest(x, z), breadth)
    }

    /// The ridge at eighth `(x, z)` given its [`HummockBed::crest`].
    fn ridge_from(&self, x: i32, z: i32, crest: f32, breadth: f32) -> f32 {
        let lip = [x, 7 - x, z, 7 - z].into_iter().zip(self.rim)
            .map(|(d, cover)| (1. - cover) * (2 - d).max(0) as f32 * 0.09)
            .fold(0., f32::max);
        let mut crest = crest;
        if let Some([cx, cz]) = self.lone_centre {
            let dx = (x as f32 - cx) * 0.29;
            let dz = (z as f32 - cz) * 0.34;
            crest = crest.max(1. - (dx * dx + dz * dz) * 0.5);
        }
        crest + breadth - 1. - lip
    }
}

fn draw_hummocks(f: &FaceIn, nb: &Neighbours, out: &mut Vec<Cell>) {
    let full = vigour(f);
    let breadth = f.cover.sqrt() * (0.13 + 0.33 * full.sqrt() + 0.11 * f.size);
    let bed = HummockBed::new(f, nb, [0; 2]);
    for z in 0..8 {
        for x in 0..8 {
            let ridge = bed.ridge(x, z, breadth);
            if ridge <= 0. {
                continue;
            }
            let h =
                1 + i32::from(full > 0.20 && ridge > 0.17) + i32::from(full > 0.60 && ridge > 0.37);
            let colour = match h {
                3 => shade(leaf(f), 108),
                2 => leaf(f),
                _ => shade(leaf(f), 81),
            };
            column(out, x, z, h, shade(leaf(f), 75), colour);
        }
    }
}

/// Two unequal lobes meet in a low saddle. In a closed mat one pair spans four
/// faces. A lone founder still has its own pair on its own patch of support.
fn draw_pillows(f: &FaceIn, nb: &Neighbours, out: &mut Vec<Cell>) {
    let neighbours = [(0, 1), (1, 0), (2, 1), (1, 2)]
        .into_iter()
        .filter(|&(x, z)| nb.cover[z][x] > 0. && nb.rise[z][x] == 0)
        .count();
    let shared = neighbours >= 2;
    let group = if shared { 2 } else { 1 };
    let origin = Site {
        x: f.site.x / group,
        y: f.site.y,
        z: f.site.z / group,
    };
    let seed = face_hash(origin, 37);
    let (px, pz) = ((f.site.x % group) as i32 * 8, (f.site.z % group) as i32 * 8);
    let full = vigour(f);
    let radius = f.cover.sqrt() * (0.68 + 1.04 * full.sqrt() + 0.35 * f.size);
    let extent = group as i32 * 8;
    let jitter = |bits: u32| {
        if shared {
            ((seed >> bits) % 8) as i32
        } else {
            0
        }
    };
    let (cx, cz) = (2 + jitter(4), 3 + jitter(10));
    let offset_z = if seed & 4 != 0 { 1 } else { -1 };
    for z in 0..8 {
        for x in 0..8 {
            let (u, v) = match seed % 4 {
                0 => (x + px, z + pz),
                1 => (extent - 1 - z - pz, x + px),
                2 => (extent - 1 - x - px, extent - 1 - z - pz),
                _ => (z + pz, extent - 1 - x - px),
            };
            let big = radius - (((u - cx).pow(2) + (v - cz).pow(2)) as f32).sqrt();
            let small =
                0.76 * radius - (((u - cx - 3).pow(2) + (v - cz - offset_z).pow(2)) as f32).sqrt();
            let depth = big.max(small);
            if depth <= 0. {
                continue;
            }
            let h =
                1 + i32::from(full > 0.18 && depth >= 0.7) + i32::from(full > 0.55 && big >= 1.4);
            let cap = if small > big {
                shade(leaf(f), 88)
            } else {
                leaf(f)
            };
            let colour = if h >= 3 && unit(seed) < 0.18 && big > radius - 0.5 {
                tip(f)
            } else {
                cap
            };
            column(out, x, z, h, shade(cap, 78), colour);
        }
    }
}

impl CoverLook for Moss {
    fn name(&self) -> &'static str {
        self.id
    }
    fn title(&self) -> &'static str {
        self.title
    }
    fn species(&self) -> &'static [Species] {
        if self.species == Stonecushion {
            &[Stonecushion]
        } else {
            &[Velvetpad]
        }
    }
    fn has_near(&self) -> bool {
        !matches!(self.shape, Mosaic | Tint | Dome)
    }

    fn cells(&self, f: &FaceIn, nb: &Neighbours, level: Level, env: &Env<'_>, out: &mut Vec<Cell>) {
        if f.species != self.species || f.cover <= 0.0 {
            return;
        }
        if matches!(self.shape, Dome) {
            super::Control {
                species: &[Stonecushion],
            }
            .cells(f, nb, level, env, out);
            return;
        }
        if level == Level::Near {
            match self.shape {
                Billows => draw_billows(f, out),
                Capsules => draw_skin(f, out),
                Hummocks => draw_hummocks(f, nb, out),
                Pillows => draw_pillows(f, nb, out),
                Mosaic | Tint | Dome => (),
            }
            return;
        }
        let full = vigour(f);
        let seed = face_hash(f.site, 17);
        let tint = matches!(self.shape, Capsules | Tint);
        let presence = if tint {
            f.cover
        } else {
            f.cover * (0.18 + 0.82 * full.sqrt())
        };
        if unit(seed) >= presence {
            return;
        }
        let value = if tint {
            // The capture has no terrain colour input: show discrete strengths of the dye itself.
            (60. + 10. * (4. * f.cover * (0.2 + 0.8 * full)).round()) as u32
        } else if f.stripped {
            68
        } else {
            let t = match self.shape {
                Hummocks => hummock_field((f.site.x * 8 + 4) as f32, (f.site.z * 8 + 4) as f32, [0; 2]),
                _ => unit(mix(seed)),
            }
            .clamp(0., 1.);
            [80, 93, 104][(3. * t).min(2.) as usize]
        };
        out.push(Cell {
            at: [0, 0, 0],
            rgb: shade(leaf(f), value),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Colours, by_name};
    use super::*;
    use rustc_hash::FxHashMap;

    fn face() -> FaceIn {
        FaceIn {
            site: Site { x: 0, y: 7, z: 0 },
            species: Velvetpad,
            cover: 1.,
            fill: 1.,
            size: 1.,
            stripped: false,
            cured: false,
            moisture: 1.,
            defence: 0.,
            parcel: 0.,
            colours: Colours {
                wood: 0x211843,
                crown: 0x7050bf,
                heart: 0xcab1ff,
                straw: 0xb19354,
            },
        }
    }

    fn cells(id: &str, face: &FaceIn, nb: &Neighbours, level: Level) -> Vec<Cell> {
        let mut out = Vec::new();
        by_name(id)
            .unwrap()
            .cells(face, nb, level, &Env::default(), &mut out);
        out
    }

    #[test]
    fn billows_place_a_softened_cluster_in_each_full_quadrant() {
        let f = face();
        let c = cells("M-A", &f, &Neighbours::alone(), Level::Near);
        let bases = c.iter().filter(|c| c.at[1] == 0);
        for (qx, qz) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
            assert_eq!(
                bases
                    .clone()
                    .filter(|c| c.at[0] / 4 == qx && c.at[2] / 4 == qz)
                    .count(),
                5
            );
        }
        let crests: Vec<_> = c.iter().filter(|c| c.rgb == tip(&f)).collect();
        assert_eq!(crests.len(), 1);
        assert_eq!(crests[0].at[1], c.iter().map(|c| c.at[1]).max().unwrap());
    }

    #[test]
    fn a_moist_skin_can_carry_one_capsule_and_a_dry_skin_carries_none() {
        let mut f = face();
        let mut found = false;
        for x in 0..64 {
            f.site.x = x;
            let wet = cells("M-B", &f, &Neighbours::alone(), Level::Near);
            let dry = cells(
                "M-B",
                &FaceIn { moisture: 0., ..f },
                &Neighbours::alone(),
                Level::Near,
            );
            assert!(dry.iter().all(|c| c.at[1] < 2));
            if let Some(cap) = wet.iter().find(|c| c.rgb == tip(&f)) {
                assert_eq!(cap.at[1], 4);
                assert!(wet.contains(&Cell {
                    at: [cap.at[0], 3, cap.at[2]],
                    rgb: f.colours.wood
                }));
                found = true;
                break;
            }
        }
        assert!(found);
    }

    #[test]
    fn patch_mosaic_has_one_mark_on_a_full_face_and_none_on_a_bare_face() {
        let nb = Neighbours::alone();
        let f = face();
        let mark = cells("M-C", &f, &nb, Level::Mid);
        assert_eq!(mark.len(), 1);
        assert_eq!(mark[0].at, [0; 3]);
        assert!(cells("M-C", &FaceIn { cover: 0., ..f }, &nb, Level::Mid).is_empty());
        assert!(!by_name("M-C").unwrap().has_near());
    }

    #[test]
    fn tint_uses_the_same_flat_mark_at_all_ranges_and_the_cured_swatch() {
        let f = FaceIn {
            cured: true,
            ..face()
        };
        assert!(!by_name("M-D").unwrap().has_near());
        assert_eq!(
            cells("M-D", &f, &Neighbours::alone(), Level::Mid),
            vec![Cell {
                at: [0; 3],
                rgb: f.colours.straw
            }]
        );
    }

    #[test]
    fn hummocks_taper_at_a_bare_edge_and_keep_their_join_on_level_ground() {
        let nb = Neighbours {
            cover: [[1.; 3]; 3],
            rise: [[0; 3]; 3],
        };
        let mut cut = nb;
        cut.cover[1][2] = 0.;
        let mut exposed = false;
        for z in 0..8 {
            let f = FaceIn {
                site: Site { x: 2, y: 7, z },
                ..face()
            };
            let full = cells("AM-1", &f, &nb, Level::Near);
            let edge = cells("AM-1", &f, &cut, Level::Near);
            let positions = |v: &[Cell], x| {
                v.iter()
                    .filter(|c| c.at[0] == x)
                    .map(|c| c.at)
                    .collect::<Vec<_>>()
            };
            assert_eq!(positions(&full, 0), positions(&edge, 0));
            exposed |= positions(&full, 7).len() > positions(&edge, 7).len();
        }
        assert!(exposed);
    }

    #[test]
    fn split_pillows_have_a_tall_lobe_and_a_lower_one_and_graze_to_one_layer() {
        let f = face();
        let nb = Neighbours::alone();
        let full = cells("AM-2", &f, &nb, Level::Near);
        assert!(full.iter().any(|c| c.at[1] == 2));
        assert!(
            full.iter()
                .any(|c| c.at[1] == 1 && c.rgb == shade(leaf(&f), 88))
        );
        let grazed = cells(
            "AM-2",
            &FaceIn {
                stripped: true,
                ..f
            },
            &nb,
            Level::Near,
        );
        assert!(!grazed.is_empty() && grazed.iter().all(|c| c.at[1] == 0));
        assert!(grazed.len() < full.len());
    }

    #[test]
    fn rock_dome_preserves_the_stamped_second_layer_and_lilac_cushions_follow_the_moss() {
        let f = FaceIn {
            species: Stonecushion,
            colours: Colours {
                crown: 0xb9a8d6,
                wood: 0x57506e,
                heart: 0xefe6ff,
                straw: 0xb9a8d6,
            },
            ..face()
        };
        let stamp = vec![
            Cell {
                at: [0, 0, 0],
                rgb: f.colours.wood,
            },
            Cell {
                at: [0, 1, 0],
                rgb: tip(&f),
            },
        ];
        let today = FxHashMap::from_iter([(f.site, stamp.clone())]);
        let env = Env {
            today: Some(&today),
            ..Env::default()
        };
        let mut out = Vec::new();
        by_name("S-A")
            .unwrap()
            .cells(&f, &Neighbours::alone(), Level::Mid, &env, &mut out);
        assert_eq!(out, stamp);
        assert_eq!(
            cells("S-B", &f, &Neighbours::alone(), Level::Near),
            cells(
                "AM-1",
                &FaceIn {
                    species: Velvetpad,
                    ..f
                },
                &Neighbours::alone(),
                Level::Near
            )
        );
    }
}

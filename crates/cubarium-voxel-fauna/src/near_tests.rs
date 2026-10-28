//! **GROW-TESTS: the indexed queries of FAUNA-GROW answer as the scans they replaced.**
//!
//! Written apart from the change. The oracle for the nest search is the old band scan
//! ([`crate::near::nearest_wall_faces_scan`]) on the same input, beside a brute reference over
//! every covered face computed here; the stand band and the grazer crowd are checked against
//! hand-worked answers and the old whole-list count. Fixtures are tiny hand-built worlds at
//! the 0.25 m reference voxel: soil at `y = 1..=2`, rock pillars standing on it and covered by
//! latticevines through the public fixture calls ([`Flora::paint_vine`], [`Flora::cover_face`]).
//! Random inputs come from fixed seeds of a local splitmix64, so a failure names its seed.

use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::{Command as FloraCommand, Face, FaceDir, Flora, FloraConfig, Site, Species as Plant, WALL_CELL};

use crate::{Command, Fauna, FaunaConfig, Founder, Pose, StartingStores};

const V: f64 = 0.25;
const H: u32 = 10;

// ------------------------------------------------------------------ fixtures

/// splitmix64: a fixed, dependency-free stream for the random cases.
struct Mix(u64);

impl Mix {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    /// Uniform in `lo..=hi`.
    fn int(&mut self, lo: u32, hi: u32) -> u32 {
        lo + (self.next() % u64::from(hi - lo + 1)) as u32
    }
    /// Uniform in `[0, 1)`.
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
    fn pick<T: Copy>(&mut self, xs: &[T]) -> T {
        xs[(self.next() % xs.len() as u64) as usize]
    }
}

fn voxel_config(width: u32, height: u32, depth: u32) -> VoxelConfig {
    VoxelConfig {
        width,
        height,
        depth,
        voxel_m: V,
        seed: 7,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        ..VoxelConfig::default()
    }
}

/// A plain of soil at `y = 1..=2`.
fn plain(width: u32, height: u32, depth: u32) -> World {
    let mut w = World::empty(voxel_config(width, height, depth));
    for z in 0..depth {
        for x in 0..i64::from(width) {
            for y in 1..=2 {
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    w
}

/// A rock pillar on column `(x, z)`, rows `1..=top`, and (with `shelf`) one rock voxel at
/// `(x + 1, top, z)` over air: an underside face for the queries to refuse.
#[derive(Clone, Copy, Debug)]
struct Pillar {
    x: u32,
    z: u32,
    top: u32,
    shelf: bool,
}

/// `pillars` on a plain, each covered by its own latticevine painted on the soil beside it
/// and grown face by face; with `keep < 1` each try at a face succeeds only that often, so
/// the cover has holes. The world and its flora.
fn covered(width: u32, depth: u32, pillars: &[Pillar], keep: f64, rng: &mut Mix) -> (World, Flora) {
    let mut world = plain(width, H, depth);
    let wrap = |x: i64| x.rem_euclid(i64::from(width));
    for p in pillars {
        for y in 1..=p.top {
            world.apply(WorldCommand::SetMaterial { x: i64::from(p.x), y, z: p.z, material: Material::Rock });
        }
    }
    let solid_at = |w: &World, x: i64, y: u32, z: u32| w.view().material_at(wrap(x), y, z).is_solid();
    for p in pillars.iter().filter(|p| p.shelf) {
        let sx = wrap(i64::from(p.x) + 1);
        if !solid_at(&world, sx, p.top - 1, p.z) {
            world.apply(WorldCommand::SetMaterial { x: sx, y: p.top, z: p.z, material: Material::Rock });
        }
    }
    let mut flora = Flora::new(FloraConfig::default());
    for p in pillars {
        let mut candidates: Vec<Face> = Vec::new();
        for y in 1..=p.top {
            for d in FaceDir::SIDES {
                candidates.push(Face::new(p.x, y, p.z, d));
            }
        }
        if p.shelf {
            candidates.push(Face::new(wrap(i64::from(p.x) + 1) as u32, p.top, p.z, FaceDir::Down));
            for d in FaceDir::SIDES {
                candidates.push(Face::new(wrap(i64::from(p.x) + 1) as u32, p.top, p.z, d));
            }
        }
        let beside = [(-1i64, 0i64), (1, 0), (0, -1), (0, 1)];
        let id = beside.iter().find_map(|&(dx, dz)| {
            let z = i64::from(p.z) + dz;
            if z < 0 || z >= i64::from(depth) {
                return None;
            }
            let site = Site { x: wrap(i64::from(p.x) + dx) as u32, y: 2, z: z as u32 };
            flora.paint_vine(&world, site, 1.0).ok()
        });
        let Some(id) = id else { continue };
        // Grow outward a pass at a time until a pass adds nothing.
        for _ in 0..16 {
            let mut grew = false;
            for &f in &candidates {
                if flora.view().cover.face(f).is_some() || rng.unit() >= keep {
                    continue;
                }
                grew |= flora.cover_face(&world, id, f, 1.0);
            }
            if !grew {
                break;
            }
        }
    }
    (world, flora)
}

/// The nest search's list by brute force over every covered face (an independent reference
/// to the old scan): wall faces only, middle row in `lo..=hi`, distance across the plane
/// with `x` wrapped at most `reach`, the `n` nearest by `(distance, face)`.
#[allow(clippy::too_many_arguments)]
fn brute(world: &World, flora: &Flora, px: f64, pz: f64, lo: f64, hi: f64, reach: f64, n: usize) -> Vec<Face> {
    let ring = f64::from(world.config().width) * V;
    let mut all: Vec<(f64, Face)> = flora
        .view()
        .cover
        .iter()
        .map(|cf| cf.face)
        .filter(|f| f.dir != FaceDir::Down)
        .filter(|f| {
            let y = (f64::from(f.y) + 0.5) * V;
            lo <= y && y <= hi
        })
        .map(|f| {
            let mut dx = ((f64::from(f.x) + 0.5) * V - px).rem_euclid(ring);
            if dx > 0.5 * ring {
                dx -= ring;
            }
            let dz = (f64::from(f.z) + 0.5) * V - pz;
            ((dx * dx + dz * dz).sqrt(), f)
        })
        .filter(|&(d, _)| d <= reach)
        .collect();
    all.sort_by(|p, q| p.0.total_cmp(&q.0).then(p.1.cmp(&q.1)));
    all.into_iter().take(n).map(|p| p.1).collect()
}

// ------------------------------------------------------------------ the nest search

/// **The indexed nest search returns the old band scan's list on random tiny covers**: over
/// random worlds (widths with a partial last index cell, from one cell to five across;
/// pillars forced at `x = 0` and `x = width − 1`, some with overhangs whose undersides must be
/// refused) and random queries (points on the wrap and on cell edges, bands cut through the
/// rows, reach 0, short, half the ring, past the map and infinite, `n` from 1 to past the
/// face count), the cells' answer equals the scan's exactly — distances and faces in order —
/// and the brute reference's faces. Protects the early stop, the cell bounds across the wrap
/// and the partial last cell. The fixture is checked to have exercised truncation, ties at
/// the `n`th face and the wrap.
#[test]
fn indexed_nest_search_equals_the_old_scan_on_random_covers() {
    let (mut truncated, mut tied, mut wrapped) = (0, 0, 0);
    for seed in 0..14u64 {
        let mut rng = Mix(0xC0FFEE ^ seed.wrapping_mul(0x9E37));
        let width = rng.pick(&[7, 12, 17, 21, 23, 31, 40]);
        let depth = rng.pick(&[5, 9, 13, 17]);
        let mut pillars = vec![
            Pillar { x: 0, z: rng.int(1, depth - 2), top: rng.int(3, 8), shelf: false },
            Pillar { x: width - 1, z: rng.int(1, depth - 2), top: rng.int(3, 8), shelf: rng.unit() < 0.5 },
        ];
        for _ in 0..rng.int(3, 9) {
            pillars.push(Pillar { x: rng.int(0, width - 1), z: rng.int(0, depth - 1), top: rng.int(3, 8), shelf: rng.unit() < 0.4 });
        }
        let (world, flora) = covered(width, depth, &pillars, 0.8, &mut rng);
        let fv = flora.view();
        let c = world.config();
        let ring = f64::from(width) * V;
        let wall_faces = fv.cover.iter().filter(|cf| cf.face.dir != FaceDir::Down).count();
        assert!(wall_faces >= 8, "fixture seed {seed}: some cover ({wall_faces} wall faces)");
        let cell_edge = f64::from(WALL_CELL) * V;
        for q in 0..48 {
            let px = match q % 6 {
                0 => 0.0,
                1 => ring - 1e-9,
                2 => (cell_edge * f64::from(rng.int(0, width / WALL_CELL))).min(ring - 1e-9),
                3 => (rng.pick(&[0.5, f64::from(width) - 0.5])) * V,
                _ => rng.unit() * ring,
            };
            let pz = match q % 4 {
                0 => 0.0,
                1 => f64::from(depth) * V,
                _ => rng.unit() * f64::from(depth) * V,
            };
            let (lo, hi) = if q % 5 == 0 {
                (f64::NEG_INFINITY, f64::INFINITY)
            } else {
                let lo = rng.unit() * 2.4;
                (lo, lo + rng.unit() * 2.4)
            };
            let any = rng.unit() * ring;
            let reach = rng.pick(&[0.0, 0.3, 0.8, 1.6, 0.5 * ring, ring, f64::INFINITY, any]);
            let n = rng.pick(&[1usize, 2, 5, 24, 24, 1000]);
            let got = crate::near::nearest_wall_faces(c, &fv, px, pz, lo, hi, reach, n);
            let scan = crate::near::nearest_wall_faces_scan(c, &fv, px, pz, lo, hi, reach, n);
            let ctx = format!("seed {seed} query {q}: width {width} depth {depth} p ({px}, {pz}) band {lo}..={hi} reach {reach} n {n}");
            assert_eq!(got, scan, "{ctx}: cells against the old scan");
            let faces: Vec<Face> = got.iter().map(|p| p.1).collect();
            assert_eq!(faces, brute(&world, &flora, px, pz, lo, hi, reach, n), "{ctx}: against the brute reference");
            let more = crate::near::nearest_wall_faces_scan(c, &fv, px, pz, lo, hi, reach, n + 1);
            if more.len() > n {
                truncated += 1;
                if more[n - 1].0 == more[n].0 {
                    tied += 1;
                }
            }
            if got.iter().any(|&(_, f)| {
                let fx = (f64::from(f.x) + 0.5) * V;
                (fx - px).abs() > 0.5 * ring
            }) {
                wrapped += 1;
            }
        }
    }
    assert!(truncated > 20 && tied > 5 && wrapped > 5, "fixture coverage: {truncated} truncated, {tied} tied at the nth, {wrapped} across the wrap");
}

/// **A tie at the last place goes to the smaller face even when it lies in a cell read
/// later, at exactly that cell's bound** (hand-worked): pillars at columns 7 (index cell 0)
/// and 9 (cell 1), the point on column 8's middle (8.5 voxels) in line with both. Both
/// pillars' faces lie one voxel off; cell 1 (bound 0) is read first and fills the one place,
/// cell 0's bound is exactly that voxel, and column 7's faces are smaller (`x` first), so the
/// answer is pillar 7's smallest face. A search that stops at a cell whose bound equals the
/// `n`th distance answers with pillar 9's.
#[test]
fn a_tie_at_the_nth_place_reads_the_cell_at_exactly_that_bound() {
    let mut rng = Mix(1);
    let pillars = [Pillar { x: 7, z: 4, top: 6, shelf: false }, Pillar { x: 9, z: 4, top: 6, shelf: false }];
    let (world, flora) = covered(24, 9, &pillars, 1.0, &mut rng);
    let fv = flora.view();
    let (px, pz) = (8.5 * V, 4.5 * V);
    let (lo, hi) = (0.0, 10.0);
    let smallest_of = |x: u32| fv.cover.iter().map(|cf| cf.face).filter(|f| f.x == x && f.dir != FaceDir::Down).min();
    let (seven, nine) = (smallest_of(7).expect("fixture: pillar 7 covered"), smallest_of(9).expect("fixture: pillar 9 covered"));
    let got = crate::near::nearest_wall_faces(world.config(), &fv, px, pz, lo, hi, 1.0, 1);
    assert_eq!(got, vec![(V, seven)], "the smaller face of the tie (pillar 9's is {nine:?})");
    // And the full list: every face of both at one voxel, by face, pillar 7's first.
    let all = crate::near::nearest_wall_faces(world.config(), &fv, px, pz, lo, hi, 1.0, 1000);
    assert!(all.iter().all(|&(d, _)| d == V), "all one voxel off: {all:?}");
    assert!(all.windows(2).all(|p| p[0].1 < p[1].1), "by face");
    assert_eq!(all.iter().filter(|p| p.1.x == 7).count() + all.iter().filter(|p| p.1.x == 9).count(), all.len());
    assert_eq!(all[0].1, seven);
}

/// **`n` of 0 finds nothing; reach 0 on a face's middle finds that column's faces in the
/// band and nothing else** (hand-worked): undersides never, other columns never.
#[test]
fn reach_zero_finds_only_the_column_it_stands_on() {
    let mut rng = Mix(2);
    let pillars = [Pillar { x: 3, z: 3, top: 7, shelf: true }, Pillar { x: 5, z: 3, top: 7, shelf: false }];
    let (world, flora) = covered(20, 7, &pillars, 1.0, &mut rng);
    let fv = flora.view();
    let c = world.config();
    assert!(crate::near::nearest_wall_faces(c, &fv, 3.5 * V, 3.5 * V, 0.0, 10.0, 5.0, 0).is_empty(), "n = 0");
    assert!(fv.cover.iter().any(|cf| cf.face.dir == FaceDir::Down), "fixture: an underside covered");
    // The shelf's column (x = 4) holds a wall face and an underside at the same middle.
    let got = crate::near::nearest_wall_faces(c, &fv, 4.5 * V, 3.5 * V, f64::NEG_INFINITY, f64::INFINITY, 0.0, 1000);
    let mut want: Vec<Face> = fv.cover.iter().map(|cf| cf.face).filter(|f| f.x == 4 && f.z == 3 && f.dir != FaceDir::Down).collect();
    want.sort();
    assert!(!want.is_empty(), "fixture: the shelf's sides covered");
    assert_eq!(got.iter().map(|p| p.1).collect::<Vec<_>>(), want);
    assert!(got.iter().all(|p| p.0 == 0.0));
}

// ------------------------------------------------------------------ the cell index

/// The wall faces of `cell` as the cover itself holds them (its every record, filtered here).
fn cell_by_hand(flora: &Flora, cx: u32, cz: u32) -> Vec<Face> {
    let mut v: Vec<Face> = flora
        .view()
        .cover
        .iter()
        .map(|cf| cf.face)
        .filter(|f| f.dir != FaceDir::Down && f.x / WALL_CELL == cx && f.z / WALL_CELL == cz)
        .collect();
    v.sort();
    v
}

fn cell_indexed(flora: &Flora, cx: u32, cz: u32) -> Vec<Face> {
    let mut v: Vec<Face> = flora.view().cover.wall_covered_in_cell(cx, cz).map(|cf| cf.face).collect();
    v.sort();
    v
}

/// **The cell index follows every add and remove** (no stale cell, no stale slot): with the
/// index built by a read, a face covered after shows in its cell; clearing one vine (whose
/// removals swap other faces into its slots) leaves each cell holding exactly the cover's
/// remaining wall faces, read as records whose face matches.
#[test]
fn the_cell_index_follows_adds_and_removes() {
    let mut rng = Mix(3);
    let pillars = [
        Pillar { x: 2, z: 2, top: 6, shelf: true },
        Pillar { x: 10, z: 3, top: 5, shelf: false },
        Pillar { x: 19, z: 9, top: 6, shelf: false },
    ];
    let (world, mut flora) = covered(20, 12, &pillars, 0.6, &mut rng);
    let cells: Vec<(u32, u32)> = (0..3).flat_map(|cx| (0..2).map(move |cz| (cx, cz))).collect();
    let check = |flora: &Flora, when: &str| {
        for &(cx, cz) in &cells {
            assert_eq!(cell_indexed(flora, cx, cz), cell_by_hand(flora, cx, cz), "{when}: cell ({cx}, {cz})");
        }
    };
    check(&flora, "built");
    // Cover one more face on the middle pillar's vine after the index was read.
    let owner = flora.view().cover.iter().find(|cf| cf.face.x == 10).map(|cf| cf.owner).expect("fixture: pillar 10 covered");
    let added = (1..=5)
        .flat_map(|y| FaceDir::SIDES.map(|d| Face::new(10, y, 3, d)))
        .find(|&f| flora.view().cover.face(f).is_none() && flora.cover_face(&world, owner, f, 1.0));
    let added = added.expect("fixture: a free face beside the cover");
    assert!(cell_indexed(&flora, 1, 0).contains(&added), "the added face is in its cell");
    check(&flora, "after an add");
    // Clear the first pillar's vine: its faces leave, the rest are swapped into its slots.
    let root = flora.view().cover.iter().find(|cf| cf.face.x == 2).map(|cf| cf.owner).expect("fixture: pillar 2 covered");
    let root = flora.view().cover.vine(root).expect("its vine").root;
    assert!(flora.clear_vines_at(root) >= 1);
    assert!(cell_indexed(&flora, 0, 0).iter().all(|f| f.x != 2), "none of the cleared vine's faces stay");
    check(&flora, "after a clear");
    // Every record the index hands out is the cover's record for its face.
    let fv = flora.view();
    for &(cx, cz) in &cells {
        for cf in fv.cover.wall_covered_in_cell(cx, cz) {
            assert_eq!(fv.cover.face(cf.face).map(|r| r.owner), Some(cf.owner), "record at {:?}", cf.face);
        }
    }
}

// ------------------------------------------------------------------ the stand band

/// **The stand band holds every stand within reach across `x`, in the stands' order, low
/// columns first on a wrap**: over random sorted stand columns (duplicates allowed), points
/// anywhere on the ring including its ends, and reaches from 0 to past the map, the band's
/// ranges chained are strictly ascending indices into the stands, hold every stand whose
/// column middle lies within `reach` across `x` (wrapped), and are every stand once the
/// band spans the map; a short reach on a wide map leaves the far side out.
#[test]
fn the_stand_band_holds_every_stand_in_reach_in_order() {
    let world = plain(40, 64, 16);
    let mut flora = Flora::new(FloraConfig::default());
    let wood = flora.config().species(Plant::Vaulttree).wood_max;
    assert!(flora.apply(&world, FloraCommand::Seed { x: 3, z: 3, species: Plant::Vaulttree, wood }));
    let proto = flora.view().stands[0];
    let mut rng = Mix(4);
    let mut far_out = 0;
    for case in 0..300 {
        let width = rng.pick(&[5u32, 16, 40, 64]);
        let w = World::empty(voxel_config(width, 4, 4));
        let view = w.view();
        let ring = f64::from(width) * V;
        let mut xs: Vec<u32> = (0..rng.int(0, 30)).map(|_| rng.int(0, width - 1)).collect();
        if case % 3 == 0 {
            xs.extend([0, width - 1]);
        }
        xs.sort();
        let stands: Vec<_> = xs.iter().map(|&x| cubarium_voxel_flora::Stand { site: Site { x, ..proto.site }, ..proto }).collect();
        let px = match case % 4 {
            0 => 0.0,
            1 => ring - 1e-9,
            _ => rng.unit() * ring,
        };
        let reach = rng.pick(&[0.0, 0.2, 0.25, 1.0, 2.0, 0.5 * ring - 0.3, 0.5 * ring, ring, 1e9]);
        let [r0, r1] = crate::near::stands_in_x_band(&view, &stands, px, reach);
        let ctx = format!("case {case}: width {width} px {px} reach {reach} xs {xs:?} -> {r0:?} {r1:?}");
        let got: Vec<usize> = r0.clone().chain(r1.clone()).collect();
        assert!(got.iter().all(|&i| i < stands.len()), "{ctx}: in range");
        assert!(got.windows(2).all(|p| p[0] < p[1]), "{ctx}: ascending, low columns first");
        for (i, s) in stands.iter().enumerate() {
            let mut dx = ((f64::from(s.site.x) + 0.5) * V - px).rem_euclid(ring);
            if dx > 0.5 * ring {
                dx -= ring;
            }
            if dx.abs() <= reach {
                assert!(got.contains(&i), "{ctx}: stand {i} at x {} ({dx} m across x) left out", s.site.x);
            }
        }
        if 2.0 * reach >= ring {
            assert_eq!(got, (0..stands.len()).collect::<Vec<_>>(), "{ctx}: the band spans the map");
        }
        if width == 64 && reach <= 1.0 {
            let half = stands.iter().position(|s| {
                let mut dx = ((f64::from(s.site.x) + 0.5) * V - px).rem_euclid(ring);
                if dx > 0.5 * ring {
                    dx -= ring;
                }
                dx.abs() > 0.4 * ring
            });
            if let Some(i) = half {
                assert!(!got.contains(&i), "{ctx}: a stand across the map read");
                far_out += 1;
            }
        }
    }
    assert!(far_out > 5, "fixture coverage: {far_out} far stands");
}

const BW: Founder = Founder::Bellwing;

/// The stand a larva goal points at (its key for `Here`, the stand under the flight target for
/// `Fly`).
fn goal_stand(flora: &Flora, goal: crate::step::LarvaGoal) -> u64 {
    let fv = flora.view();
    match goal {
        crate::step::LarvaGoal::Here(at) => match at.key {
            crate::larva::LarvaHost::Stand(id) => id,
            other => panic!("not a stand: {other:?}"),
        },
        crate::step::LarvaGoal::Fly(p) => {
            let at = |s: &&cubarium_voxel_flora::Stand| {
                ((f64::from(s.site.x) + 0.5) * V - p.x).abs() < 1e-9 && ((f64::from(s.site.z) + 0.5) * V - p.z).abs() < 1e-9
            };
            fv.stands.iter().find(at).map(|s| s.id).unwrap_or_else(|| panic!("no stand under {p:?}"))
        }
    }
}

/// **A larva layer's vaulttree is the nearest host across the wrap, the first in the stands'
/// order on a tie** (hand-worked, 40 columns, a 10 m ring, reach 2.5 m so the band is 25
/// columns and wraps): vaulttrees at columns `a` and `b`, the bellwing at `px` in line with
/// both. Columns 4 and 35 from `x = 0`: both 1.125 m off, column 4 is first in order (a band
/// read high columns first picks 35). Columns 2 and 33 from 9.9 m: column 2, 0.725 m off
/// across the wrap, beats 33 at 1.525 m (a band missing its low part picks 33). Columns 6 and
/// 37 from 0.1 m: column 37, 0.725 m off across the wrap, beats 6 at 1.525 m (a band missing
/// its high part picks 6).
#[test]
fn the_larva_stand_goal_is_the_old_walks_choice_across_the_wrap() {
    for (a, b, px, want) in [(4u32, 35u32, 0.0, 4u32), (2, 33, 9.9, 2), (6, 37, 0.1, 37)] {
        let world = plain(40, 64, 16);
        let mut fc = FloraConfig::default();
        fc.vaulttree.fruit_per_s = 0.0;
        fc.vaulttree.fruit_cap = 0.0;
        let mut flora = Flora::new(fc);
        let wood = flora.config().species(Plant::Vaulttree).wood_max;
        for x in [a, b] {
            assert!(flora.apply(&world, FloraCommand::Seed { x: i64::from(x), z: 8, species: Plant::Vaulttree, wood }), "fixture: tree at {x}");
        }
        let fv = flora.view();
        let id_at = |x: u32| fv.stands.iter().find(|s| s.site.x == x && s.site.z == 8).expect("the stand").id;
        let mut cfg = FaunaConfig::default();
        let mut flight = cfg.founders[BW.index()].flight.expect("a flyer");
        flight.nest_search_m = 2.5;
        cfg.founders[BW.index()].flight = Some(flight);
        let mut t = cfg.founders[BW.index()].larva.expect("a larva table");
        t.vaulttree_share = 1.0;
        cfg.founders[BW.index()].larva = Some(t);
        for x in [a, b] {
            let s = fv.stands.iter().find(|s| s.site.x == x).expect("the stand");
            assert!(crate::larva::stand_hosts(&fv, s), "fixture: tree {x} hosts");
            let low = crate::larva::crown_band(&fv, s).expect("a crown").0;
            assert!(low - crate::surface_m(s.site.y, V) <= flight.band_max_m, "fixture: tree {x}'s crown under the ceiling");
        }
        let mut fauna = Fauna::new(cfg);
        let pose = Pose { x: px, z: 8.5 * V, heading_rad: 0.0, y_m: 1.25 };
        assert!(fauna.apply(&world, Command::IntroduceAloft { pose, founder: BW, stores: StartingStores::FULL }));
        let i = fauna.animals().len() - 1;
        let goal = crate::step::larva_goal(&mut fauna, i, &world.view(), &flora).expect("a host in range");
        assert_eq!(goal_stand(&flora, goal), id_at(want), "trees at {a} and {b}, bellwing at {px} m: {goal:?}");
    }
}

// ------------------------------------------------------------------ the grazer crowd

const SNAIL: Founder = Founder::RippleSnail;

/// A grazer's settings for the crowd tests: search `reach`, worth `worth` per snail of a
/// site's film, roaming onto any dry ground.
fn grazer(reach: f64, worth: f64) -> crate::Amphibious {
    let mut am = FaunaConfig::default().founder(SNAIL).amphibious.expect("the ripple-snail is amphibious");
    am.graze_search_m = reach;
    am.graze_worth = worth;
    am.roam_search_m = 0.0;
    am.step_moisture_min = 0.0;
    am
}

fn snail_at(world: &World, x: i64, z: u32) -> crate::Animal {
    let mut fauna = Fauna::new(FaunaConfig::default());
    assert!(fauna.apply(world, Command::IntroduceFounder { x, z, founder: SNAIL, stores: StartingStores::FULL, heading_rad: 0.0 }));
    let id = fauna.view().ledger.births - 1;
    fauna.view().animal(id).expect("alive").clone()
}

/// **Mates across the `x` wrap crowd a face, out to the edge of the search** (hand-worked): a
/// grazer on column 0 searching 0.5 m (two voxels, so the faces two columns off in line lie
/// exactly at its reach) with film only on column `W − 2` (two west, across the wrap) and
/// column 2 (two east), equal; three mates sit on the western face. At a worth of half a
/// site's film per snail the western face (a quarter each) is not worth the walk and the
/// eastern one (all of it) is: the list is the eastern face alone. Dropping the mates across
/// the wrap, or those on the square's edge, would list the western face first (it is scanned
/// first and ties).
#[test]
fn mates_across_the_wrap_crowd_a_face() {
    const W: u32 = 16;
    let world = plain(W, 6, 5);
    let a = snail_at(&world, 0, 2);
    assert_eq!((a.site.x, a.site.y, a.site.z), (0, 2, 2), "fixture: on column 0's face");
    let (west, east) = (Site { x: W - 2, y: 2, z: 2 }, Site { x: 2, y: 2, z: 2 });
    let film = |s: Site| if s == west || s == east { 1.0 } else { 0.0 };
    let am = grazer(0.5, 0.5);
    let view = world.view();
    let got = crate::step::film_faces(&view, &am, &a, true, 1.0, &film, &[west, west, west], |_| true, 10);
    assert_eq!(got, vec![east], "the crowded western face is not worth it");
    let alone = crate::step::film_faces(&view, &am, &a, true, 1.0, &film, &[], |_| true, 10);
    assert_eq!(alone.len(), 2, "fixture: with no mates both faces are worth it: {alone:?}");
}

/// **The crowd over the mates in the scan square is the old count over every mate**: on
/// random small flats (including one narrower than the scan square, which then wraps onto
/// itself) with random film, random mates on and off the square (across the wrap, past its
/// `z` edge, on the same columns a row up) and random search radii, the faces listed equal
/// those of the same search with no mates and each face's film divided beforehand by one
/// plus every mate standing on it — the old whole-list count, done here.
#[test]
fn the_crowd_equals_the_count_over_every_mate() {
    for seed in 0..32u64 {
        let mut rng = Mix(0xBEEF ^ seed.wrapping_mul(0x51));
        let width = rng.pick(&[5u32, 9, 16, 23]);
        let depth = rng.pick(&[3u32, 6, 9]);
        let world = plain(width, 6, depth);
        let (hx, hz) = (rng.int(0, width - 1), rng.int(0, depth - 1));
        let a = snail_at(&world, i64::from(hx), hz);
        let reach = rng.pick(&[0.3, 0.5, 0.6, 1.0, 1.6]);
        let am = grazer(reach, rng.pick(&[0.0, 0.2, 0.5]));
        let salt = rng.next();
        let film = move |s: Site| {
            let h = (u64::from(s.x) * 73 + u64::from(s.z) * 151 + u64::from(s.y) * 7) ^ salt;
            (h % 97) as f64 / 97.0
        };
        let mut others: Vec<Site> = Vec::new();
        for _ in 0..rng.int(0, 40) {
            let dx = rng.int(0, 12) as i64 - 6;
            let x = (i64::from(hx) + dx).rem_euclid(i64::from(width)) as u32;
            let z = rng.int(0, depth - 1);
            let y = if rng.unit() < 0.2 { 3 } else { 2 };
            others.push(Site { x, y, z });
        }
        let all = |s: Site| others.iter().filter(|&&o| o == s).count();
        let divided = |s: Site| if s == a.site { film(s) } else { film(s) / (1 + all(s)) as f64 };
        let view = world.view();
        let got = crate::step::film_faces(&view, &am, &a, true, 1.0, &film, &others, |_| true, 1000);
        let want = crate::step::film_faces(&view, &am, &a, true, 1.0, &divided, &[], |_| true, 1000);
        assert_eq!(got, want, "seed {seed}: width {width} depth {depth} at ({hx}, {hz}) reach {reach} mates {others:?}");
    }
}


#[test]
fn grow2_wall_and_flower_indices_follow_growth_withdrawal_removal_and_terrain_edit() {
    #[cfg(feature = "profile")]
    cubarium_voxel::profile::oracle::set(true);
    use cubarium_voxel_flora::SpurPhase;
    let mut rng = Mix(7);
    let (mut world, mut flora) = covered(33, 9, &[
        Pillar { x: 1, z: 3, top: 4, shelf: false },
        Pillar { x: 31, z: 5, top: 4, shelf: false },
    ], 1.0, &mut rng);
    let check = |world: &World, flora: &Flora| {
        let fv = flora.view();
        for px in [0.0, 8.125] {
            assert_eq!(crate::near::nearest_wall_faces(world.config(), &fv, px, 1.0, 0.0, 3.0, 2.0, 24),
                crate::near::nearest_wall_faces_scan(world.config(), &fv, px, 1.0, 0.0, 3.0, 2.0, 24));
        }
        let indexed: Vec<_> = fv.cover.flowers_in_slots().map(|(i, c)| (i, c.face)).collect();
        let scan: Vec<_> = fv.cover.iter().enumerate().filter(|(_, c)| c.in_flower()).map(|(i, c)| (i, c.face)).collect();
        assert_eq!(indexed, scan);
        let indexed: Vec<_> = fv.cover.flower_phase_in_slots().map(|(i, c)| (i, c.face)).collect();
        let scan: Vec<_> = fv.cover.iter().enumerate().filter(|(_, c)| c.spur == SpurPhase::Flower).map(|(i, c)| (i, c.face)).collect();
        assert_eq!(indexed, scan);
    };
    check(&world, &flora); // Warm the indices before each kind of mutation.
    let faces: Vec<_> = flora.view().cover.iter().map(|c| c.face).collect();
    assert!(faces.len() >= 3);
    for &face in faces.iter().take(3) { assert!(flora.set_spur(face, SpurPhase::Flower, 0.01)); }
    check(&world, &flora);
    assert!(flora.take_nectar(faces[0], 1.0).is_some());
    assert!(flora.set_spur(faces[1], SpurPhase::Fruit, 0.02));
    check(&world, &flora);
    let owner = flora.view().cover.iter().find(|c| c.face.x == 31).unwrap().owner;
    world.apply(WorldCommand::SetMaterial { x: 31, y: 5, z: 5, material: Material::Rock });
    assert!(flora.cover_face(&world, owner, Face::new(31, 5, 5, FaceDir::NegX), 1.0));
    check(&world, &flora);
    let root = flora.view().cover.vines()[0].root;
    assert_eq!(flora.clear_vines_at(root), 1); // Swap-remove slots under another vine.
    check(&world, &flora);
    world.apply(WorldCommand::SetMaterial { x: 31, y: 5, z: 5, material: Material::Air });
    flora.step(&mut world);
    check(&world, &flora);
    let roots: Vec<_> = flora.view().cover.vines().iter().map(|v| v.root).collect();
    for root in roots { flora.clear_vines_at(root); }
    check(&world, &flora);
    assert_eq!(flora.view().cover.face_count(), 0);
    #[cfg(feature = "profile")]
    grow2_oracle_report(&[cubarium_voxel::profile::oracle::Check::NestNear, cubarium_voxel::profile::oracle::Check::BeaconFlowers]);
}

#[test]
fn grow2_fruit_queries_equal_scan_after_crop_growth_and_removal() {
    #[cfg(feature = "profile")]
    cubarium_voxel::profile::oracle::set(true);
    use cubarium_voxel_flora::FaceLayer;
    let mut world = plain(40, 20, 8);
    let mut flora = Flora::new(FloraConfig::default());
    for (x, species) in [(0, Plant::Lanternberry), (39, Plant::Lanternberry), (12, Plant::Vaulttree)] {
        let wood = flora.config().species(species).wood_max;
        assert!(flora.apply(&world, FloraCommand::Seed { x, z: 3, species, wood }));
    }
    let check = |flora: &Flora, world: &World| {
        let fv = flora.view();
        for p in [(0.0, 1.0, 0.875), (9.875, 2.0, 0.875), (3.125, 1.5, 0.875)] {
            for only in [None, Some(None), Some(Some(Site { x: 39, y: 2, z: 3 }))] {
                let got = crate::flight::fruit_in_reach(&world.view(), &fv, p, 1.0, only);
                let scan = crate::flight::fruit_in_reach_among(&world.view(), &fv, p, 1.0, only, fv.stands.iter());
                assert_eq!(got, scan);
            }
        }
    };
    // A hand-built view lets the test put fruit on two overlapping, tied crowns without
    // waiting for a reproductive clock. The production query reads the actual stocks.
    let mut stands = flora.view().stands.to_vec();
    for st in &mut stands { st.fruit = 0.02; }
    for edit in 0..4 {
        let fv = cubarium_voxel_flora::FloraView { stands: &stands, ..flora.view() };
        for only in [Some(None), Some(Some(Site { x: 0, y: 2, z: 3 })), None] {
            for p in [(0.125, 1.0, 0.875), (0.125, 2.0, 0.875)] {
                let got = crate::flight::fruit_in_reach(&world.view(), &fv, p, 1.0, only);
                let scan = crate::flight::fruit_in_reach_among(&world.view(), &fv, p, 1.0, only, fv.stands.iter());
                assert_eq!(got, scan, "fruit edit {edit}");
                if edit == 0 && only.is_some() { assert!(got.is_some(), "fixture: fruit within reach"); }
            }
        }
        match edit {
            0 => { stands[0].fruit = 0.0; }
            1 => { stands[1].wood *= 0.7; stands[1].profile_stage = flora.config().species(stands[1].species).profile_index(stands[1].wood) as u8; }
            2 => { stands.remove(0); }
            _ => {}
        }
    }
    check(&flora, &world);
    flora.step(&mut world);
    check(&flora, &world);
    flora.remove_stands(&[(Site { x: 0, y: 2, z: 3 }, FaceLayer::Plant)]);
    check(&flora, &world);
    #[cfg(feature = "profile")]
    grow2_oracle_report(&[cubarium_voxel::profile::oracle::Check::FruitReach]);
}


/// **FAUNA-GROW-4: the roam reflex's faces with the reach tested first are the old scan's.**
/// A 12 × 4 m soil ring at 0.25 m, its face voxels at pore fill 0.6 except a dry band
/// (`z >= 13`, no pore water), with standing water on a pond (columns 20..=23,
/// rows 4..=7), film on the land faces of a strip across the seam (seeded on a flooded
/// twin). A snail searching 1.6 m (a square of 15
/// columns, wider than the disc) sits on the seam, mid-ring beside the pond, at the front
/// edge and by the dry band. Each placement's two lists equal the old order's, entry for
/// entry; every listed face is within the reach of the pose; and, hand-derived from the
/// fixture, no pond column and no dry-band column is listed.
#[test]
fn grow4_roam_faces_reach_first_equal_the_old_scan() {
    #[cfg(feature = "profile")]
    cubarium_voxel::profile::oracle::set(true);
    // Pore fill 0.6 in each wet face voxel (free water put into it as air, which turned
    // back to soil keeps as pore water); the pond one cell deep; with `flooded`, a strip
    // (columns 0..=3 and 44..=47, across the seam) under a cell of water as well.
    let build = |flooded: bool| {
        let mut world = plain(48, 8, 16);
        let pore = world.config().materials.pore_capacity(Material::Soil) * world.config().voxel_volume();
        let cell = world.config().voxel_volume();
        for z in 0..13 {
            for x in 0..48 {
                world.apply(WorldCommand::SetMaterial { x, y: 2, z, material: Material::Air });
                world.apply(WorldCommand::AddWater { x, y: 2, z, volume_m3: 0.6 * pore });
                world.apply(WorldCommand::SetMaterial { x, y: 2, z, material: Material::Soil });
                let pond = (20..=23).contains(&x) && (4..=7).contains(&z);
                if pond || (flooded && !(4..=43).contains(&x)) {
                    world.apply(WorldCommand::AddWater { x, y: 3, z, volume_m3: cell });
                }
            }
        }
        world
    };
    let world = build(false);
    assert!(world.view().standing_depth_m(21, 2, 5) > 0.0, "fixture: the pond stands on its faces");
    // Film seeded on the flooded twin's wet faces, then read over the world whose strip is
    // land: film on land faces by the seam (the film reads only the ground records).
    let fcfg = FloraConfig { film_seed_per_m2: FloraConfig::default().film_capacity_per_m2, ..FloraConfig::default() };
    let mut flora = Flora::new(fcfg);
    assert!(flora.seed_film(&build(true)) > 0, "fixture: film seeded");
    let config = FaunaConfig::default();
    let phys = config.founder(SNAIL);
    let mut am = phys.amphibious.expect("the ripple-snail is amphibious");
    am.roam_search_m = 1.6;
    let (view, fv) = (world.view(), flora.view());
    let mut films = 0;
    for (x, z) in [(0, 6), (47, 2), (18, 5), (30, 0), (10, 12), (25, 15)] {
        let a = snail_at(&world, x, z);
        let got = crate::step::roam_faces(&view, &fv, &a, &am, phys.water_margin_m, true);
        let old = crate::step::roam_faces(&view, &fv, &a, &am, phys.water_margin_m, false);
        assert_eq!(got, old, "snail at ({x}, {z})");
        films += got.0.len();
        for &(d, s) in &got.1 {
            let (dx, dz) = crate::pose::wrapped_delta(a.pose.x, a.pose.z, (f64::from(s.x) + 0.5) * V, (f64::from(s.z) + 0.5) * V, 48.0 * V);
            assert!(d > 0.0 && d <= am.roam_search_m && (dx.hypot(dz) - d).abs() < 1e-9, "({x}, {z}): {s:?} at {d}");
            assert!(!(20..=23).contains(&s.x) || !(4..=7).contains(&s.z), "({x}, {z}): pond face {s:?} listed");
            assert!(s.z < 13, "({x}, {z}): dry face {s:?} listed");
        }
        if z <= 12 {
            assert!(!got.1.is_empty(), "fixture: wet land within reach of ({x}, {z})");
        }
    }
    assert!(films > 0, "fixture: some listed face holds film");
    #[cfg(feature = "profile")]
    grow2_oracle_report(&[cubarium_voxel::profile::oracle::Check::RoamFaces]);
}

#[cfg(feature = "profile")]
fn grow2_oracle_report(checks: &[cubarium_voxel::profile::oracle::Check]) {
    use cubarium_voxel::profile::oracle::read;
    for &check in checks {
        let [checked, diffs] = read(check);
        eprintln!("grow2 oracle {}={checked}/{diffs}", check.name());
        assert!(checked > 0, "fixture must exercise {}", check.name());
        assert_eq!(diffs, 0, "{} oracle", check.name());
    }
}


#[test]
fn local_nest_heap_equals_scan_at_torus_seams_and_radius_edges() {
    let mut world = World::empty(VoxelConfig { topology: cubarium_voxel::Topology::Torus,
        ..voxel_config(19, H, 17) });
    for x in 0..19 {
        for z in 0..17 {
            for y in 1..=2 {
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    let mut flora = Flora::new(FloraConfig::default());
    for (x, z) in [(1, 16), (17, 1)] {
        for y in 3..=6 {
            world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Rock });
        }
        let first = Face::new(x as u32, 3, z, FaceDir::NegX);
        let id = flora.seed_vine(&world, cubarium_voxel_flora::VineSeed {
            root: Site { x: x as u32 - 1, y: 2, z }, first, reserve: 100.0, lineage: None }).unwrap();
        for y in 4..=6 { assert!(flora.cover_face(&world, id, Face::new(x as u32, y, z, FaceDir::NegX), 1.0)); }
    }
    let check = |world: &World, flora: &Flora| {
        let c = world.config();
        let fv = flora.view();
        for (px, pz) in [(0.125, 0.125), (4.625, 4.125)] {
            for face in fv.cover.iter().map(|cf| cf.face) {
                let (dx, dz) = c.wrap_m().delta((px, pz),
                    ((f64::from(face.x) + 0.5) * V, (f64::from(face.z) + 0.5) * V));
                let edge = (dx * dx + dz * dz).sqrt();
                for reach in [edge - 1e-12, edge, edge + 1e-12, 10.0] {
                    for n in [1, 4, 24] {
                        assert_eq!(crate::near::nearest_wall_faces(c, &fv, px, pz, 0.0, 10.0, reach, n),
                            crate::near::nearest_wall_faces_scan(c, &fv, px, pz, 0.0, 10.0, reach, n));
                    }
                }
            }
        }
    };
    check(&world, &flora);
    let face = Face::new(1, 6, 16, FaceDir::NegX);
    let _ = flora.crop(face, 100.0);
    check(&world, &flora);
    world.apply(WorldCommand::SetMaterial { x: 1, y: 6, z: 16, material: Material::Air });
    flora.step(&mut world);
    check(&world, &flora);
    let root = flora.view().cover.vines()[0].root;
    flora.clear_vines_at(root);
    check(&world, &flora);
}

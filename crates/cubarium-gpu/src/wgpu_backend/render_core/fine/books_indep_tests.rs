//! **FINE-BOOKS-TESTS: the independent pass on the fine pass's books (no device).**
//!
//! What the next package (the lister thread) relies on, derived from the FINE-ASIDE plan
//! (sections 3, 4 and P1) and the FINE-BOOKS brief, not from the code's output:
//! - address independence: in a split frame the static list's device writes and draws do not
//!   change when only the animals change, and the dynamic list's do not change when only the
//!   plants and cover change; each list writes only into its own regions (the dynamic list the
//!   last 4,096 of the 65,536 entry rows and copies, its records in a buffer of its own);
//! - the dynamic share: more animals than 4,096 get the share (the nearest), the static list
//!   untouched;
//! - the superset law beyond the implementer's fixture: cameras with roll and turns about any
//!   axis, a bent horizon with haze, grown plants across the ring's seam, a parallel camera;
//!   every camera `fits` accepts finds in the guarded list everything its exact list draws;
//! - `fits` refuses a roll past the turn, a parallel camera moved or turned past the guard, or
//!   another haze or bend;
//! - caps: a guarded list whose casts or instances really overflow their room is marked capped
//!   by the build and fits its own view alone;
//! - an animal is hidden and drawn by this picture's dynamic list whatever static list it is
//!   merged with.
//!
//! The levels of non-layered models and a grown plant's copy are the list camera's picks
//! (plan section 4, "Levels"), so they are not part of the superset law here; a layered cover
//! level is (the widened band).

use std::collections::BTreeSet;

use super::super::camera::{CoreCamera, Projection};
use super::super::horizon::Bend;
use super::super::life::raster_sun::Frame;
use super::*;
use crate::figures::{FigureFrame, FigureInstance, FigureTile, PaletteEntry};
use crate::fine::{Colour, Fill, Grid, ModelSpec};

const SIZE: (u32, u32) = (960, 540);
const H: u32 = 48;
const SUN: [f32; 3] = [0.3, 1.0, -0.25];
const GROUND: f32 = 6.0;
const EPOCH: u64 = 3;
/// The brief's caps: 65,536 entry rows and copies, the dynamic list's 4,096 of them.
const ALL: usize = 65_536;
const SHARE: usize = 4_096;
/// The copy list's layout (resident.rs): two header words of 16 bytes, then one word a copy.
const COPY_HEADER: u64 = 2;
const COPY_WORD: u64 = 16;

const COVER: usize = 0;
const PLANT: usize = 1;
const BUILDING: usize = 2;
const ANIMAL: usize = 3;
const HUT: usize = 4;

struct Rng(u64);

impl Rng {
    /// splitmix64 in `0..1`.
    fn f(&mut self) -> f32 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((z ^ (z >> 31)) >> 40) as f32 / (1u64 << 24) as f32
    }

    fn range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.f()
    }

    /// A point uniform in the unit ball.
    fn ball(&mut self) -> [f32; 3] {
        loop {
            let u = [0, 1, 2].map(|_| self.range(-1.0, 1.0));
            if dot3(u, u) <= 1.0 {
                return u;
            }
        }
    }
}

fn dot3(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn model(name: &str, finest: f32, levels: usize, cells: Vec<[i32; 3]>) -> Model {
    Model::build(
        &ModelSpec { name: name.into(), finest, anchor: [0.0; 3], levels, fill: Fill::Ball, rigged: false },
        Grid::from_cells(cells.into_iter().map(|c| (c, 0u16, 0))),
        vec![Colour { base: [0.4, 0.5, 0.3], emit: None }],
    )
    .unwrap()
}

fn cuboid(x: i32, y: i32, z: i32) -> Vec<[i32; 3]> {
    (0..x).flat_map(|i| (0..y).flat_map(move |j| (0..z).map(move |k| [i, j, k]))).collect()
}

/// Layered cover (three levels), a plant (three), a building (two), an animal (two), a hut
/// (one level of 2^3 voxels, for the cap fixtures).
fn models() -> Vec<Model> {
    vec![
        model("cover", 0.25, 3, cuboid(6, 1, 6)),
        model("plant", 0.25, 3, cuboid(3, 10, 3)),
        model("building", 0.5, 2, cuboid(5, 4, 5)),
        model("animal", 0.5, 2, cuboid(3, 2, 2)),
        model("hut", 1.0, 1, cuboid(2, 2, 2)),
    ]
}

fn grown(key: u64, slot: u32, x: f32, z: f32, quarter: u8) -> FineInstance {
    let morph = PlantMorph { handover: 1.0, ..PlantMorph::standing(0, [0; 4]) };
    FineInstance { key, model: PLANT, place: FinePlace::Grown { root: [x.floor(), GROUND, z.floor()], quarter, plant: Some(slot), exponent: 1.0, top: 6.0, morph } }
}

fn building(key: u64, model: usize, x: f32, z: f32, heading: f32) -> FineInstance {
    FineInstance { key, model, place: FinePlace::Building { pos: [x, GROUND, z], heading } }
}

fn cover(key: u64, x: f32, z: f32) -> FineInstance {
    FineInstance { key, model: COVER, place: FinePlace::Meadow { pos: [x, GROUND, z], layered: true, still: false } }
}

fn posed(key: u64, x: f32, z: f32) -> FineInstance {
    FineInstance { key, model: ANIMAL, place: FinePlace::Posed { pos: [x, GROUND, z], heading: 0.3, first: 0, count: 1 } }
}

fn follower(key: u64, id: u64) -> FineInstance {
    FineInstance { key, model: ANIMAL, place: FinePlace::Figure { id, pose: None, tint: 0 } }
}

fn body(id: u64, pos: [f32; 3]) -> FigureInstance {
    let tile = FigureTile {
        first: 0, count: 1, pos, axes: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        centre: [0.0, 0.5, 0.0], radius: 1.0, pose: [0.0; 4], palette: 0, bones: None,
    };
    FigureInstance { id, a: tile, b: None, weight_b: 0.0, alpha: 1.0, highlight: 0.0 }
}

fn figure_frame(bodies: Vec<FigureInstance>) -> FigureFrame {
    FigureFrame { figures: bodies, palette: vec![PaletteEntry { base: [0.8, 0.3, 0.1], emit: None }], ..FigureFrame::default() }
}

/// Grown plants and buildings scattered in a square of half side `half` round `c`, then the
/// cover bricks on a grid round `c` (the cover grid starts at the first layered instance, so
/// they come last).
fn scatter(seed: u64, c: [f32; 2], half: f32, plants: u32, buildings: u32, cover_half: f32) -> Vec<FineInstance> {
    let mut r = Rng(seed);
    let mut out = Vec::new();
    let mut key = 1u64;
    for slot in 0..plants {
        out.push(grown(key, slot, c[0] + r.range(-half, half), c[1] + r.range(-half, half), (r.f() * 4.0) as u8));
        key += 1;
    }
    for _ in 0..buildings {
        out.push(building(key, BUILDING, c[0] + r.range(-half, half), c[1] + r.range(-half, half), r.range(0.0, 6.28)));
        key += 1;
    }
    let mut z = -cover_half;
    while z < cover_half {
        let mut x = -cover_half;
        while x < cover_half {
            out.push(cover(key, c[0] + x + 0.25, c[1] + z + 0.75));
            key += 1;
            x += 6.0;
        }
        z += 6.0;
    }
    out
}

/// Books holding every model (put through a record, no device) and `instances`, in `part`.
fn books(instances: Vec<FineInstance>, part: Part) -> FineBooks {
    let slots = entry_slots();
    let mut b = FineBooks::new(FineScene::default(), Vec::new(), Slots::new(slots, slots), u64::from(slots) * 8, 1 << 28, 1024, 0,
        resident::CoverData::new());
    let mut rec = Record::default();
    for (i, m) in models().into_iter().enumerate() {
        assert!(b.put_model(&mut rec, i, m).unwrap(), "fixture: model {i} put");
    }
    b.set_instances(instances, LodLook::default(), None);
    b.set_part(part);
    b
}

fn switches(indirect: bool, shadows: bool) -> Switches {
    Switches {
        shadows, shadow_plants: true, indexed: true, indirect, debug_levels: false, tiles: true, dirs_cull: true, cover_walk: true,
        tile: MeadowGrid::TILE, appear_s: 0.0, cover_far_px: 0.0, style: FineStyle::Skin, live_handed: false,
    }
}

/// The sun map's frame for `view`, its receiver tiles those `shadow_tiles` marks (the tiles of
/// 64 texels under the view's frustum cut by the slab, projected along the sun:
/// `ShadowTiles::visible`).
fn receivers(view: &CoreView, w: World) -> Frame {
    let path = super::super::SunPath::Raster { terrain_ray: false, coarse: true, small: false, draw_only: false };
    let mut f = Frame::new(path, (w.width, w.height, w.depth), w.wrap_z, SUN).unwrap();
    let win = f.window.unwrap();
    let side = 64.0;
    let row = (f.side / 64) as i32;
    let (mut xs, mut zs) = (vec![false; row as usize], vec![false; row as usize]);
    let torus = w.wrap_z;
    if let Some((x, z)) = crate::wgpu_backend::mesh_core::projected_extents(view, w.height as f32, (!torus).then_some(w.depth as f32), 1.0, [win.a, win.b]) {
        let span = |s: [f64; 2], origin: f32, scale: f32| {
            let half = 0.5 / scale;
            let t = |v: f32| (v - origin) * scale / side;
            t(s[0] as f32 - half).floor() as i32..t(s[1] as f32 + half).ceil() as i32
        };
        let rx = span(x, win.x0, win.kx);
        for i in rx.start..rx.end.min(rx.start + row) {
            xs[i.rem_euclid(row) as usize] = true;
        }
        let rz = span(z, win.z0, win.kz);
        if torus {
            for i in rz.start..rz.end.min(rz.start + row) {
                zs[i.rem_euclid(row) as usize] = true;
            }
        } else {
            for i in rz.start.max(0)..rz.end.min(row) {
                zs[i as usize] = true;
            }
        }
    }
    f.receiver_axes = Some((xs, zs));
    f.still_plants = true;
    f
}

fn job<'a>(view: CoreView, guard: Guard, w: World, raster: Option<Frame>, sw: Switches, picture: Picture<'a>) -> Job<'a> {
    Job {
        view, size: SIZE, lod_size: SIZE, world: w, now: 1.0, sun: SUN, raster, marks: true, life_tips: false, sway_bound: None,
        switches: sw, began: Instant::now(), picture, guard, epoch: EPOCH, census: false, oracle: None,
    }
}

// --- rigid moves of a view ---------------------------------------------------------------------

/// The rotation by `angle` radians about the unit `axis` (rows).
fn rotation(axis: [f32; 3], angle: f32) -> [[f32; 3]; 3] {
    let [x, y, z] = axis;
    let (s, c) = angle.sin_cos();
    let t = 1.0 - c;
    [
        [c + x * x * t, x * y * t - z * s, x * z * t + y * s],
        [y * x * t + z * s, c + y * y * t, y * z * t - x * s],
        [z * x * t - y * s, z * y * t + x * s, c + z * z * t],
    ]
}

fn apply(q: &[[f32; 3]; 3], v: [f32; 3]) -> [f32; 3] {
    [dot3(q[0], v), dot3(q[1], v), dot3(q[2], v)]
}

fn apply_t(q: &[[f32; 3]; 3], v: [f32; 3]) -> [f32; 3] {
    [0, 1, 2].map(|i| q[0][i] * v[0] + q[1][i] * v[1] + q[2][i] * v[2])
}

/// `view` turned rigidly by `q` about its eye, then moved by `t`: a camera whose every point
/// `e + t + q (p - e)` sees what `view` saw at `p`. Its bend point moves with it (the point
/// `focus` the bend is measured from, at the ground).
fn moved(view: &CoreView, q: [[f32; 3]; 3], t: [f32; 3]) -> CoreView {
    let e = view.eye;
    let m = view.view_proj;
    let mut out = *view;
    // new(P) = old(e + q^T (P - t - e)): column c is old applied to q^T e_c (row c of q).
    for c in 0..3 {
        out.view_proj[c] = super::super::camera::transform(&m, q[c], 0.0);
    }
    let back = apply_t(&q, [-t[0] - e[0], -t[1] - e[1], -t[2] - e[2]]);
    out.view_proj[3] = super::super::camera::transform(&m, [e[0] + back[0], e[1] + back[1], e[2] + back[2]], 1.0);
    let at = |p: [f32; 3]| {
        let r = apply(&q, [p[0] - e[0], p[1] - e[1], p[2] - e[2]]);
        [e[0] + t[0] + r[0], e[1] + t[1] + r[1], e[2] + t[2] + r[2]]
    };
    out.eye = at(e);
    out.rays.origin = at(view.rays.origin);
    out.rays.origin_x = apply(&q, view.rays.origin_x);
    out.rays.origin_y = apply(&q, view.rays.origin_y);
    out.rays.dir = apply(&q, view.rays.dir);
    out.rays.dir_x = apply(&q, view.rays.dir_x);
    out.rays.dir_y = apply(&q, view.rays.dir_y);
    out.forward = apply(&q, view.forward);
    let b = at([view.bend.at[0], GROUND, view.bend.at[1]]);
    out.bend.at = [b[0], b[2]];
    out
}

/// A camera inside `guard` round `view`: turned by at most `share` of its angle about a seeded
/// axis (`roll`: about the camera's own forward axis), its eye moved within `share` of its radius.
fn inside(view: &CoreView, guard: Guard, share: f32, roll: bool, r: &mut Rng) -> CoreView {
    let axis = if roll {
        view.forward
    } else {
        let u = r.ball();
        let n = dot3(u, u).sqrt().max(1e-3);
        u.map(|v| v / n)
    };
    let angle = if roll { share * guard.turn } else { r.range(0.0, share * guard.turn) };
    let t = r.ball().map(|v| v * share * guard.eye);
    moved(view, rotation(axis, angle), t)
}

// --- what a list draws -------------------------------------------------------------------------

/// What a list draws: each camera entry's place on its lap (a layered brick with its band's
/// voxel size) and each direction it submits; each grown plant's slot, copy and direction;
/// each sun cast's place and lap.
#[derive(Default)]
struct Drawn {
    cam: BTreeSet<([u32; 3], u32, u8)>,
    plants: BTreeSet<(u32, [u32; 3], u8)>,
    casts: BTreeSet<([u32; 3], [u32; 2])>,
}

fn bits(p: [f32; 4]) -> [u32; 3] {
    [p[0].to_bits(), p[1].to_bits(), p[2].to_bits()]
}

/// What the list `l`, just built by `b` (a static or whole part, from copy 0), draws.
fn drawn(b: &FineBooks, l: &FineLists) -> Drawn {
    let logical = b.cover_data.logical(&b.entry_buf.rows, &b.entry_buf.candles);
    let logical: Vec<EntryGpu> = logical.chunks_exact(std::mem::size_of::<EntryGpu>()).map(bytemuck::pod_read_unaligned).collect();
    assert!(l.steps.is_none(), "fixture: every draw direct");
    let mut out = Drawn::default();
    for d in &l.draws {
        for e in &logical[d.first as usize..(d.first + d.count) as usize] {
            for dir in (0..6u8).filter(|k| d.dirs >> k & 1 != 0) {
                if e.sway[2] > 0.5 {
                    out.plants.insert((e.sway[0] as u32, bits(e.pos), dir));
                } else {
                    let layered = e.sway[2] == -2.0;
                    out.cam.insert((bits(e.pos), if layered { e.pos[3].to_bits() } else { u32::MAX }, dir));
                }
            }
        }
    }
    if let Some(s) = &l.sun {
        for d in &s.draws {
            for e in &b.entry_buf.rows[d.first as usize..(d.first + d.count) as usize] {
                out.casts.insert((bits(e.pos), [e.cast[0].to_bits(), e.cast[1].to_bits()]));
            }
        }
    }
    out
}

/// One static list for `view` from fresh books.
fn static_list(all: &[FineInstance], view: CoreView, guard: Guard, w: World, sw: Switches) -> (FineBooks, FineLists, Record) {
    let mut b = books(all.to_vec(), Part::Static);
    let mut rec = Record::default();
    let lists = b.build(&job(view, guard, w, Some(receivers(&view, w)), sw, Picture::none()), &mut rec);
    (b, lists, rec)
}

/// The copy of a grown plant at `root` nearest `eye` (every copy round the ring, and round the
/// torus): where it is drawn when nothing is held.
fn nearest_copy(root: [f32; 3], eye: [f32; 3], w: World) -> [u32; 3] {
    let pos = [root[0] + 0.5, root[1], root[2] + 0.5];
    let zs: &[f32] = if w.wrap_z { &[-1.0, 0.0, 1.0] } else { &[0.0] };
    let mut best = (f32::INFINITY, [0u32; 3]);
    for kx in [-1.0f32, 0.0, 1.0] {
        for &kz in zs {
            let p = [pos[0] + kx * w.width as f32, pos[1], pos[2] + kz * w.depth as f32];
            let d2 = (0..3).map(|i| (p[i] - eye[i]).powi(2)).sum::<f32>();
            if d2 < best.0 {
                best = (d2, bits([p[0], p[1], p[2], 0.0]));
            }
        }
    }
    best.1
}

#[derive(Default, Debug)]
struct Checked {
    cameras: usize,
    /// Plant directions on a copy only the guard camera sees nearest (a pick, not checked).
    flipped: usize,
    /// Plant directions the exact lists draw.
    exact_plants: usize,
    refused: usize,
    cam: usize,
    plants: usize,
    casts: usize,
}

/// **The superset law for one list**: for each of `cams` that the guarded list for `list` fits,
/// every camera entry direction, every sun cast, and every plant direction on the copy both
/// cameras see nearest, that the exact list for it draws, is in the guarded list.
fn superset(what: &str, all: &[FineInstance], list: CoreView, guard: Guard, w: World, cams: &[CoreView]) -> Checked {
    let sw = switches(false, true);
    let (gb, guarded, _) = static_list(all, list, guard, w, sw);
    assert!(!guarded.capped(), "{what}: fixture: the guarded list is within its caps");
    let g = drawn(&gb, &guarded);
    let roots: std::collections::HashMap<u32, [f32; 3]> = all.iter().filter_map(|i| match i.place {
        FinePlace::Grown { root, plant: Some(s), .. } => Some((s, root)),
        _ => None,
    }).collect();
    let mut c = Checked::default();
    for (n, v) in cams.iter().enumerate() {
        if !guarded.fits(v, SIZE, SIZE, sw, EPOCH) {
            c.refused += 1;
            continue;
        }
        c.cameras += 1;
        let (eb, exact, _) = static_list(all, *v, Guard::EXACT, w, sw);
        assert!(!exact.capped(), "{what}: fixture: the exact list is within its caps");
        let e = drawn(&eb, &exact);
        let missing: Vec<_> = e.cam.difference(&g.cam).collect();
        assert!(missing.is_empty(), "{what}, camera {n}: {} of {} camera entry directions missing from the guarded list, e.g. {:?}",
            missing.len(), e.cam.len(), &missing[..missing.len().min(3)]);
        let missing: Vec<_> = e.casts.difference(&g.casts).collect();
        assert!(missing.is_empty(), "{what}, camera {n}: {} of {} sun casts missing, e.g. {:?}", missing.len(), e.casts.len(), &missing[..missing.len().min(3)]);
        // A grown plant's copy is the list camera's pick (as its level): on the copy both
        // cameras see nearest (a perspective camera's pick), the guarded list draws it in every
        // direction the exact list does; on any copy both lists draw, the same. A plant whose
        // nearest copy differs between the two cameras (half a lap away round the torus) is
        // counted, not checked.
        let g_copies: BTreeSet<(u32, [u32; 3])> = g.plants.iter().map(|p| (p.0, p.1)).collect();
        let parallel = v.view_proj[0][3] == 0.0 && v.view_proj[1][3] == 0.0 && v.view_proj[2][3] == 0.0;
        let mut plants = 0;
        for p in &e.plants {
            let near = (!parallel).then(|| nearest_copy(roots[&p.0], v.eye, w)).filter(|&c| c == nearest_copy(roots[&p.0], list.eye, w));
            if near == Some(p.1) || g_copies.contains(&(p.0, p.1)) {
                assert!(g.plants.contains(p), "{what}, camera {n}: plant {} direction {} on its copy {:?} missing", p.0, p.2, p.1);
                plants += 1;
            } else {
                c.flipped += 1;
            }
        }
        c.exact_plants += e.plants.len();
        c.cam += e.cam.len();
        c.casts += e.casts.len();
        c.plants += plants;
    }
    c
}

/// **The superset law with roll and turns about any axis** (the guard's turn is "about any
/// axis, roll too"), on a torus, at two guards: cameras turned about their own forward axis
/// and about seeded axes, their eyes moved, each `fits` accepts, the guarded list holds all
/// their exact lists draw.
#[test]
fn a_guarded_list_holds_what_rolled_and_turned_cameras_draw() {
    let w = World { width: 512, height: H, depth: 512, wrap_z: true };
    let all = scatter(17, [256.0, 256.0], 120.0, 260, 40, 60.0);
    let mut r = Rng(23);
    let mut total = Checked::default();
    for (guard, cam) in [
        (Guard { eye: 3.0, turn: 3f32.to_radians() }, CoreCamera::perspective([250.0, GROUND, 262.0], 35.0, 32.0, 50.0, 110.0)),
        (Guard { eye: 8.0, turn: 8f32.to_radians() }, CoreCamera::perspective([262.0, GROUND, 250.0], 210.0, 48.0, 60.0, 90.0)),
    ] {
        let list = cam.view(SIZE);
        let cams: Vec<CoreView> = (0..6).map(|n| inside(&list, guard, 0.95, n < 2, &mut r)).collect();
        let c = superset(&format!("roll, guard {guard:?}"), &all, list, guard, w, &cams);
        assert_eq!(c.refused, 0, "every camera turned and moved within 95% of the guard fits ({c:?})");
        total.cameras += c.cameras;
        total.flipped += c.flipped;
        total.cam += c.cam;
        total.plants += c.plants;
        total.casts += c.casts;
    }
    eprintln!("roll superset: {total:?}");
    assert!(total.cam > 1000 && total.plants > 100 && total.casts > 50, "fixture: the cameras draw enough to test ({total:?})");
}

/// **The superset law under a bent horizon and haze** (a torus, where haze culls far laps):
/// cameras inside the guard keep the list's bend and haze, their bend point moving with them.
#[test]
fn a_guarded_list_holds_what_cameras_draw_under_a_bent_horizon_and_haze() {
    let w = World { width: 256, height: H, depth: 256, wrap_z: true };
    let all = scatter(29, [128.0, 128.0], 126.0, 300, 50, 54.0);
    let mut r = Rng(31);
    let guard = Guard { eye: 4.0, turn: 4f32.to_radians() };
    let mut list = CoreCamera::perspective([130.0, GROUND, 120.0], 120.0, 22.0, 60.0, 80.0).view(SIZE);
    list.bend = Bend { at: list.bend.at, k: 1.0 / (2.0 * 900.0), flat: 30.0 };
    list.haze_full = 300.0;
    assert!(!list.bend.is_flat());
    let cams: Vec<CoreView> = (0..6).map(|n| inside(&list, guard, 0.9, n == 0, &mut r)).collect();
    let c = superset("bend and haze", &all, list, guard, w, &cams);
    eprintln!("bend and haze superset: {c:?}");
    assert!(c.cameras >= 4, "most cameras inside the guard fit ({c:?})");
    assert!(c.cam > 300 && c.casts > 20, "fixture: the cameras draw enough to test ({c:?})");
}

/// **The superset law for grown plants across the ring's seam**: plants whose roots stand on
/// either side of x = 0 (= the width), a camera looking along the seam; every plant direction
/// on the copy both cameras see nearest is kept.
#[test]
fn a_guarded_list_holds_grown_plants_across_the_seam() {
    let w = World { width: 512, height: H, depth: 512, wrap_z: false };
    let mut all = Vec::new();
    let mut r = Rng(37);
    let mut key = 1u64;
    for slot in 0..160u32 {
        let x = if slot % 2 == 0 { r.range(506.0, 511.9) } else { r.range(0.0, 6.0) };
        all.push(grown(key, slot, x, r.range(180.0, 330.0), (r.f() * 4.0) as u8));
        key += 1;
    }
    for _ in 0..30 {
        all.push(building(key, BUILDING, r.range(-20.0, 20.0).rem_euclid(512.0), r.range(180.0, 330.0), r.range(0.0, 6.0)));
        key += 1;
    }
    let guard = Guard { eye: 3.0, turn: 3f32.to_radians() };
    let mut total = Checked::default();
    for cam in [
        CoreCamera::perspective([511.0, GROUND, 240.0], 0.0, 30.0, 55.0, 70.0),
        CoreCamera::perspective([1.0, GROUND, 260.0], 270.0, 35.0, 55.0, 50.0),
    ] {
        let list = cam.view(SIZE);
        let cams: Vec<CoreView> = (0..6).map(|n| inside(&list, guard, 0.95, n == 0, &mut r)).collect();
        let c = superset("seam", &all, list, guard, w, &cams);
        assert_eq!(c.refused, 0, "{c:?}");
        total.cameras += c.cameras;
        total.flipped += c.flipped;
        total.cam += c.cam;
        total.plants += c.plants;
        total.casts += c.casts;
    }
    eprintln!("seam superset: {total:?}");
    assert!(total.plants > 200, "fixture: the seam's plants are drawn ({total:?})");
}

/// **The superset law for a parallel camera**: moved and turned within the guard (a turned
/// parallel camera has no eye to test faces against, so every direction must stay).
#[test]
fn a_guarded_list_holds_what_parallel_cameras_draw() {
    let w = World { width: 512, height: H, depth: 512, wrap_z: false };
    let all = scatter(41, [256.0, 256.0], 40.0, 240, 30, 30.0);
    let mut r = Rng(43);
    let guard = Guard { eye: 3.0, turn: 3f32.to_radians() };
    let list = CoreCamera::orthographic([256.0, GROUND, 256.0], 60.0, 40.0, 40.0).view(SIZE);
    assert!(list.view_proj[0][3] == 0.0 && list.view_proj[1][3] == 0.0 && list.view_proj[2][3] == 0.0, "fixture: a parallel view");
    let cams: Vec<CoreView> = (0..6).map(|n| inside(&list, guard, 0.95, n == 0, &mut r)).collect();
    let c = superset("parallel", &all, list, guard, w, &cams);
    eprintln!("parallel superset: {c:?}");
    assert_eq!(c.refused, 0, "{c:?}");
    // A parallel view draws no grown plant fine (the exact lists draw none), so the law here
    // covers the camera entries and the sun casts.
    assert!(c.cam > 300 && c.casts > 20, "fixture: the cameras draw enough to test ({c:?})");
}

/// **`fits` refuses what the implementer's fixture does not reach**: a roll past the turn (and
/// takes one within it), a turn about a slanted axis past the angle, a parallel camera moved
/// past the radius, turned past the angle or zoomed, and another haze or bend strength.
#[test]
fn fits_refuses_a_roll_a_parallel_move_and_another_haze_or_bend() {
    let w = World { width: 512, height: H, depth: 512, wrap_z: false };
    let all = scatter(47, [256.0, 256.0], 60.0, 40, 10, 0.0);
    let sw = switches(false, true);
    let guard = Guard { eye: 4.0, turn: 3f32.to_radians() };
    let none = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    for (name, cam) in [
        ("perspective", CoreCamera::perspective([256.0, GROUND, 256.0], 40.0, 30.0, 50.0, 90.0)),
        ("parallel", CoreCamera::orthographic([256.0, GROUND, 256.0], 40.0, 30.0, 90.0)),
    ] {
        let mut list = cam.view(SIZE);
        list.bend = Bend { at: list.bend.at, k: 1.0 / 2000.0, flat: 20.0 };
        list.haze_full = 250.0;
        let (_, lists, _) = static_list(&all, list, guard, w, sw);
        assert!(!lists.capped());
        let fits = |v: &CoreView| lists.fits(v, SIZE, SIZE, sw, EPOCH);
        assert!(fits(&list), "{name}: its own view");
        let roll = |deg: f32| moved(&list, rotation(list.forward, deg.to_radians()), [0.0; 3]);
        assert!(fits(&roll(2.8)) && fits(&roll(-2.8)), "{name}: a roll within the turn fits");
        assert!(!fits(&roll(3.3)) && !fits(&roll(-3.3)), "{name}: a roll past the turn is refused");
        let slant = [0.6f32, 0.0, 0.8];
        assert!(fits(&moved(&list, rotation(slant, 2.8f32.to_radians()), [0.0; 3])), "{name}: a turn about a slanted axis within the angle");
        assert!(!fits(&moved(&list, rotation(slant, 3.3f32.to_radians()), [0.0; 3])), "{name}: a turn about a slanted axis past the angle");
        let diag = [1.0f32, 1.0, 1.0].map(|v| v / 3f32.sqrt());
        assert!(fits(&moved(&list, none, diag.map(|v| v * 3.9))), "{name}: an eye 3.9 voxels off along a diagonal");
        assert!(!fits(&moved(&list, none, diag.map(|v| v * 4.2))), "{name}: an eye 4.2 voxels off along a diagonal");
        assert!(fits(&moved(&list, rotation(slant, 2.0f32.to_radians()), [2.5, -1.0, 1.5])), "{name}: moved and turned within both");
        let mut hazy = list;
        hazy.haze_full = 260.0;
        assert!(!fits(&hazy), "{name}: another haze");
        let mut bent = list;
        bent.bend.k *= 1.5;
        assert!(!fits(&bent), "{name}: another bend strength");
        let mut flat = list;
        flat.bend.k = 0.0;
        assert!(!fits(&flat), "{name}: no bend");
    }
    // A parallel list refuses a perspective camera.
    let ortho = CoreCamera::orthographic([256.0, GROUND, 256.0], 40.0, 30.0, 90.0);
    let list = ortho.view(SIZE);
    let (_, lists, _) = static_list(&all, list, guard, w, sw);
    let Projection::Orthographic = ortho.projection else { unreachable!() };
    let persp = CoreCamera { projection: Projection::Perspective { fov_y_deg: 50.0 }, ..ortho }.view(SIZE);
    assert!(!lists.fits(&persp, SIZE, SIZE, sw, EPOCH), "a parallel list refuses a perspective camera");
}

/// **A parallel camera zoomed is another projection**: `fits` must refuse it, since the zoomed
/// picture shows ground the list's frustum (widened only by the guard's radius and turn) never
/// held. A plan-view camera 400 voxels tall zoomed out by a fifth shows 40 voxels more at the
/// top and bottom and 71 at each side; the guarded list for the first must not be taken for it.
#[test]
fn fits_refuses_a_parallel_camera_zoomed_out() {
    let w = World { width: 1024, height: H, depth: 1024, wrap_z: false };
    let all = scatter(67, [512.0, 512.0], 420.0, 0, 3000, 0.0);
    let guard = Guard { eye: 4.0, turn: 3f32.to_radians() };
    let ortho = CoreCamera::orthographic([512.0, GROUND, 512.0], 0.0, 89.0, 400.0);
    let list = ortho.view(SIZE);
    for k in [1.2f32] {
        let zoomed = CoreCamera { zoom: ortho.zoom * k, ..ortho }.view(SIZE);
        let c = superset(&format!("zoomed {k}"), &all, list, guard, w, &[zoomed]);
        eprintln!("zoomed {k}: {c:?}");
        assert_eq!(c.refused, 1, "a parallel camera zoomed by {k} is another projection: fits refuses it");
    }
}

// --- caps ---------------------------------------------------------------------------------------

/// Huts on a grid `n` by `n`, `step` voxels apart, from `at`.
fn huts(n: u32, step: f32, at: [f32; 2]) -> Vec<FineInstance> {
    let mut out = Vec::new();
    for i in 0..n {
        for j in 0..n {
            out.push(building(1 + u64::from(i * n + j), HUT, at[0] + step * i as f32, at[1] + step * j as f32, 0.0));
        }
    }
    out
}

/// **A list whose sun casts overflow the room is capped by the build** (and only then): 41,616
/// huts all in view of a camera high over a 2,048 ring cast into the whole sun map (no receiver
/// tiles), so its camera entries fit the static share and its casts do not; it fits its own
/// view alone. The same list with 1,600 huts is not capped and fits a camera inside its guard.
#[test]
fn a_list_whose_casts_overflow_is_capped_and_fits_its_own_view_alone() {
    let w = World { width: 2048, height: H, depth: 2048, wrap_z: false };
    let guard = Guard { eye: 4.0, turn: 2f32.to_radians() };
    let view = CoreCamera::perspective([1024.0, GROUND, 1024.0], 0.0, 89.0, 60.0, 540.0).view(SIZE);
    let near = moved(&view, [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], [1.0, 0.5, -1.0]);
    let sw = switches(false, true);
    let mut results = Vec::new();
    for (n, step) in [(204u32, 2.5f32), (40, 12.0)] {
        let all = huts(n, step, [1024.0 - 255.0, 1024.0 - 255.0]);
        let mut b = books(all, Part::Static);
        let path = super::super::SunPath::Raster { terrain_ray: false, coarse: true, small: false, draw_only: false };
        let raster = Frame::new(path, (w.width, w.height, w.depth), false, SUN).unwrap();
        let lists = b.build(&job(view, guard, w, Some(raster), sw, Picture::none()), &mut Record::default());
        results.push((n * n, lists.stats.instances, lists.stats.entries, lists.capped(),
            lists.fits(&view, SIZE, SIZE, sw, EPOCH), lists.fits(&near, SIZE, SIZE, sw, EPOCH)));
    }
    eprintln!("casts cap: (huts, instances drawn, entries, capped, fits own, fits near) {results:?}");
    let (huts_n, drawn_n, entries, capped, own, near_fits) = results[0];
    assert_eq!(drawn_n, huts_n, "fixture: every hut is drawn (no instance or camera-entry cap)");
    assert!(entries as usize >= (ALL - SHARE) * 9 / 10, "fixture: the casts filled the static share ({entries})");
    assert!(capped, "a list whose casts overflow its room is capped");
    assert!(own && !near_fits, "a capped list fits its own view alone");
    let (_, _, _, capped, own, near_fits) = results[1];
    assert!(!capped && own && near_fits, "the same list within its room is not capped and fits a camera inside its guard");
}

/// **A list whose instances overflow the static share is capped by the build**: 62,500 huts in
/// view (more than the static share's 61,440 figure rows), shadows off; it fits its own view
/// alone.
#[test]
fn a_list_whose_instances_overflow_is_capped_and_fits_its_own_view_alone() {
    let w = World { width: 2048, height: H, depth: 2048, wrap_z: false };
    let guard = Guard { eye: 4.0, turn: 2f32.to_radians() };
    let view = CoreCamera::perspective([1024.0, GROUND, 1024.0], 0.0, 89.0, 60.0, 540.0).view(SIZE);
    let near = moved(&view, [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], [1.0, 0.5, -1.0]);
    let sw = switches(false, false);
    let mut b = books(huts(250, 2.0, [1024.0 - 250.0, 1024.0 - 250.0]), Part::Static);
    let lists = b.build(&job(view, guard, w, None, sw, Picture::none()), &mut Record::default());
    eprintln!("instances cap: drawn {}, entries {}, dropped {}, capped {}", lists.stats.instances, lists.stats.entries, lists.stats.dropped, lists.capped());
    assert!(lists.stats.instances as usize <= ALL - SHARE, "the static list keeps to its share of rows");
    assert!(lists.stats.instances as usize >= ALL - SHARE - 64, "fixture: the share is really filled");
    assert!(lists.capped(), "a list whose instances overflow its room is capped");
    assert!(lists.fits(&view, SIZE, SIZE, sw, EPOCH) && !lists.fits(&near, SIZE, SIZE, sw, EPOCH), "a capped list fits its own view alone");
}

// --- the split frame's regions ------------------------------------------------------------------

/// A split frame's two lists for `view`, as the pass makes them (the static walk and lay into
/// one record, the dynamic list into another, one sun window from the map), each from fresh
/// books: the static books hold `still`, the dynamic `animals` posed by one row. Two frames
/// (the second walks the cover's resident patches); the lists are the second's, the records
/// both frames' writes in order.
struct Split {
    s: FineLists,
    d: FineLists,
    rs: Record,
    rd: Record,
}

fn split(still: &[FineInstance], animals: &[FineInstance], frame: &FigureFrame, view: CoreView, w: World, now: f64) -> Split {
    let sw = switches(true, true);
    let mut sb = books(still.to_vec(), Part::Static);
    let mut db = FineBooks::dynamic(&sb);
    db.set_instances(animals.to_vec(), LodLook::default(), None);
    db.set_poses(vec![[[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]]]);
    let raster = receivers(&view, w);
    let (mut rs, mut rd) = (Record::default(), Record::default());
    let mut lists = None;
    for t in [now - 0.05, now] {
        let mut still_job = job(view, Guard::EXACT, w, Some(raster.clone()), sw, Picture::none());
        still_job.now = t;
        let mut job = job(view, Guard::EXACT, w, Some(raster.clone()), sw, Picture { figures: frame, unposed: &[], live: None });
        job.now = t;
        let walked = sb.walk(&still_job, &mut rs);
        let animals = db.walk(&job, &mut rd);
        let window = sun_window(&job, &[&walked, &animals]);
        let s = sb.lay(&still_job, walked, window, &mut rs);
        let d = db.lay(&job, animals, window, &mut rd);
        lists = Some((s, d));
    }
    let (s, d) = lists.unwrap();
    Split { s, d, rs, rd }
}

/// Everything about a list that names an address: its draws, steps, figure rows, sun draws.
fn addresses(l: &FineLists) -> String {
    format!("{:?} {:?} {:?} {:?} {:?}", l.draws, l.steps, l.figs, l.sun.as_ref().map(|s| (&s.draws, &s.steps)), l.hidden_plants.iter().map(|h| h.slot).collect::<Vec<_>>())
}

fn ops(r: &Record) -> (String, &[u8]) {
    (format!("{:?}", r.ops), &r.bytes)
}

/// The byte ranges each buffer of `r` is written in.
fn writes(r: &Record, to: Dev) -> Vec<(u64, u64)> {
    r.ops.iter().filter_map(|op| match *op {
        Op::Write { to: t, offset, len, .. } if t == to => Some((offset, offset + len as u64)),
        _ => None,
    }).collect()
}

fn animals(n: u32, step: f32, at: [f32; 2]) -> Vec<FineInstance> {
    let side = (n as f32).sqrt().ceil() as u32;
    (0..n).map(|i| posed(10_000 + u64::from(i), at[0] + step * (i % side) as f32, at[1] + step * (i / side) as f32)).collect()
}

/// **Address independence, both ways, and each list in its own regions.** A split frame's static
/// list (plants, cover, buildings) writes the same bytes to the same places and draws the same
/// records when only the animals change (two, eleven, or 4,225 of them: past the dynamic
/// share); the dynamic list (posed animals and figures) writes and draws the same when only the
/// plants and cover change. The static list writes no bones, no sun uniform and no dynamic
/// records, and only rows and copies below 61,440; the dynamic list writes rows and copies from
/// 61,440 to 65,536 (never the copy list's header), its records into its own buffer, and keeps
/// to its 4,096: past them the nearest animals are drawn. Merged, the static figure rows start
/// past the dynamic share.
#[test]
fn each_list_of_a_split_frame_keeps_its_addresses_whatever_the_other_holds() {
    assert_eq!((max_entries(), dyn_share()), (ALL, SHARE), "the default caps");
    let w = World { width: 512, height: H, depth: 512, wrap_z: false };
    let view = CoreCamera::perspective([256.0, GROUND, 256.0], 20.0, 50.0, 60.0, 120.0).view(SIZE);
    let plants_a = scatter(53, [256.0, 256.0], 70.0, 220, 30, 40.0);
    let plants_b = scatter(59, [256.0, 256.0], 70.0, 140, 12, 54.0);
    let few = {
        let mut a = animals(2, 5.0, [250.0, 250.0]);
        a.push(follower(9_001, 501));
        a.push(follower(9_002, 502));
        a
    };
    let more = {
        let mut a = animals(9, 4.0, [244.0, 244.0]);
        a.push(follower(9_001, 501));
        a.push(follower(9_002, 502));
        a
    };
    let crowd = animals(4_225, 1.2, [217.0, 217.0]);
    let frame = figure_frame(vec![body(501, [262.0, GROUND, 252.0]), body(502, [248.0, GROUND, 266.0])]);
    let none = figure_frame(Vec::new());
    let a = split(&plants_a, &few, &frame, view, w, 1.0);
    let b = split(&plants_a, &more, &frame, view, w, 1.0);
    let c = split(&plants_a, &crowd, &none, view, w, 1.0);
    let d = split(&plants_b, &few, &frame, view, w, 1.0);
    // Fixture: each list draws, casts and holds cover; the dynamic list figures and poses.
    assert!(a.s.stats.instances > 50 && a.s.has_cover && a.s.sun.as_ref().is_some_and(|s| !s.draws.is_empty()),
        "fixture: the static list draws ({} instances, cover {}, sun draws {:?})", a.s.stats.instances, a.s.has_cover, a.s.sun.as_ref().map(|s| s.draws.len()));
    assert_eq!(a.d.stats.instances, 4, "fixture: the dynamic list draws its four animals");
    assert!(b.d.stats.instances > a.d.stats.instances && d.s.stats.instances != a.s.stats.instances, "fixture: the counts differ");
    assert!(a.d.hidden.iter().all(|&h| h), "fixture: the followed figures are hidden");
    // The static list does not move with the animals.
    for (other, what) in [(&b, "eleven animals"), (&c, "4,225 animals")] {
        assert!(ops(&a.rs) == ops(&other.rs), "static writes changed with {what}");
        assert_eq!(addresses(&a.s), addresses(&other.s), "static draws changed with {what}");
    }
    // The dynamic list does not move with the plants and cover.
    assert!(ops(&a.rd) == ops(&d.rd), "dynamic writes changed with the plants and cover");
    assert_eq!(addresses(&a.d), addresses(&d.d), "dynamic draws changed with the plants and cover");
    // Regions.
    let row = |i: usize| CANDLE_BYTES + i as u64 * ENTRY_BYTES;
    let copy = |i: usize| (COPY_HEADER + i as u64) * COPY_WORD;
    for (sp, what) in [(&a, "two"), (&c, "4,225")] {
        for (lo, hi) in writes(&sp.rs, Dev::Arena) {
            assert!(hi <= row(ALL - SHARE), "{what}: a static entry write {lo}..{hi} past row 61,440");
        }
        for (lo, hi) in writes(&sp.rs, Dev::Cover) {
            assert!(hi <= copy(ALL - SHARE) || lo >= copy(ALL), "{what}: a static copy write {lo}..{hi} in the dynamic share");
        }
        for to in [Dev::Bones, Dev::Sun, Dev::DynArgs] {
            assert!(writes(&sp.rs, to).is_empty(), "{what}: the static list writes {to:?}");
        }
        for (lo, hi) in writes(&sp.rd, Dev::Arena) {
            assert!(lo >= row(ALL - SHARE) && hi <= row(ALL), "{what}: a dynamic entry write {lo}..{hi} outside rows 61,440..65,536");
        }
        for (lo, hi) in writes(&sp.rd, Dev::Cover) {
            assert!(lo >= copy(ALL - SHARE) && hi <= copy(ALL), "{what}: a dynamic copy write {lo}..{hi} outside copies 61,440..65,536");
        }
        assert!(writes(&sp.rd, Dev::Args).is_empty(), "{what}: the dynamic list writes the static records");
        assert!(!writes(&sp.rd, Dev::DynArgs).is_empty() && !writes(&sp.rd, Dev::Sun).is_empty(), "{what}: the dynamic list writes its records and the sun uniform");
        for dr in sp.d.draws.iter().chain(sp.d.sun.iter().flat_map(|s| &s.draws)) {
            assert!(dr.first as usize >= ALL - SHARE && (dr.first + dr.count) as usize <= ALL, "{what}: a dynamic draw {}..{} outside its share", dr.first, dr.first + dr.count);
        }
        for dr in sp.s.draws.iter().chain(sp.s.sun.iter().flat_map(|s| &s.draws)) {
            assert!((dr.first + dr.count) as usize <= ALL - SHARE, "{what}: a static draw {}..{} in the dynamic share", dr.first, dr.first + dr.count);
        }
    }
    // Past its share the dynamic list draws the share, the nearest animals.
    assert_eq!(c.d.stats.instances as usize, SHARE, "4,225 animals in view: the dynamic list draws its 4,096");
    let eye = view.eye;
    let dist = |i: &FineInstance| match i.place {
        FinePlace::Posed { pos, .. } => (0..3).map(|k| (pos[k] - eye[k]).powi(2)).sum::<f32>(),
        _ => unreachable!(),
    };
    let kept: BTreeSet<u64> = c.d.picks.iter().map(|p| p.key).collect();
    assert_eq!(kept.len(), SHARE);
    let far_kept = crowd.iter().filter(|i| kept.contains(&i.key)).map(dist).fold(0f32, f32::max);
    let near_cut = crowd.iter().filter(|i| !kept.contains(&i.key)).map(dist).fold(f32::INFINITY, f32::min);
    assert!(far_kept <= near_cut * (1.0 + 1e-5), "the nearest animals are kept: farthest kept {far_kept}, nearest cut {near_cut}");
    // Merged, the static figure rows follow the dynamic share.
    let static_figs = a.s.figs.clone();
    let merged = FineLists::merge(a.s, a.d);
    assert_eq!(merged.more_figs.as_ref().map(|m| (m.0 as usize, m.1.clone())), Some((SHARE, static_figs)), "the static figure rows start at 4,096");
}

/// **An animal is drawn and hidden by this picture's dynamic list, whatever static list it is
/// merged with**: a static list built for an older camera and clock, merged with the dynamic
/// list built for this picture (its figure moved), hides this picture's followed figure and
/// carries this picture's figure rows and its animals' draws, not the older picture's.
#[test]
fn an_animal_is_drawn_and_hidden_by_this_pictures_list_whatever_the_static_lists_age() {
    let w = World { width: 512, height: H, depth: 512, wrap_z: false };
    let plants = scatter(61, [256.0, 256.0], 60.0, 80, 10, 30.0);
    let animals = vec![posed(20_001, 252.0, 250.0), follower(20_002, 700)];
    let old_view = CoreCamera::perspective([250.0, GROUND, 250.0], 20.0, 50.0, 60.0, 120.0).view(SIZE);
    let view = CoreCamera::perspective([254.0, GROUND, 251.0], 23.0, 50.0, 60.0, 120.0).view(SIZE);
    // This picture's figures: an unrelated body first, the followed one second.
    let frame = figure_frame(vec![body(699, [240.0, GROUND, 240.0]), body(700, [261.0, GROUND, 257.0])]);
    let old = split(&plants, &animals, &figure_frame(vec![body(700, [255.0, GROUND, 249.0])]), old_view, w, 0.5);
    let now = split(&plants, &animals, &frame, view, w, 1.0);
    let d_figs = now.d.figs.clone();
    let d_hidden = now.d.hidden.clone();
    let d_draws = format!("{:?}", now.d.draws);
    assert_eq!(d_hidden, vec![false, true], "this picture's followed figure is hidden, the other drawn coarse");
    let merged = FineLists::merge(old.s, now.d);
    assert_eq!(merged.hidden, d_hidden, "merged with an older static list, the figure hidden is this picture's");
    assert_eq!(merged.figs, d_figs, "the animals' figure rows are this picture's");
    let dynamic: Vec<String> = merged.draws.iter().filter(|d| d.first as usize >= ALL - SHARE).map(|d| format!("{d:?}")).collect();
    assert_eq!(format!("[{}]", dynamic.join(", ")), d_draws, "the merged frame draws this picture's animal draws");
}

//! **FINE-BOOKS C4: the guard's laws on the books alone** (no device): a static list made with
//! a guard holds everything an exact list for any camera inside the guard draws, `fits` takes
//! exactly the cameras inside, and a zero guard changes nothing. Also prints what a guard costs
//! (`cargo test ... guard -- --nocapture`).

use std::collections::BTreeSet;

use super::super::camera::CoreCamera;
use super::super::life::raster_sun::Frame;
use super::*;

const SIZE: (u32, u32) = (1280, 720);
const H: u32 = 64;
const SUN: [f32; 3] = [0.35, 1.0, 0.2];
const GROUND: f32 = 8.0;

/// splitmix64 in `0..1`.
/// A square world `side` voxels each way, a ring or a torus (`wrap`): its cover bricks in the
/// middle 512 square every 8 voxels, its plants and buildings all over.
#[derive(Clone, Copy, Debug)]
struct Map {
    side: u32,
    wrap: bool,
}

const MAPS: [Map; 4] = [Map { side: 2048, wrap: false }, Map { side: 2048, wrap: true }, Map { side: 512, wrap: false }, Map { side: 512, wrap: true }];

impl Map {
    fn world(self) -> World {
        World { width: self.side, height: H, depth: self.side, wrap_z: self.wrap }
    }

    fn block(self) -> std::ops::Range<u32> {
        self.side / 2 - 256..self.side / 2 + 256
    }

    fn name(self) -> String {
        format!("{} {}", self.side, if self.wrap { "torus" } else { "ring" })
    }
}

fn next(state: &mut u64) -> f32 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    ((z ^ (z >> 31)) >> 40) as f32 / (1u64 << 24) as f32
}

fn model(name: &str, finest: f32, levels: usize, cells: impl IntoIterator<Item = [i32; 3]>) -> Model {
    use crate::fine::{Colour, Fill, Grid, ModelSpec};
    Model::build(
        &ModelSpec { name: name.into(), finest, anchor: [0.0; 3], levels, fill: Fill::Ball, rigged: false },
        Grid::from_cells(cells.into_iter().map(|c| (c, 0u16, 0))),
        vec![Colour { base: [0.3, 0.6, 0.2], emit: None }],
    )
    .unwrap()
}

/// Cover bricks (layered, four levels), a plant (three), a building (two).
fn models() -> Vec<Model> {
    let cover = model("cover", 0.125, 4, (0..8).flat_map(|x| (0..8).map(move |z| [x, 0, z])));
    let plant = model("plant", 0.25, 3, (0..4).flat_map(|x| (0..12).flat_map(move |y| (0..4).map(move |z| [x, y, z]))));
    let building = model("building", 0.5, 2, (0..6).flat_map(|x| (0..5).flat_map(move |y| (0..6).map(move |z| [x, y, z]))));
    vec![cover, plant, building]
}

/// Grown plants, buildings, then the cover bricks (the grid starts at the first layered one),
/// each at a place of its own over the whole map.
fn instances(m: Map) -> Vec<FineInstance> {
    let (w, d) = (m.side, m.side);
    let mut st = 41u64;
    let mut out = Vec::new();
    let mut key = 1u64;
    for slot in 0..600u32 {
        let root = [(next(&mut st) * w as f32).floor(), GROUND, (next(&mut st) * d as f32).floor()];
        let morph = PlantMorph { handover: 1.0, ..PlantMorph::standing(0, [0; 4]) };
        let place = FinePlace::Grown { root, quarter: (next(&mut st) * 4.0) as u8, plant: Some(slot), exponent: 1.0, top: 6.0, morph };
        out.push(FineInstance { key, model: 1, place });
        key += 1;
    }
    for _ in 0..80 {
        let pos = [next(&mut st) * w as f32, GROUND, next(&mut st) * d as f32];
        out.push(FineInstance { key, model: 2, place: FinePlace::Building { pos, heading: next(&mut st) * 6.28 } });
        key += 1;
    }
    for x in m.block().step_by(8) {
        for z in m.block().step_by(8) {
            let pos = [x as f32 + 0.25, GROUND, z as f32 + 0.75];
            out.push(FineInstance { key, model: 0, place: FinePlace::Meadow { pos, layered: true, still: false } });
            key += 1;
        }
    }
    out
}

/// Static books holding `models` and `instances`, their models put through a record (no device).
fn books(models: &[Model], instances: &[FineInstance]) -> FineBooks {
    let slots = entry_slots();
    let mut b = FineBooks::new(FineScene::default(), Vec::new(), Slots::new(slots, slots), u64::from(slots) * 8, 1 << 28, 1024, 0,
        resident::CoverData::new());
    let mut rec = Record::default();
    for (i, m) in models.iter().enumerate() {
        assert!(b.put_model(&mut rec, i, m.clone()).unwrap());
    }
    b.set_instances(instances.to_vec(), LodLook::default(), None);
    b.set_part(Part::Static);
    b
}

fn switches() -> Switches {
    Switches {
        shadows: true, shadow_plants: true, indexed: true, indirect: false, debug_levels: false, tiles: true, dirs_cull: true,
        cover_walk: true, tile: MeadowGrid::TILE, appear_s: 0.0, cover_far_px: 0.0, style: FineStyle::Skin, live_handed: false,
    }
}

/// The sun map's frame for `view` as `shadow_tiles` asks its receivers: the tiles (64 texels)
/// the view's frustum cut by the slab covers, projected along the sun.
fn receivers(view: &CoreView, m: Map) -> Frame {
    let (wrap, d) = (m.wrap, m.side);
    let path = super::super::SunPath::Raster { terrain_ray: false, coarse: true, small: false, draw_only: false };
    let mut f = Frame::new(path, (m.side, H, d), wrap, SUN).unwrap();
    let win = f.window.unwrap();
    let tile = 64.0;
    let row = (f.side / 64) as i32;
    let (mut xs, mut zs) = (vec![false; row as usize], vec![false; row as usize]);
    if let Some((x, z)) = crate::wgpu_backend::mesh_core::projected_extents(view, H as f32, (!wrap).then_some(d as f32), 1.0, [win.a, win.b]) {
        let range = |span: [f64; 2], origin: f32, scale: f32| {
            let half = 0.5 / scale;
            let t = |v: f32| (v - origin) * scale / tile;
            t(span[0] as f32 - half).floor() as i32..t(span[1] as f32 + half).ceil() as i32
        };
        let rx = range(x, win.x0, win.kx);
        for i in rx.start..rx.end.min(rx.start + row) {
            xs[i.rem_euclid(row) as usize] = true;
        }
        let rz = range(z, win.z0, win.kz);
        if wrap {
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

fn job(view: CoreView, guard: Guard, m: Map) -> Job<'static> {
    Job {
        view,
        size: SIZE,
        lod_size: SIZE,
        world: m.world(),
        now: 1.0,
        sun: SUN,
        raster: Some(receivers(&view, m)),
        marks: true,
        life_tips: false,
        sway_bound: None,
        switches: switches(),
        began: Instant::now(),
        picture: Picture::none(),
        guard,
        epoch: 7,
        census: false,
        oracle: None,
    }
}

/// What a list draws: each camera entry's place (its lap's), its level's voxel when layered
/// (the band's, not a pick), and each direction it shows; each grown plant's slot and
/// direction (its copy is a pick); each sun cast's place and lap.
#[derive(Default)]
struct Drawn {
    cam: BTreeSet<([u32; 3], u32, u8)>,
    plants: BTreeSet<(u32, u8)>,
    plant_at: BTreeSet<(u32, [u32; 3])>,
    casts: BTreeSet<([u32; 3], [u32; 2])>,
}

fn bits(p: [f32; 4]) -> [u32; 3] {
    [p[0].to_bits(), p[1].to_bits(), p[2].to_bits()]
}

/// One static list for `view` from fresh books: the list, what it draws, its record.
fn build(view: CoreView, guard: Guard, m: Map) -> (FineLists, Drawn, Record) {
    let mut b = books(&models(), &instances(m));
    let job = job(view, guard, m);
    let mut rec = Record::default();
    let walked = b.walk(&job, &mut rec);
    let window = sun_window(&job, &[&walked]);
    let lists = b.lay(&job, walked, window, &mut rec);
    let drawn = decode(&b, &lists);
    (lists, drawn, rec)
}

/// What the list `lists`, just built by `b`, draws.
fn decode(b: &FineBooks, lists: &FineLists) -> Drawn {
    let logical = b.cover_data.logical(&b.entry_buf.rows, &b.entry_buf.candles);
    let logical: Vec<EntryGpu> = logical.chunks_exact(std::mem::size_of::<EntryGpu>()).map(bytemuck::pod_read_unaligned).collect();
    let mut drawn = Drawn::default();
    assert!(lists.steps.is_none(), "every draw direct");
    for d in &lists.draws {
        for e in &logical[d.first as usize..(d.first + d.count) as usize] {
            let layered = e.sway[2] == -2.0;
            let plant = e.sway[2] > 0.5;
            for dir in (0..6).filter(|k| d.dirs >> k & 1 != 0) {
                if plant {
                    drawn.plants.insert((e.sway[0] as u32, dir));
                } else {
                    drawn.cam.insert((bits(e.pos), if layered { e.pos[3].to_bits() } else { u32::MAX }, dir));
                }
            }
            if plant {
                drawn.plant_at.insert((e.sway[0] as u32, bits(e.pos)));
            }
        }
    }
    if let Some(s) = &lists.sun {
        for d in &s.draws {
            for e in &b.entry_buf.rows[d.first as usize..(d.first + d.count) as usize] {
                drawn.casts.insert((bits(e.pos), [e.cast[0].to_bits(), e.cast[1].to_bits()]));
            }
        }
    }
    drawn
}

fn list_camera(st: &mut u64, m: Map) -> CoreCamera {
    let focus = [m.side as f32 * (0.42 + 0.16 * next(st)), GROUND, m.side as f32 * (0.42 + 0.16 * next(st))];
    CoreCamera::perspective(focus, next(st) * 360.0, 25.0 + 35.0 * next(st), 50.0, 90.0 + 60.0 * next(st))
}

/// A camera of the game's family (yaw and pitch, no roll) inside `guard` round `list`: its eye
/// within the radius, its turn within the angle (each at most `share` of the guard's).
fn inside(list: &CoreCamera, guard: Guard, share: f32, st: &mut u64) -> CoreCamera {
    let view = list.view(SIZE);
    loop {
        let t = guard.turn.to_degrees();
        let mut c = CoreCamera { yaw_deg: list.yaw_deg + (2.0 * next(st) - 1.0) * t, pitch_deg: list.pitch_deg + (2.0 * next(st) - 1.0) * t, ..*list };
        let (a, b) = (CameraFrame::of(&view), CameraFrame::of(&c.view(SIZE)));
        let frob = (0..3).map(|i| dist(a.axes[i], b.axes[i]).powi(2)).sum::<f32>().sqrt();
        if 2.0 * (frob / (2.0 * 2f32.sqrt())).asin() > share * guard.turn {
            continue;
        }
        let u = loop {
            let u = [0, 1, 2].map(|_| 2.0 * next(st) - 1.0);
            if dot3(u, u) <= 1.0 {
                break u;
            }
        };
        let eye = [0, 1, 2].map(|k| view.eye[k] + u[k] * share * guard.eye);
        let (f, _, _) = c.basis();
        c.focus = [0, 1, 2].map(|k| eye[k] + f[k] * c.zoom);
        return c;
    }
}

fn dot3(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn guards() -> [(Guard, &'static str); 2] {
    [(Guard { eye: 2.0, turn: 2f32.to_radians() }, "2 voxels, 2 degrees"), (Guard { eye: 8.0, turn: 8f32.to_radians() }, "8 voxels, 8 degrees")]
}

/// **The superset law**: for seeded cameras inside the guard (on rings and tori of two sizes),
/// every camera entry (place on its lap, a layered brick's level, direction) and every sun cast
/// (place, lap) an exact list for that camera draws is in the guarded list, and every grown
/// plant it draws is drawn in every direction it shows (on the same copy whenever both cameras'
/// nearest copy of it is the same: the copy, as the level, is the list camera's pick); and
/// `fits` takes each of those cameras. A list a cap cut fits none of them (its own view alone).
#[test]
fn a_guarded_list_holds_every_exact_list_inside_its_guard() {
    let mut st = 5u64;
    let mut checked = [0usize; 5];
    for m in MAPS {
        let all = instances(m);
        for _ in 0..3 {
            let list = list_camera(&mut st, m);
            let view = list.view(SIZE);
            for (guard, name) in guards() {
                let (guarded, g, _) = build(view, guard, m);
                let at = format!("{name}, {}", m.name());
                for n in 0..6 {
                    let cam = inside(&list, guard, if n == 0 { 1.0 } else { 0.98 }, &mut st);
                    let v = cam.view(SIZE);
                    if guarded.capped() {
                        assert!(!guarded.fits(&v, SIZE, SIZE, switches(), 7), "{at}: a capped list fits its own view alone");
                        checked[4] += 1;
                        continue;
                    }
                    assert!(guarded.fits(&v, SIZE, SIZE, switches(), 7), "{at}: a camera inside the guard fits");
                    let (exact, e, _) = build(v, Guard::EXACT, m);
                    assert!(!exact.capped(), "{at}: the exact list is within the caps");
                    let missing: Vec<_> = e.cam.difference(&g.cam).collect();
                    assert!(missing.is_empty(), "{at}: {} of {} camera entries missing, e.g. {:?}", missing.len(), e.cam.len(), &missing[..missing.len().min(3)]);
                    // A plant's copy is a pick: where both cameras' nearest copy is the same, the
                    // list draws it there in every direction the exact list does.
                    let period = (m.side as f32, m.side as f32);
                    let hold = 2f32.powf(LodLook::default().hysteresis);
                    let same = |slot: u32| {
                        let FinePlace::Grown { root, .. } = all[slot as usize].place else { unreachable!() };
                        let pos = [root[0] + 0.5, root[1], root[2] + 0.5];
                        plant_copy(pos, view.eye, period, m.wrap, None, hold) == plant_copy(pos, v.eye, period, m.wrap, None, hold)
                    };
                    for &(slot, at_) in &e.plant_at {
                        if same(slot) {
                            assert!(g.plant_at.contains(&(slot, at_)), "{at}: plant {slot} missing on its copy");
                        } else {
                            checked[3] += 1;
                        }
                    }
                    let missing: Vec<_> = e.plants.iter().filter(|p| same(p.0) && !g.plants.contains(p)).collect();
                    assert!(missing.is_empty(), "{at}: plant directions missing {:?}", &missing[..missing.len().min(3)]);
                    let missing: Vec<_> = e.casts.difference(&g.casts).collect();
                    assert!(missing.is_empty(), "{at}: {} of {} casts missing", missing.len(), e.casts.len());
                    checked[0] += e.cam.len();
                    checked[1] += e.plants.len();
                    checked[2] += e.casts.len();
                }
            }
        }
    }
    assert!(checked[..3].iter().all(|&n| n > 1000), "the fixture draws enough to test: {checked:?}");
    eprintln!("guard superset: checked {} camera entry directions, {} plant directions, {} casts; {} plants on another copy (a pick); {} cameras of capped lists",
        checked[0], checked[1], checked[2], checked[3], checked[4]);
}

/// **`fits` refuses outside the guard**: an eye past the radius, a turn past the angle, another
/// size, level size, switch, epoch or projection; an exact list fits its own view alone.
#[test]
fn fits_refuses_a_camera_outside_its_guard_or_a_changed_frame() {
    let mut st = 9u64;
    let m = MAPS[0];
    let list = list_camera(&mut st, m);
    let view = list.view(SIZE);
    let guard = Guard { eye: 4.0, turn: 3f32.to_radians() };
    let (lists, _, _) = build(view, guard, m);
    assert!(!lists.capped());
    assert_eq!(lists.guard(), guard);
    let fits = |v: &CoreView| lists.fits(v, SIZE, SIZE, switches(), 7);
    assert!(fits(&view));
    let (f, r, u) = list.basis();
    for dir in [f, r, u] {
        let moved = |k: f32| CoreCamera { focus: [0, 1, 2].map(|i| list.focus[i] + dir[i] * k), ..list }.view(SIZE);
        assert!(fits(&moved(3.9)), "an eye 3.9 voxels off fits");
        assert!(!fits(&moved(4.2)), "an eye 4.2 voxels off is refused");
    }
    let turned = |yaw: f32, pitch: f32| {
        let c = CoreCamera { yaw_deg: list.yaw_deg + yaw, pitch_deg: list.pitch_deg + pitch, ..list };
        let (f2, _, _) = c.basis();
        CoreCamera { focus: [0, 1, 2].map(|i| view.eye[i] + f2[i] * c.zoom), ..c }.view(SIZE)
    };
    assert!(fits(&turned(2.9, 0.0)) && fits(&turned(0.0, -2.9)), "turned within the angle");
    assert!(!fits(&turned(3.2, 0.0)) && !fits(&turned(0.0, 3.2)) && !fits(&turned(2.5, 2.5)), "turned past the angle");
    assert!(!lists.fits(&view, (1280, 704), SIZE, switches(), 7), "another target size");
    assert!(!lists.fits(&view, SIZE, (640, 360), switches(), 7), "another level size");
    assert!(!lists.fits(&view, SIZE, SIZE, Switches { dirs_cull: false, ..switches() }, 7), "another switch");
    assert!(!lists.fits(&view, SIZE, SIZE, switches(), 8), "another epoch");
    let Projection::Perspective { fov_y_deg } = list.projection else { unreachable!() };
    let wider = CoreCamera { projection: Projection::Perspective { fov_y_deg: fov_y_deg + 1.0 }, ..list }.view(SIZE);
    assert!(!fits(&wider), "another projection");
    let mut sliced = view;
    sliced.slice = Some(20);
    assert!(!fits(&sliced), "another slice");
    let window = lists.sun.as_ref().map(|s| s.window);
    assert!(window.is_some() && lists.fits_sun(window), "its own sun window");
    let moved = window.map(|w| super::super::fine_sun::SunWindow { a: w.a + 0.01, ..w });
    assert!(!lists.fits_sun(moved) && !lists.fits_sun(None), "another sun window");
    // A list a cap cut holds the nearest for its own camera alone.
    let (mut cut, _, _) = build(view, guard, m);
    cut.fit.capped = true;
    assert!(cut.fits(&view, SIZE, SIZE, switches(), 7) && !cut.fits(&turned(1.0, 0.0), SIZE, SIZE, switches(), 7), "a capped list fits its own view alone");
    let (exact, _, _) = build(view, Guard::EXACT, m);
    assert!(exact.fits(&view, SIZE, SIZE, switches(), 7));
    let nudged = CoreCamera { focus: [list.focus[0] + 0.01, list.focus[1], list.focus[2]], ..list }.view(SIZE);
    assert!(!exact.fits(&nudged, SIZE, SIZE, switches(), 7), "an exact list fits its own view alone");
}

use super::super::camera::Projection;

/// **A zero guard is the exact list**: the same device writes, the same draws, and its tests
/// are the view's own (no plane, lap, facing or receiver widening).
#[test]
fn a_zero_guard_is_the_exact_list() {
    let mut st = 3u64;
    let m = MAPS[3];
    let view = list_camera(&mut st, m).view(SIZE);
    let zero = Guard { eye: 0.0, turn: -0.0 };
    assert!(zero.is_exact() && Guard::EXACT.is_exact());
    assert_eq!(zero.lap_pad(&view, (m.side, H, m.side), 48.0), 0.0);
    assert_eq!(zero.toward(Toward::Eye(view.eye)), Some(Toward::Eye(view.eye)));
    let (a, b) = (GuardPlanes::new(&view, zero), ViewPlanes::new(&view));
    for _ in 0..2000 {
        let lo = [next(&mut st) * 600.0 - 50.0, next(&mut st) * 80.0 - 8.0, next(&mut st) * 600.0 - 50.0];
        let hi = [0, 1, 2].map(|k| lo[k] + next(&mut st) * 20.0);
        assert_eq!(a.in_view(lo, hi), b.in_view(lo, hi));
        assert_eq!(a.sphere_pad(lo, 3.0), 0.0);
    }
    let (l0, d0, r0) = build(view, Guard::EXACT, m);
    let (l1, d1, r1) = build(view, zero, m);
    assert_eq!((r0.ops, r0.bytes), (r1.ops, r1.bytes), "the same device writes");
    assert_eq!((d0.cam, d0.plants, d0.casts), (d1.cam, d1.plants, d1.casts));
    assert_eq!(l0.needs, l1.needs);
}

/// **P3's install shows a plant whose stand changed**: its slot leaves the hidden plants, the
/// handovers and the casting plants; the others stay.
#[test]
fn a_plant_whose_stand_changed_is_shown() {
    let mut st = 11u64;
    let view = list_camera(&mut st, MAPS[2]).view(SIZE);
    let (mut lists, _, _) = build(view, Guard { eye: 2.0, turn: 0.03 }, MAPS[2]);
    lists.casting_plants = vec![3, 5, 9];
    lists.handing = vec![(handover_word(5, 0.5), [0.0; 2]), (handover_word(7, 0.5), [0.0; 2])];
    let hidden: Vec<u32> = lists.hidden_plants.iter().map(|h| h.slot).collect();
    assert!(hidden.len() > 10, "the fixture hides plants drawn fine");
    let changed = |s: u32| s % 2 == 1;
    let shown = lists.show_changed_stands(changed);
    assert_eq!(shown, hidden.iter().filter(|&&s| changed(s)).count());
    assert!(lists.hidden_plants.iter().all(|h| !changed(h.slot)));
    assert_eq!(lists.hidden_plants.len(), hidden.len() - shown);
    assert!(lists.casting_plants.is_empty());
    assert!(lists.handing.is_empty());
}

/// **What a guard costs** on this fixture: instances, entries and casters against the exact
/// list, and the static build's time (a warm list; a debug build's times, for their ratio).
#[test]
fn what_a_guard_costs() {
    let mut st = 21u64;
    for m in MAPS {
        let mut rows = Vec::new();
        let mut cams = Vec::new();
        for _ in 0..4 {
            cams.push(list_camera(&mut st, m).view(SIZE));
        }
        for (guard, name) in [(Guard::EXACT, "exact")].into_iter().chain(guards()) {
            let mut sum = [0u64; 5];
            let mut capped = 0;
            let mut us = 0u128;
            for &view in &cams {
                let mut b = books(&models(), &instances(m));
                let job = job(view, guard, m);
                let mut lists = None;
                for i in 0..4 {
                    let t = Instant::now();
                    let mut rec = Record::default();
                    let walked = b.walk(&job, &mut rec);
                    let window = sun_window(&job, &[&walked]);
                    let l = b.lay(&job, walked, window, &mut rec);
                    if i > 0 {
                        us += t.elapsed().as_micros();
                    }
                    lists = Some(l);
                }
                let lists = lists.unwrap();
                capped += usize::from(lists.capped());
                let casts = decode(&b, &lists).casts.len() as u64;
                let s = lists.stats;
                sum = [sum[0] + u64::from(s.instances), sum[1] + u64::from(s.entries), sum[2] + casts, sum[3] + s.faces, sum[4] + s.cast_faces];
            }
            rows.push((name, sum, us / (3 * cams.len() as u128), capped));
        }
        let base = rows[0].1.map(|v| v.max(1));
        for (name, s, us, capped) in &rows {
            let pct = |i: usize| 100.0 * (s[i] as f64 / base[i] as f64 - 1.0);
            eprintln!("guard cost, {}: {name}: instances {} ({:+.0}%), entries {} ({:+.0}%), cast entries {} ({:+.0}%), camera faces {} ({:+.0}%), cast faces {} ({:+.0}%), build {} us, capped {capped} of 4",
                m.name(), s[0] / 4, pct(0), s[1] / 4, pct(1), s[2] / 4, pct(2), s[3] / 4, pct(3), s[4] / 4, pct(4), us);
        }
    }
}

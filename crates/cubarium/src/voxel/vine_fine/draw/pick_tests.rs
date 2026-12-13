//! VINE-PICK-TESTS: an independent pass over the pick that tests only what may have changed.
//!
//! The requirement is the oracle: at every picture, what is drawn equals what testing and
//! admitting every copy afresh at that picture would draw (fades in progress allowed). Every
//! picture here is checked three ways:
//! - against a presenter made to test and admit everything every picture (`reference = None`,
//!   the pick as it was before VINE-PICK, keeping its own level history, so fades agree);
//! - where the levels are pinned (an aim so small every copy in front of the eye wants the
//!   finest level, no fades), against the geometry worked out here directly: every brick copy
//!   in the laps the view sees whose box passes the cutaway, the frustum and the haze, with its
//!   centre in front of the eye;
//! - the core's side: the copies and meshes the change lists leave there (Set and Gone
//!   applied in order, uploads less releases) equal what the pick says it draws, and no copy
//!   draws a mesh that was released.
use super::*;
use crate::voxel::vine_fine::live::empty_source;
use cubarium_gpu::wgpu_backend::{
    mesh_core::{haze_reach, in_view},
    render_core::{CoreCamera, Projection},
};
use cubarium_voxel::{Config, Topology};
use std::collections::{BTreeMap, BTreeSet};

mod loading;
mod spares;

/// A drawn copy, comparable between presenters given the same meshes: origin, lap, the two
/// layers' meshes (pointers, 0 for none), the fade weight's bits, whether it keeps ranges.
type Shown = (Cell, Lap, [usize; 2], u32, bool);

fn shown(d: &CopyDraw) -> Shown {
    (d.origin, d.lap, d.layers.each_ref().map(|l| l.as_ref().map_or(0, |f| Arc::as_ptr(f) as usize)), d.weight_b.to_bits(), d.ranges.is_some())
}

fn picture(p: &Presenter) -> Vec<Shown> {
    let mut v: Vec<Shown> = p.outcomes.values().filter_map(|o| o.drawn.as_ref().map(|d| shown(&d.copy()))).collect();
    v.sort_unstable();
    v
}

/// The levels pinned: every copy in front of the eye wants level 0 (its ideal far below it at
/// any distance these tests reach), and a change of level does not fade.
const PINNED: LodLook = LodLook { target_px: 1e-4, hysteresis: 0.25, fade_s: 0.0 };

/// What the core holds after the pick's change lists: copies by origin, meshes by pointer.
#[derive(Default)]
struct Core {
    copies: BTreeMap<Cell, Shown>,
    meshes: FxHashMap<usize, Faces>,
}

impl Core {
    fn apply(&mut self, out: Picked) {
        for change in out.changes {
            match change {
                CopyChange::Set(d) => {
                    self.copies.insert(d.origin, shown(&d));
                }
                CopyChange::Gone(origin) => {
                    self.copies.remove(&origin);
                }
            }
        }
        for f in out.released {
            self.meshes.remove(&(Arc::as_ptr(&f) as usize));
        }
    }
}

/// The copies (origin, lap) a from-scratch test draws with [`PINNED`] levels: in the laps the
/// view sees, below the cutaway, in the frustum, within the haze, centre in front of the eye.
fn expected(source: &Source, view: &CoreView, size: (u32, u32)) -> BTreeSet<(Cell, Lap)> {
    let c = &source.config;
    let dims = [c.width, c.height, c.depth].map(|v| v as f32);
    let top = view.visible_top(c.height) as f32;
    let mut out = BTreeSet::new();
    for (lx, lz) in laps_2d(view, dims, c.topology.wraps_z(), 0.).iter() {
        for b in source.bricks.keys() {
            let origin = [b[0] * SIDE + lx * c.width as i32, b[1] * SIDE, b[2] * SIDE + lz * c.depth as i32];
            let lo = origin.map(|v| v as f32);
            let hi = lo.map(|v| v + SIDE as f32);
            let centre = lo.map(|v| v + SIDE as f32 * 0.5);
            let px = px_per_voxel(view, size, centre);
            if lo[1] < top && in_view(&view.view_proj, lo, hi) && haze_reach(view, lo, hi) && px > 0.0 {
                assert!(ideal_level(px, 0.125, PINNED.target_px) < 0.25, "the pinned aim does not pin copy {origin:?}");
                out.insert((origin, (lx, lz)));
            }
        }
    }
    out
}

/// A presenter under test, the reference that tests everything, and the core's side.
struct Run {
    a: Presenter,
    r: Presenter,
    core: Core,
    meshes: FxHashMap<Key, Faces>,
    /// Quads in a brick's mesh at levels 0, 1, 2.
    quads: [usize; 3],
    size: (u32, u32),
    look: LodLook,
    limits: (u32, u32),
    geometric: bool,
    frames: u32,
    /// Pictures whose drawn copies changed, and copies seen fading, over the run.
    changed: u32,
    fading: u32,
    last: Vec<Shown>,
}

impl Run {
    fn new(size: (u32, u32), look: LodLook, limits: (u32, u32), quads: [usize; 3]) -> Run {
        Run {
            a: Presenter::default(),
            r: Presenter::default(),
            core: Core::default(),
            meshes: FxHashMap::default(),
            quads,
            size,
            look,
            limits,
            geometric: look == PINNED,
            frames: 0,
            changed: 0,
            fading: 0,
            last: Vec::new(),
        }
    }

    /// Every level of every brick of `source` baked and ready (the same mesh for one key in
    /// both presenters, kept from picture to picture).
    fn stock(&mut self, source: &Source) {
        for (&b, &rev) in &source.bricks {
            for l in 0..3u8 {
                let k = (b, rev, l);
                let n = self.quads[usize::from(l)];
                let f = self.meshes.entry(k).or_insert_with(|| Arc::new(vec![[u32::from(l), rev as u32]; n])).clone();
                for p in [&mut self.a, &mut self.r] {
                    p.ready.entry(k).or_insert_with(|| f.clone());
                    p.costs.insert(k, n);
                }
            }
        }
    }

    fn now(&self) -> f64 {
        f64::from(self.frames) / 60.0
    }

    /// One picture drawn by both presenters and checked.
    fn frame(&mut self, source: &Arc<Source>, view: &CoreView, what: &str) {
        self.stock(source);
        let now = self.now();
        self.frames += 1;
        let core = &mut self.core;
        let out = self.a.frame(Some(source), view, self.size, self.look, now, Some(self.limits), |f, _| {
            core.meshes.insert(Arc::as_ptr(f) as usize, f.clone());
            (true, 0)
        });
        core.apply(out);
        self.r.reference = None;
        self.r.frame(Some(source), view, self.size, self.look, now, Some(self.limits), |_, _| (true, 0));
        let drawn = picture(&self.a);
        assert_eq!(drawn, picture(&self.r), "{what}: the pick draws otherwise than testing everything");
        if self.geometric {
            let copies: BTreeSet<(Cell, Lap)> = drawn.iter().map(|s| (s.0, s.1)).collect();
            assert_eq!(copies, expected(source, view, self.size), "{what}: the copies drawn are not those in view");
        }
        assert_eq!(self.a.counts.copies_by_level, self.r.counts.copies_by_level, "{what}: levels");
        assert_eq!(self.a.counts.submitted_quads, self.r.counts.submitted_quads, "{what}: quads");
        let held: Vec<Shown> = self.core.copies.values().copied().collect();
        assert_eq!(held, drawn, "{what}: the core's copies after the change lists are not the pick's");
        for s in &held {
            for p in s.2.into_iter().filter(|&p| p != 0) {
                assert!(self.core.meshes.contains_key(&p), "{what}: copy {:?} draws a mesh released or never uploaded", s.0);
            }
        }
        self.changed += u32::from(drawn != self.last);
        self.fading += self.r.counts.fading;
        self.last = drawn;
    }

    /// What a presenter that never drew before draws at `view` (the same meshes).
    fn fresh(&mut self, source: &Arc<Source>, view: &CoreView) -> Vec<Shown> {
        let mut p = Presenter::default();
        for (&b, &rev) in &source.bricks {
            for l in 0..3u8 {
                let k = (b, rev, l);
                let f = self.meshes[&k].clone();
                p.costs.insert(k, f.len());
                p.ready.insert(k, f);
            }
        }
        p.frame(Some(source), view, self.size, self.look, self.now(), Some(self.limits), |_, _| (true, 0));
        picture(&p)
    }
}

fn world(width: u32, height: u32, depth: u32, topology: Topology) -> Config {
    Config { width, height, depth, topology, ..Default::default() }
}

/// A source at publisher revision `revision` (its bricks at that revision) whose log names
/// every brick, as a first publication does.
fn source_of(c: &Config, bricks: impl IntoIterator<Item = Cell>, revision: u64) -> Source {
    let mut s = empty_source(c.clone());
    let mut all = Vec::new();
    for b in bricks {
        s.set_brick(b, Some(revision));
        all.push(b);
    }
    s.revision = revision;
    s.changes.push_back((revision, Arc::new(all)));
    s
}

/// The next version of `prev` as the publisher makes one: its revision one on, each edited
/// brick (set, or gone) at that revision, the log naming them, at most `keep` entries kept.
fn publish(prev: &Source, edits: &[(Cell, bool)], keep: usize) -> Source {
    let mut s = prev.clone();
    s.revision += 1;
    for &(b, on) in edits {
        s.set_brick(b, on.then_some(s.revision));
    }
    if s.changes.len() == keep {
        s.changes.pop_front();
    }
    s.changes.push_back((s.revision, Arc::new(edits.iter().map(|e| e.0).collect())));
    s
}

/// A perspective view from `eye` (not orbiting a focus): yaw from +z toward +x and pitch down,
/// degrees.
fn from_eye(eye: [f32; 3], yaw: f32, pitch: f32, fov: f32, size: (u32, u32), haze: f32) -> CoreView {
    let (y, p) = (yaw.to_radians(), pitch.to_radians());
    let f = [y.sin() * p.cos(), -p.sin(), y.cos() * p.cos()];
    let zoom = 40.0;
    let cam = CoreCamera {
        focus: [eye[0] + f[0] * zoom, eye[1] + f[1] * zoom, eye[2] + f[2] * zoom],
        yaw_deg: yaw,
        pitch_deg: pitch,
        zoom,
        projection: Projection::Perspective { fov_y_deg: fov },
        slice: None,
    };
    with_haze(cam.view(size), haze)
}

fn with_haze(mut view: CoreView, haze: f32) -> CoreView {
    view.haze_full = haze;
    view
}

/// A level aim whose ideal is 1 at `p` seen from `view`: levels change across the picture.
fn aim_at(view: &CoreView, size: (u32, u32), p: [f32; 3]) -> LodLook {
    LodLook { target_px: px_per_voxel(view, size, p) * 0.125 * 2., hysteresis: 0.25, fade_s: 0.4 }
}

/// `views` drawn in turn twice: with pinned levels (checked against the geometry too), and
/// with `lod` (levels changing and fading). Returns (pictures changed, copies seen fading) of
/// the second walk.
fn walk(source: &Arc<Source>, views: &[CoreView], size: (u32, u32), lod: LodLook, limits: (u32, u32), what: &str) -> (u32, u32) {
    let mut pinned = Run::new(size, PINNED, limits, [1, 1, 1]);
    for (i, v) in views.iter().enumerate() {
        pinned.frame(source, v, &format!("{what}, pinned levels, picture {i}"));
    }
    assert!(pinned.changed > 1, "{what}: the walk never changes which copies are in view");
    let mut run = Run::new(size, lod, limits, [4, 2, 1]);
    for (i, v) in views.iter().enumerate() {
        run.frame(source, v, &format!("{what}, levels moving, picture {i}"));
    }
    (run.changed, run.fading)
}

const BIG: (u32, u32) = (1 << 20, 1 << 30);

/// A grid of bricks on the ground, every `step` bricks, `n` a side from brick `at`.
fn grid(at: [i32; 2], n: i32, step: i32) -> impl Iterator<Item = Cell> {
    (0..n).flat_map(move |i| (0..n).map(move |j| [at[0] + i * step, 0, at[1] + j * step]))
}

#[test]
fn distant_bricks_keep_their_watch_through_turns_and_geometry_edits() {
    use cubarium_gpu::wgpu_backend::render_core::horizon::Bend;
    let c = world(1024, 64, 1024, Topology::Torus);
    let bricks: Vec<_> = grid([60, 82], 8, 1).collect();
    let mut source = Arc::new(source_of(&c, bricks.iter().copied(), 1));
    let size = (320, 180);
    let mut run = Run::new(size, LodLook { target_px: 0.01, ..PINNED }, BIG, [1, 1, 1]);
    // The whole 64-brick patch is well inside the frustum, about 400 voxels
    // ahead. Each five-degree turn moves it over 32 voxels in camera space.
    let mut scanned = 0;
    for (i, yaw) in [0., 5., 0., -5.].into_iter().enumerate() {
        let mut v = from_eye([512., 20., 260.], yaw, 0., 70., size, 768.);
        v.bend = Bend { at: [512., 300.], flat: 128., k: 1. / 2048. };
        if i == 2 {
            let edits: Vec<_> = bricks.iter().map(|&b| (b, true)).collect();
            source = Arc::new(publish(&source, &edits, 4));
        }
        run.frame(&source, &v, "turning past a distant patch");
        assert_eq!(run.last.len(), bricks.len());
        if i > 0 {
            scanned += run.a.counts.scanned;
        }
    }
    assert_eq!(scanned, 0, "the patch stayed inside every visibility and level margin");
}

#[test]
fn a_geometry_edit_on_the_last_fade_frame_leaves_only_the_plain_mark() {
    let c = world(1024, 16, 1024, Topology::Torus);
    let brick = [32, 0, 3];
    let source = Arc::new(source_of(&c, [brick], 1));
    let size = (320, 320);
    let view = |z| from_eye([256., 4., z], 0., 0., 90., size, 320.);
    let look = LodLook { fade_s: 0.01, ..aim_at(&view(0.), size, [256., 4., 28.]) };
    let mut run = Run::new(size, look, BIG, [1, 1, 1]);
    run.frame(&source, &view(0.), "near");
    run.frame(&source, &view(-96.), "fading to plain");
    assert_eq!(run.a.counts.fading, 1);
    let edited = Arc::new(publish(&source, &[(brick, true)], 4));
    run.frame(&edited, &view(-96.), "the fade ends on an edited frame");
    assert_eq!(run.a.counts.copies_by_level, [0, 0, 0, 1]);
    assert!(run.a.outcomes.is_empty() && run.core.meshes.is_empty());
}

#[test]
fn moving_the_bend_can_reveal_a_patch_to_a_still_eye() {
    use cubarium_gpu::wgpu_backend::render_core::horizon::Bend;
    let c = world(1024, 256, 1024, Topology::Torus);
    let source = Arc::new(source_of(&c, [[63, 22, 82]], 1));
    let size = (320, 180);
    let mut run = Run::new(size, LodLook { target_px: 0.01, ..PINNED }, BIG, [1, 1, 1]);
    let mut v = from_eye([512., 4., 260.], 0., 0., 30., size, 768.);
    // At depth 400 the top of the picture is near y=111. The brick starts
    // at y=176 and the second focus drops its low corner by over 130.
    v.bend = Bend { at: [512., 660.], flat: 128., k: 1. / 2048. };
    run.frame(&source, &v, "above the picture");
    assert!(run.last.is_empty());
    v.bend.at[1] = 0.;
    run.frame(&source, &v, "lowered into view");
    assert_eq!(run.last.len(), 1);
    v.bend.k = 0.;
    run.frame(&source, &v, "flat again");
    assert!(run.last.is_empty());
}

/// A camera turning on the spot (the eye still): fast (37 and 173 degrees a picture, the
/// second nearly a half turn), then slow, with the pitch swinging. Only the turn times the
/// distance bounds how far a box moves in the camera's frame; a bound that counted only the
/// eye's travel would never test anything again.
#[test]
fn a_camera_turning_on_the_spot_draws_what_testing_everything_draws() {
    let c = world(256, 16, 256, Topology::Torus);
    let source = Arc::new(source_of(&c, grid([0, 0], 16, 2), 1));
    let size = (320, 180);
    let eye = [128., 14., 128.];
    let mut views = Vec::new();
    let (mut yaw, mut pitch) = (0.0f32, 20.0f32);
    for i in 0..60 {
        let (dyaw, dpitch) = match i {
            0..20 => (37., 0.),
            20..26 => (173., 0.),
            26..46 => (0.7, 1.5),
            _ => (-11., -3.),
        };
        yaw += dyaw;
        pitch += dpitch;
        views.push(from_eye(eye, yaw, pitch, 60., size, 300.));
    }
    let lod = aim_at(&views[0], size, [128., 0., 160.]);
    let (changed, fading) = walk(&source, &views, size, lod, BIG, "turning on the spot");
    assert!(changed > 20 && fading > 0, "the turn changes copies ({changed}) and levels ({fading})");
}

/// A camera moving straight forward through a wall of vine bricks and out the other side:
/// copies pass the near plane, go behind the eye and change level quickly on the way.
#[test]
fn a_dolly_through_a_vine_wall_draws_what_testing_everything_draws() {
    let c = world(128, 32, 128, Topology::Torus);
    // A wall across the whole lap at z 80 .. 88, three bricks high.
    let wall = (0..16).flat_map(|x| (0..3).map(move |y| [x, y, 10]));
    let source = Arc::new(source_of(&c, wall, 1));
    let size = (320, 180);
    let views: Vec<CoreView> = (0..120).map(|i| from_eye([61., 11., 20. + 0.9 * i as f32], 3., 4., 70., size, 200.)).collect();
    let lod = aim_at(&views[0], size, [64., 12., 84.]);
    let (changed, fading) = walk(&source, &views, size, lod, BIG, "a dolly through a wall");
    assert!(changed > 20 && fading > 0, "the dolly changes copies ({changed}) and levels ({fading})");
}

/// The smallest dolly: one brick, the eye passing beside it (a voxel to its left, at its
/// middle height, looking along +z) in half-voxel steps. Worked by hand: once the eye is past
/// the brick's centre (z > 4) the box is still in view (its far corners are ahead) but its
/// centre is behind the eye, where a voxel spans no pixels: tested from scratch, its level is
/// the plain one, and no fine copy is drawn. Before that (z < 4) it is drawn at level 0.
#[test]
fn a_copy_whose_centre_the_eye_passes_stops_drawing_fine() {
    let c = world(64, 16, 64, Topology::Torus);
    let source = Arc::new(source_of(&c, [[0, 0, 1]], 1));
    let size = (320, 320);
    let mut run = Run::new(size, PINNED, BIG, [1, 1, 1]);
    for k in 0..14 {
        let z = 8.25 + 0.5 * k as f32;
        let view = from_eye([-1., 4., z], 0., 0., 90., size, 0.);
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            run.frame(&source, &view, &format!("eye at z {z} (brick 8 .. 16, centre 12)"))
        }));
        let drawn = picture(&run.a).iter().any(|s| s.0 == [0, 0, 8]);
        assert!(in_view(&view.view_proj, [0., 0., 8.], [8., 8., 16.]), "eye at z {z}: the box is in view");
        assert_eq!(drawn, z < 12., "eye at z {z}: whether the brick at z 8 .. 16 (centre 12) is drawn fine");
        if let Err(e) = result {
            std::panic::resume_unwind(e);
        }
    }
}

/// Zoom (the eye moving along its view and the far plane with it), fast and in steps small
/// enough that the projection may count as the same for a while; the field of view widened
/// and narrowed, in large and in tiny steps; an orthographic picture zoomed.
#[test]
fn zoom_and_field_of_view_changes_draw_what_testing_everything_draws() {
    let c = world(128, 16, 128, Topology::Torus);
    let source = Arc::new(source_of(&c, grid([0, 0], 8, 2), 1));
    let size = (320, 180);
    let focus = [64., 4., 64.];
    let cam = |zoom: f32, fov: f32| {
        let mut cam = CoreCamera::perspective(focus, 30., 40., fov, zoom);
        cam.zoom = zoom;
        with_haze(cam.view(size), 400.)
    };
    let mut views = Vec::new();
    let mut zoom = 120.0f32;
    for _ in 0..60 {
        zoom *= 0.95;
        views.push(cam(zoom, 50.));
    }
    for _ in 0..60 {
        zoom += 0.3;
        views.push(cam(zoom, 50.));
    }
    let mut fov = 50.0f32;
    for i in 0..80 {
        fov += if i < 40 { 0.6 } else { -1.4 };
        views.push(cam(zoom, fov));
    }
    for _ in 0..200 {
        fov += 0.004;
        views.push(cam(zoom, fov));
    }
    let lod = aim_at(&views[0], size, focus);
    let (changed, fading) = walk(&source, &views, size, lod, BIG, "zoom and field of view");
    assert!(changed > 20 && fading > 0, "the zoom changes copies ({changed}) and levels ({fading})");

    let ortho: Vec<CoreView> = (0..60).map(|i| {
        let h = 30. + 4. * (i as f32 - 30.).abs();
        with_haze(CoreCamera::orthographic(focus, 30., 40., h).view(size), 0.)
    }).collect();
    walk(&source, &ortho, size, LodLook { target_px: 1.5, hysteresis: 0.25, fade_s: 0.4 }, BIG, "orthographic zoom");
}

/// A camera that rests, then jumps farther than any margin (hundreds of voxels, into other
/// laps), exactly one lap over (the same picture of the world from the next lap's copies),
/// a short way (past the frustum's margins but under the longest wait), and back.
#[test]
fn a_jump_past_every_margin_draws_what_testing_everything_draws() {
    let c = world(96, 16, 96, Topology::Torus);
    let source = Arc::new(source_of(&c, grid([0, 0], 6, 2), 1));
    let size = (320, 180);
    let at = |x: f32, z: f32, yaw: f32| from_eye([x, 30., z], yaw, 35., 55., size, 250.);
    let stops = [(40., 10., 0.), (740., -530., 130.), (836., -530., 130.), (40., 10., 0.), (52., 22., 9.), (40., 10., 0.), (40., -86., 0.)];
    let mut views = Vec::new();
    for (x, z, yaw) in stops {
        for k in 0..4 {
            // Resting, then a hair's move: a still frame keeps everything.
            views.push(at(x + 0.01 * k as f32, z, yaw));
        }
    }
    let lod = aim_at(&views[0], size, [48., 0., 48.]);
    walk(&source, &views, size, lod, BIG, "jumps");
}

/// Tiny moves over thousands of pictures: a pan of 0.006 voxels a picture and then a turn of
/// 0.004 degrees a picture (3000 each). Each picture's move is far below any margin, but
/// together they carry copies across the frustum's sides: a bound compared only with the last
/// picture, and not added up, misses them.
#[test]
fn tiny_moves_over_thousands_of_pictures_still_test_again() {
    let c = world(64, 16, 64, Topology::Torus);
    let source = Arc::new(source_of(&c, [[2, 0, 4], [5, 0, 4]], 1));
    let size = (320, 180);
    let mut run = Run::new(size, PINNED, BIG, [1, 1, 1]);
    let mut entered_or_left = 0;
    let mut last = BTreeSet::new();
    for i in 0..6000 {
        let (dx, yaw) = if i < 3000 { (0.006 * i as f32, 0.) } else { (18., 0.004 * (i - 3000) as f32) };
        let view = from_eye([32. + dx, 20., 0.], yaw, 20., 40., size, 160.);
        run.frame(&source, &view, &format!("drift picture {i}"));
        let now: BTreeSet<(Cell, Lap)> = run.last.iter().map(|s| (s.0, s.1)).collect();
        if i > 0 && now != last {
            entered_or_left += 1;
        }
        last = now;
    }
    assert!(entered_or_left >= 2, "the drift carried no copy across the view's edge ({entered_or_left})");
}

/// The cutaway moved down through the bricks and back, the camera moving a little meanwhile:
/// copies above the cut leave and come back.
#[test]
fn a_moving_cutaway_draws_what_testing_everything_draws() {
    let c = world(128, 48, 128, Topology::Torus);
    let bricks = grid([2, 2], 5, 2).flat_map(|b| (0..6).map(move |y| [b[0], y, b[2]]));
    let source = Arc::new(source_of(&c, bricks, 1));
    let size = (320, 180);
    let mut views = Vec::new();
    for (k, slice) in [None, Some(40), Some(30), Some(20), Some(7), Some(0), Some(47), Some(15), None].into_iter().enumerate() {
        for j in 0..3 {
            let mut cam = CoreCamera::perspective([40., 20., 40.], 20. + 0.3 * (3 * k + j) as f32, 35., 55., 70.);
            cam.slice = slice;
            views.push(with_haze(cam.view(size), 300.));
        }
    }
    let lod = aim_at(&views[0], size, [40., 20., 40.]);
    walk(&source, &views, size, lod, BIG, "a moving cutaway");
}

/// A ring (wrapping in x only) panned across many laps, and a torus panned diagonally and
/// zoomed far out and back: laps enter and leave the range the view sees.
#[test]
fn laps_entering_and_leaving_on_a_ring_and_a_torus_draw_what_testing_everything_draws() {
    let size = (320, 180);
    let ring = world(96, 16, 48, Topology::Ring);
    let source = Arc::new(source_of(&ring, grid([0, 0], 6, 2), 1));
    let views: Vec<CoreView> = (0..140).map(|i| {
        CoreCamera::perspective([2.3 * i as f32, 4., 24.], 20. + 0.2 * i as f32, 30., 50., 60.).view(size)
    }).collect();
    let lod = aim_at(&views[0], size, [0., 4., 24.]);
    let (changed, _) = walk(&source, &views, size, lod, BIG, "a ring panned");
    assert!(changed > 10);

    let torus = world(64, 16, 64, Topology::Torus);
    let source = Arc::new(source_of(&torus, grid([0, 0], 4, 2), 1));
    let mut views = Vec::new();
    for i in 0..80 {
        views.push(with_haze(CoreCamera::perspective([3.1 * i as f32, 4., 2.2 * i as f32], 45., 40., 50., 60.).view(size), 400.));
    }
    let mut zoom = 60.0f32;
    for i in 0..40 {
        zoom *= if i < 20 { 1.12 } else { 1. / 1.12 };
        let mut cam = CoreCamera::perspective([248., 4., 176.], 45., 40., 50., zoom);
        cam.zoom = zoom;
        views.push(with_haze(cam.view(size), 400. + zoom));
    }
    let lod = aim_at(&views[0], size, [0., 4., 0.]);
    walk(&source, &views, size, lod, BIG, "a torus panned and zoomed");
}

/// The quad cap cuts copies, nearest first (the most pixels a voxel): two bricks either side
/// of the view at one depth, a cap of one quad (one mesh), the camera turning a quarter
/// degree a picture (never exactly between them) from one side to the other so that which
/// is nearer changes, and on to ten degrees past. Worked by hand: the copy drawn is the one
/// whose centre has the smaller view depth (pixels go as one over it). The presenter that
/// tests everything is held to the same answer, so the hand oracle is checked too.
#[test]
fn a_binding_quad_cap_keeps_the_nearest_copy_as_a_turn_swaps_which_is_nearer() {
    let c = world(512, 16, 512, Topology::Torus);
    let (left, right) = ([23, 0, 3], [26, 0, 3]);
    let source = Arc::new(source_of(&c, [left, right], 1));
    let size = (320, 320);
    let eye = [200f32, 4., 0.];
    let mut run = Run::new(size, PINNED, (1, 1 << 30), [1, 1, 1]);
    let mut wrong = Vec::new();
    for k in 0..48 {
        let yaw = 2.125 - 0.25 * k as f32;
        let view = from_eye(eye, yaw, 0., 90., size, 0.);
        // The view depth of each brick's centre (both at y 4, the eye's height).
        let depth = |b: Cell| {
            let p = [b[0] * SIDE + 4, 4, b[2] * SIDE + 4].map(|v| v as f32);
            view.forward[0] * (p[0] - eye[0]) + view.forward[2] * (p[2] - eye[2])
        };
        let (dl, dr) = (depth(left), depth(right));
        let nearer = if dl < dr { left } else { right }.map(|v| v * SIDE);
        run.stock(&source);
        let now = run.now();
        run.frames += 1;
        for (p, name) in [(&mut run.a, "pick"), (&mut run.r, "reference")] {
            if name == "reference" {
                p.reference = None;
            }
            p.frame(Some(&source), &view, size, PINNED, now, Some((1, 1 << 30)), |_, _| (true, 0));
            let drawn = picture(p);
            assert_eq!(drawn.len(), 1, "yaw {yaw}: one quad draws one copy ({name})");
            if drawn[0].0 != nearer {
                assert_eq!(name, "pick", "yaw {yaw}: the reference kept the farther copy: the hand oracle is wrong");
                wrong.push(format!("yaw {yaw}: depths left {dl:.2} right {dr:.2}, kept {:?}", drawn[0].0));
            }
        }
    }
    assert!(wrong.is_empty(), "the cap kept the farther copy at {} of 48 pictures:\n{}", wrong.len(), wrong.join("\n"));
}

/// Two near bricks want detail. The distant wall stays plain throughout a turn.
/// A tiny move keeps the choices, then crossing the centre trades just two picks.
#[test]
fn a_binding_cap_budgets_only_detail_and_reuses_stable_picks() {
    let c = world(1024, 16, 1024, Topology::Torus);
    let near = [[31, 0, 3], [32, 0, 3]];
    let wall = (26..38).flat_map(|x| (15..23).map(move |z| [x, 0, z]));
    let source = Arc::new(source_of(&c, near.into_iter().chain(wall), 1));
    let size = (320, 320);
    let view = |yaw, z| from_eye([256., 4., z], yaw, 0., 90., size, 320.);
    let look = LodLook { fade_s: 0.05, ..aim_at(&view(0., 0.), size, [256., 4., 28.]) };
    let mut run = Run::new(size, look, (1, BIG.1), [1, 1, 1]);
    for (yaw, admitted) in [(1., 2), (0.5, 0), (-0.5, 2), (-1., 0)] {
        run.frame(&source, &view(yaw, 0.), "turn between the two near bricks");
        let n = run.a.counts;
        assert_eq!((n.active, n.detail, n.budgeted, n.admitted), (98, 2, 2, admitted));
        assert_eq!((n.demoted, n.submitted_quads, n.copies_by_level[3]), (1, 1, 97));
        assert_eq!(run.a.outcomes.len(), 2);
    }
    // Remove the cut copy, then back away without leaving the frustum. The last mesh
    // must stay for the fade and leave both the presenter and the core at its end.
    let cut = run.a.outcomes.iter().find(|(_, o)| o.drawn.is_none()).unwrap().0.0;
    let source = Arc::new(publish(&source, &[(cut, false)], 32));
    run.frame(&source, &view(-1., 0.), "one near brick remains");
    run.frame(&source, &view(-1., -96.), "fading to plain");
    assert_eq!(run.a.counts.fading, 1);
    assert_eq!(run.core.meshes.len(), 1);
    for _ in 0..5 {
        run.frame(&source, &view(-1., -96.), "finish fading to plain");
    }
    let n = run.a.counts;
    assert_eq!((n.active, n.detail, n.budgeted, n.copies_by_level[3]), (97, 0, 0, 97));
    assert!(run.a.outcomes.is_empty() && run.a.charged.is_empty());
    assert!(run.core.meshes.is_empty() && run.core.copies.is_empty());
}

/// The byte cap buys one brick. Every visible lap of that brick shares the same
/// charge, even when a turn changes which brick wins the first place in the order.
#[test]
fn a_moving_byte_cap_charges_reused_meshes_once_across_laps() {
    let c = world(32, 16, 256, Topology::Torus);
    let source = Arc::new(source_of(&c, [[1, 0, 8], [2, 0, 8]], 1));
    let size = (320, 320);
    let look = LodLook { target_px: 2e-4, ..PINNED };
    let mut run = Run::new(size, look, (BIG.0, 8), [1, 1, 1]);
    let mut winners = BTreeSet::new();
    for yaw in [1., 0.5, -0.5, -1.] {
        let view = from_eye([16., 4., 0.], yaw, 0., 90., size, 120.);
        run.frame(&source, &view, "shared mesh with one byte charge");
        assert_eq!(run.a.counts.resident_bytes, 8);
        assert_eq!(run.a.charged.len(), 1);
        let (&(b, _, _), &(holders, _)) = run.a.charged.iter().next().unwrap();
        assert!(holders > 1);
        assert_eq!(holders as usize, run.last.len());
        winners.insert(b);
    }
    assert_eq!(winners.len(), 2);
    assert_eq!(run.a.counts.admitted, 0);
}

/// The caps bind across a field while the camera orbits slowly and drifts: copies are cut
/// and set coarser every picture and the order of who keeps the room moves. Admitting only
/// what changed must leave what admitting everything in priority order leaves.
#[test]
fn a_binding_quad_cap_under_a_slow_orbit_admits_what_whole_admission_does() {
    let c = world(96, 16, 96, Topology::Torus);
    let source = Arc::new(source_of(&c, grid([0, 0], 12, 1), 1));
    let size = (320, 180);
    let views: Vec<CoreView> = (0..160).map(|i| {
        with_haze(CoreCamera::perspective([20. + 0.03 * i as f32, 0., 24.], 0.1 * i as f32, 45., 45., 40.).view(size), 200.)
    }).collect();
    let lod = aim_at(&views[0], size, [20., 0., 24.]);
    // Room for about a third of the copies in view at their own levels.
    let mut probe = Run::new(size, lod, BIG, [4, 2, 1]);
    probe.frame(&source, &views[0], "uncapped");
    let quads = probe.a.counts.submitted_quads;
    assert!(quads > 30, "the field is in view ({quads} quads)");
    let cap = (quads / 3) as u32;
    let mut run = Run::new(size, lod, (cap, 1 << 30), [4, 2, 1]);
    for (i, v) in views.iter().enumerate() {
        run.frame(&source, v, &format!("capped orbit picture {i}"));
        assert!(run.a.counts.submitted_quads <= u64::from(cap));
    }
    assert!(run.a.counts.demoted > 0, "the cap binds");
}

/// World versions whose logs add a cluster in view, take every brick of one away, bring it
/// back, add one out of view (then pan to it), then a reader that skips 40 versions (more than
/// the log keeps: everything again) and one that skips 32 (exactly what the log keeps), a
/// cluster added and removed among them.
#[test]
fn change_logs_adding_and_removing_clusters_draw_what_testing_everything_draws() {
    const KEEP: usize = 32;
    let c = world(256, 16, 256, Topology::Torus);
    let size = (320, 180);
    let view_at = |x: f32| with_haze(CoreCamera::perspective([x, 4., 76.], 10., 40., 55., 90.).view(size), 300.);
    for look in [PINNED, aim_at(&view_at(100.), size, [100., 4., 76.])] {
        let mut run = Run::new(size, look, BIG, [4, 2, 1]);
        let mut s = source_of(&c, [[8, 0, 8], [9, 0, 8], [10, 0, 9]], 1);
        let mut versions = Vec::new();
        let step = |s: &mut Source, edits: &[(Cell, bool)], versions: &mut Vec<Arc<Source>>| {
            *s = publish(s, edits, KEEP);
            versions.push(Arc::new(s.clone()));
        };
        versions.push(Arc::new(s.clone()));
        step(&mut s, &[([16, 0, 8], true), ([17, 0, 9], true)], &mut versions); // a cluster added
        step(&mut s, &[([8, 0, 8], false), ([9, 0, 8], false), ([10, 0, 9], false)], &mut versions); // one emptied
        step(&mut s, &[([9, 0, 8], true), ([16, 0, 8], true)], &mut versions); // back; one changed
        step(&mut s, &[([28, 0, 12], true)], &mut versions); // out of view for now
        let mut frames = 0;
        let mut draw = |run: &mut Run, src: &Arc<Source>, x: f32, what: &str| {
            run.frame(src, &view_at(x), &format!("{what} (picture {frames})"));
            frames += 1;
        };
        for v in &versions {
            draw(&mut run, v, 100., &format!("version {}", v.revision));
        }
        let latest = versions.last().unwrap().clone();
        for i in 0..30 {
            draw(&mut run, &latest, 100. + 4. * i as f32, "panning to the new cluster");
        }
        let x = 220.;
        // 40 versions, the reader seeing only the last: its log starts past what it read.
        for k in 0..40 {
            let on = k % 2 == 0;
            step(&mut s, &[([20 + k % 4, 0, 20], on), ([17, 0, 9], true)], &mut versions);
        }
        let v = versions.last().unwrap().clone();
        assert!(v.changes.front().unwrap().0 > latest.revision + 1);
        draw(&mut run, &v, x, "40 versions skipped");
        // 32 versions, the reader seeing only the last: its log starts just after what it read.
        let read = v.revision;
        for k in 0..32 {
            let edits: Vec<(Cell, bool)> = match k {
                1 => vec![([30, 0, 17], true), ([31, 0, 17], true)],
                4 => vec![([29, 0, 12], true)],
                14 => vec![([30, 0, 17], false), ([31, 0, 17], false)],
                24 => vec![([28, 0, 12], false)],
                _ => vec![([17, 0, 9], true)],
            };
            step(&mut s, &edits, &mut versions);
        }
        let v = versions.last().unwrap().clone();
        assert_eq!(v.changes.front().unwrap().0, read + 1);
        draw(&mut run, &v, x, "32 versions skipped");
        for i in 0..10 {
            draw(&mut run, &v, x - 3. * i as f32, "after the skip");
        }
        assert!(run.changed > 5, "the versions change the picture ({})", run.changed);
    }
}

/// A fade in progress when the device is forgotten, and when the world is replaced (a new
/// world with the same bricks, then one with others): the next picture is what a presenter
/// that never drew before draws, the core's side holds exactly that, and later pictures
/// follow the reference.
#[test]
fn forgetting_the_device_or_replacing_the_world_mid_fade_starts_afresh() {
    let c = world(128, 16, 128, Topology::Torus);
    let bricks: Vec<Cell> = grid([0, 0], 8, 2).collect();
    let size = (320, 180);
    let cam = |zoom: f32| {
        let mut cam = CoreCamera::perspective([64., 4., 64.], 30., 40., 50., zoom);
        cam.zoom = zoom;
        with_haze(cam.view(size), 400.)
    };
    let look = aim_at(&cam(120.), size, [64., 4., 64.]);
    for event in ["forget", "replace", "replace with others"] {
        let source = Arc::new(source_of(&c, bricks.iter().copied(), 1));
        let mut run = Run::new(size, look, BIG, [4, 2, 1]);
        for _ in 0..5 {
            run.frame(&source, &cam(120.), event);
        }
        // A jump in: levels change and fade over the next pictures.
        for _ in 0..6 {
            run.frame(&source, &cam(40.), event);
        }
        assert!(run.r.counts.fading > 0, "{event}: a fade is in progress");
        let next = match event {
            "forget" => {
                run.a.forget_device();
                run.r.forget_device();
                run.core = Core::default();
                source.clone()
            }
            "replace" => Arc::new(source_of(&c, bricks.iter().copied(), 1)),
            _ => Arc::new(source_of(&c, grid([1, 1], 8, 2), 1)),
        };
        if event != "forget" {
            // The picture that meets the new world: everything drawn before taken away from
            // the core and every mesh released; nothing of the new world is baked yet.
            run.frame(&next, &cam(40.), &format!("{event}: the picture that meets it"));
            assert!(run.last.is_empty() && run.core.meshes.is_empty(), "{event}: the old world's copies or meshes stay on the core");
            // Its bakes, asked of real workers, are not waited for: they are stocked below.
            run.a.worker = None;
            run.r.worker = None;
        }
        run.stock(&next);
        let expect = run.fresh(&next, &cam(40.));
        run.frame(&next, &cam(40.), &format!("{event}: the picture after"));
        assert_eq!(run.last, expect, "{event}: the picture after is not a fresh presenter's");
        assert!(!expect.is_empty());
        for i in 0..40 {
            run.frame(&next, &cam(40. + i as f32), &format!("{event}: later"));
        }
    }
}

/// Clusters of bricks made and taken away over and over (each time at a new revision), with
/// the camera leaving and coming back: the table (watched boxes, copies, levels, holders) and
/// the meshes held on the core come back to the same size, never growing with the cycles.
#[test]
fn creating_and_releasing_copies_over_many_cycles_grows_nothing() {
    let c = world(64, 16, 64, Topology::Torus);
    let size = (320, 180);
    let here = with_haze(CoreCamera::perspective([32., 4., 32.], 0., 40., 55., 50.).view(size), 200.);
    // Looking up into the sky: no lap is seen.
    let away = from_eye([32., 60., 32.], 0., -60., 55., size, 200.);
    let mut run = Run::new(size, PINNED, BIG, [1, 1, 1]);
    let mut s = source_of(&c, [[3, 0, 3]], 1);
    run.frame(&Arc::new(s.clone()), &here, "start");
    let cluster: Vec<Cell> = (0..4).flat_map(|x| (0..2).map(move |z| [x, 0, 4 + z])).collect();
    let sizes = |run: &Run| {
        let a = &run.a;
        [a.nodes.len(), a.nodes.len() - a.free.len(), a.units.len(), a.outcomes.len(), a.book.len(), a.allocated.len(),
         a.seen_by.len(), a.kept_by.len(), a.charged.len(), run.core.copies.len(), run.core.meshes.len()]
    };
    let mut baseline = None;
    let mut most_nodes = 0;
    for cycle in 0..150 {
        let edits: Vec<(Cell, bool)> = cluster.iter().map(|&b| (b, true)).collect();
        s = publish(&s, &edits, 32);
        run.frame(&Arc::new(s.clone()), &here, &format!("cycle {cycle}: made"));
        assert!(run.last.len() > 1, "cycle {cycle}: the cluster is drawn");
        if cycle % 10 == 5 {
            run.frame(&Arc::new(s.clone()), &away, &format!("cycle {cycle}: away"));
            run.frame(&Arc::new(s.clone()), &here, &format!("cycle {cycle}: back"));
        }
        let edits: Vec<(Cell, bool)> = cluster.iter().map(|&b| (b, false)).collect();
        s = publish(&s, &edits, 32);
        let src = Arc::new(s.clone());
        run.frame(&src, &here, &format!("cycle {cycle}: taken away"));
        let now = sizes(&run);
        most_nodes = most_nodes.max(now[0]);
        match baseline {
            None if cycle >= 2 => baseline = Some((now, most_nodes)),
            None => {}
            Some((b, nodes)) => {
                assert_eq!(&now[1..], &b[1..], "cycle {cycle}: the table's sizes moved (live nodes, units, copies, levels, allocated, holders, core copies, core meshes)");
                assert!(now[0] <= nodes, "cycle {cycle}: the node list grew from {nodes} to {}", now[0]);
            }
        }
    }
}

/// With space for just one mesh, an edit to the losing brick must survive a still
/// frame. Removing the winner makes room for the new mesh at once.
#[test]
fn fine_picture_promotes_the_edited_brick_after_its_neighbour_leaves() {
    let c = world(256, 16, 256, Topology::Torus);
    let (near, far) = ([12, 0, 3], [12, 0, 5]);
    let first = Arc::new(source_of(&c, [near, far], 1));
    let edited = Arc::new(publish(&first, &[(far, true)], 4));
    let removed = Arc::new(publish(&edited, &[(near, false)], 4));
    let restored = Arc::new(publish(&removed, &[(near, true)], 4));
    let size = (320, 320);
    let view = from_eye([100., 4., 0.], 0., 0., 90., size, 80.);
    for limits in [(2, BIG.1), (BIG.0, 16)] {
        let look = LodLook { target_px: 2e-4, ..PINNED };
        let mut run = Run::new(size, look, limits, [2; 3]);
        for (source, winner, revision) in [(&first, near, 1), (&edited, near, 1), (&removed, far, 2), (&restored, near, 4)] {
            run.frame(source, &view, "one brick fits");
            assert_eq!(run.core.copies.len(), 1);
            assert_eq!(run.core.meshes.len(), 1);
            let shown = &run.core.copies[&winner.map(|v| v * SIDE)];
            assert_eq!(shown.2[0], Arc::as_ptr(&run.meshes[&(winner, revision, 0)]) as usize);
            assert_eq!((run.a.counts.submitted_quads, run.a.counts.resident_bytes), (2, 16));
            assert!(run.a.keep(Some(source), &view, size, look, Some(limits)));
            assert_eq!((run.a.counts.budgeted, run.a.counts.admitted), (0, 0));
        }
    }
}

#[test]
fn bent_orbit_reveals_an_edited_patch_across_the_seam() {
    use cubarium_gpu::wgpu_backend::render_core::horizon::Bend;
    let c = world(512, 256, 512, Topology::Torus);
    let high = [0, 15, 20];
    let mut source = Arc::new(source_of(&c, [high, [2, 0, 20]], 1));
    let size = (320, 180);
    let mut run = Run::new(size, LodLook { target_px: 0.01, ..PINNED }, BIG, [1; 3]);
    // Looking across x=512, the top at z=168 rises from y=73.6 to 76.1.
    // The curved horizon lowers the high box's bottom from y=83.6 to 74.
    // At four steps back it is still above the picture. At six it must show.
    for d in [0., 1., 2., 3., 4., 6., 4., 2., 0.] {
        let focus = [512., 4., 40. - d];
        let mut cam = CoreCamera::perspective(focus, 0.04 * d, 0., 45., 40.);
        cam.pitch_deg = 0.;
        let mut view = with_haze(cam.view(size), 240.);
        view.bend = Bend { at: [focus[0], focus[2]], flat: 80., k: 1. / 64. };
        if run.frames == 2 {
            source = Arc::new(publish(&source, &[(high, true)], 4));
        }
        run.frame(&source, &view, &format!("bent orbit at step {d}"));
        if run.frames > 1 {
            assert_eq!(run.a.counts.full, 0, "exercise the retained watch");
        }
        assert_eq!(run.core.copies.len(), if d == 6. { 2 } else { 1 });
        if d == 6. {
            let copy = &run.core.copies[&[512, 120, 160]];
            assert_eq!(copy.2[0], Arc::as_ptr(&run.meshes[&(high, 2, 0)]) as usize);
        }
    }
}

#[test]
fn bent_orbit_replaces_both_fade_layers_before_returning_budget_to_a_neighbour() {
    use cubarium_gpu::wgpu_backend::render_core::horizon::Bend;
    let c = world(512, 64, 512, Topology::Torus);
    let (near, next) = ([32, 0, 3], [32, 0, 6]);
    let source = Arc::new(source_of(&c, [near, next, [32, 0, 7]], 1));
    let size = (320, 320);
    let view = |yaw, z| {
        let mut v = from_eye([256., 4., z], yaw, 0., 90., size, 120.);
        v.bend = Bend { at: [256., z + 40.], flat: 8., k: 1. / 128. };
        v
    };
    let look = LodLook { fade_s: 0.06, ..aim_at(&view(0., 0.), size, [260., 4., 28.]) };
    // Three patches compete for two quads. Backing away takes the nearest
    // from level 1 to 2, so its two layers fill the budget until the fade ends.
    let mut run = Run::new(size, look, (2, BIG.1), [1; 3]);
    run.frame(&source, &view(0., 0.), "two patches fit");
    run.frame(&source, &view(1., -24.), "start the fade");
    let edited = Arc::new(publish(&source, &[(near, true), (next, true)], 4));
    for i in 1..=4 {
        run.frame(&edited, &view(1. + 0.1 * i as f32, -24.), &format!("after edit {i}"));
        assert_eq!(run.a.counts.submitted_quads, 2);
        assert!(run.a.counts.demoted > 0);
        let mesh = |b, level| Arc::as_ptr(&run.meshes[&(b, 2, level)]) as usize;
        let layers = run.core.copies[&near.map(|x| x * SIDE)].2;
        if i < 4 {
            assert_eq!(layers, [mesh(near, 1), mesh(near, 2)]);
            assert_eq!(run.core.copies.len(), 1);
        } else {
            assert_eq!(layers, [mesh(near, 2), 0]);
            assert_eq!(run.core.copies[&next.map(|x| x * SIDE)].2, [mesh(next, 2), 0]);
        }
    }
}

//! PIC-TESTS (independent pass on VINE-PREP), the presenter: each copy on each lap of a torus
//! draws every side a perspective eye can see at its own place; the quad cap counts the quads
//! a copy submits (its sides' quads, counted here face by face) and no more; and an eye moving
//! across brick planes under a binding cap ends at the admission a fresh presenter makes of
//! the last view.
//!
//! The sides an eye can see, worked from the brick's geometry: a brick's faces of side `+a` lie
//! on planes from `lo + 1/8` to `lo + 8` along `a`, so an eye past `lo + 1/8` can see some;
//! those of `-a` from `lo` to `lo + 8 - 1/8`, so an eye short of `hi - 1/8` can. (Flat views.)
use super::*;
use crate::voxel::vine_fine::live::empty_source;
use cubarium_gpu::wgpu_backend::render_core::{CoreCamera, Projection};
use cubarium_voxel::{Config, Topology};

/// A perspective view from `eye` looking along `yaw` and down `pitch`, with ground in reach to
/// `haze` voxels (its laps).
fn eye_view(eye: [f32; 3], yaw: f32, pitch: f32, haze: f32, size: (u32, u32)) -> CoreView {
    let (y, p) = (yaw.to_radians(), pitch.to_radians());
    let f = [y.sin() * p.cos(), -p.sin(), y.cos() * p.cos()];
    let view = CoreCamera {
        focus: std::array::from_fn(|i| eye[i] + f[i] * 30.),
        yaw_deg: yaw,
        pitch_deg: pitch,
        zoom: 30.,
        projection: Projection::Perspective { fov_y_deg: 70. },
        slice: None,
    }
    .view(size);
    CoreView { haze_full: haze, ..view }
}

/// Level `l`'s mesh of a brick: `(k + 1) + 6 l` quads of side `k`, grouped by side.
fn mesh(l: u8) -> Faces {
    Arc::new((0..6u32).flat_map(|k| (0..k + 1 + 6 * u32::from(l)).map(move |i| [i | k << 18 | u32::from(l) << 21, 0])).collect())
}

/// An `n x n` field of vine bricks on the ground of a torus `8 n` round, at revision 1, and the
/// meshes of every level of each (shared, so presenters given them draw the same `Arc`s).
fn field(n: i32) -> (Arc<Source>, Vec<(Key, Faces)>) {
    let c = Config { width: (8 * n) as u32, height: 16, depth: (8 * n) as u32, topology: Topology::Torus, ..Default::default() };
    let mut source = empty_source(c);
    let mut meshes = Vec::new();
    for x in 0..n {
        for z in 0..n {
            source.set_brick([x, 0, z], Some(1));
            for l in 0..3u8 {
                meshes.push((([x, 0, z], 1, l), mesh(l)));
            }
        }
    }
    (Arc::new(source), meshes)
}

fn stock(p: &mut Presenter, meshes: &[(Key, Faces)]) {
    for (k, f) in meshes {
        p.ready.entry(*k).or_insert_with(|| f.clone());
        p.costs.insert(*k, f.len());
        if let Some(b) = side_bounds(f) {
            p.bounds.insert(*k, b);
        }
    }
}

/// Every copy drawn: its id, and what it draws.
fn drawn(p: &Presenter) -> Vec<(CopyId, CopyDraw)> {
    let mut v: Vec<_> = p.outcomes.iter().filter_map(|(id, o)| o.drawn.as_ref().map(|d| (*id, d.copy()))).collect();
    v.sort_unstable_by_key(|(id, _)| *id);
    v
}

/// The quads a copy submits, counted face by face: those of its layers (in its kept ranges)
/// whose side it draws.
fn submitted(d: &CopyDraw) -> u64 {
    d.layers.iter().flatten().map(|faces| {
        faces.iter().enumerate().filter(|(i, f)| {
            d.sides & (1 << ((f[0] >> 18) & 7)) != 0 && d.ranges.as_ref().is_none_or(|r| r.iter().any(|r| r.contains(&(*i as u32))))
        }).count() as u64
    }).sum()
}

/// The sides of the brick at `origin` a flat perspective eye can see (bits as `Sides`: -z 0,
/// +y 1, +z 2, -x 3, +x 4, -y 5).
fn seeable(origin: [i32; 3], eye: [f32; 3]) -> u8 {
    let mut s = 0;
    for (a, neg, pos) in [(0, 3, 4), (1, 5, 1), (2, 0, 2)] {
        let lo = origin[a] as f32;
        if eye[a] > lo + 0.125 {
            s |= 1 << pos;
        }
        if eye[a] < lo + 8.0 - 0.125 {
            s |= 1 << neg;
        }
    }
    s
}

fn picture(p: &Presenter) -> Vec<(CopyId, [i32; 3], u8, [usize; 2], u32)> {
    drawn(p).into_iter().map(|(id, d)| (id, d.origin, d.sides, d.layers.each_ref().map(|l| l.as_ref().map_or(0, |f| Arc::as_ptr(f) as usize)), d.weight_b.to_bits())).collect()
}

/// A world swap retires a visible mesh and a partly uploaded neighbour. The scan
/// produces the removals, so they must survive the join even with nothing to admit.
#[test]
fn a_joined_world_swap_releases_both_drawn_and_staged_vines() {
    let config = Config { width: 128, height: 16, depth: 32, topology: Topology::Ring, ..Default::default() };
    let (left, right) = ([7, 0, 1], [8, 0, 1]);
    let mut old = empty_source(config.clone());
    old.set_brick(left, Some(1));
    old.set_brick(right, Some(1));
    let mut new = empty_source(config);
    new.set_brick(left, Some(1)); // Same coordinates and revision, different world.
    let (old, new) = (Arc::new(old), Arc::new(new));
    let (drawn, staged, replacement) = (mesh(0), mesh(0), mesh(0));
    let size = (320, 180);
    let view = |yaw| eye_view([64., 4., 0.], yaw, 0., 32., size);
    let look = LodLook { target_px: 1e-3, fade_s: 0., ..Default::default() };
    let pool = rayon::ThreadPoolBuilder::new().num_threads(2).build().unwrap();
    let caller = std::thread::current().id();
    let frame = |p: &mut Presenter, source: &Arc<Source>, view: CoreView, now| {
        let mut scan = None;
        pool.in_place_scope(|scope| {
            scope.spawn(|_| {
                scan = Some(p.scan(source, &view, size, look, now, (1000, 10000)));
            });
        });
        let mut uploads = Vec::new();
        let picked = p.finish(scan.unwrap(), |faces, budget| {
            assert_eq!(std::thread::current().id(), caller);
            uploads.push(faces.clone());
            let done = !Arc::ptr_eq(faces, &staged);
            let bytes = if done { faces.len() * 8 } else { 8 };
            assert!(bytes <= budget);
            (done, bytes)
        });
        (picked, uploads)
    };
    let mut p = Presenter::default();
    stock(&mut p, &[((left, 1, 0), drawn.clone()), ((right, 1, 0), staged.clone())]);
    let (first, uploads) = frame(&mut p, &old, view(0.), 0.);
    assert_eq!(uploads.len(), 2);
    assert!(matches!(&first.changes[..], [CopyChange::Set(d)] if d.origin == [56, 0, 8]));
    assert!(first.released.is_empty());

    // Look out of the ring's front wall during the swap. No new bake is needed.
    let (swap, uploads) = frame(&mut p, &new, view(180.), 1.);
    assert!(uploads.is_empty());
    assert!(matches!(&swap.changes[..], [CopyChange::Gone([56, 0, 8])]));
    assert_eq!(swap.released.len(), 2);
    for old_mesh in [&drawn, &staged] {
        assert!(swap.released.iter().any(|f| Arc::ptr_eq(f, old_mesh)));
    }

    stock(&mut p, &[((left, 1, 0), replacement.clone())]);
    let (back, uploads) = frame(&mut p, &new, view(0.), 2.);
    assert!(matches!(&uploads[..], [f] if Arc::ptr_eq(f, &replacement)));
    assert!(matches!(&back.changes[..], [CopyChange::Set(d)] if d.origin == [56, 0, 8]
        && d.layers[0].as_ref().is_some_and(|f| Arc::ptr_eq(f, &replacement))));
    assert!(back.released.is_empty());
}

/// A torus 32 round seen over several laps: every copy is drawn at its own lap's place with
/// every side the eye can see there; copies of one brick on different laps draw different
/// sides; the count the cap takes is the quads submitted, fewer than the copies' whole meshes;
/// and a cap of exactly that keeps everything at the level it had.
#[test]
fn each_copy_on_each_lap_draws_the_sides_its_eye_sees_and_the_cap_counts_only_those() {
    let (source, meshes) = field(4);
    let size = (320, 180);
    let eye = [16.5f32, 14.25, -10.5];
    let view = eye_view(eye, 10., 35., 100., size);
    let look = LodLook { target_px: 1e-3, fade_s: 0.0, ..Default::default() };
    let mut p = Presenter::default();
    stock(&mut p, &meshes);
    p.frame(Some(&source), &view, size, look, 0., Some((1 << 30, 1 << 30)), |_, _| (true, 0));
    let copies = drawn(&p);
    assert!(copies.len() > 16, "the fixture: copies on several laps ({})", copies.len());
    let eye = view.eye;
    let (mut sum, mut whole) = (0, 0);
    let mut by_brick: FxHashMap<Cell, FxHashSet<u8>> = FxHashMap::default();
    for ((brick, lap), d) in &copies {
        let at = [brick[0] * 8 + lap.0 * 32, brick[1] * 8, brick[2] * 8 + lap.1 * 32];
        assert_eq!(d.origin, at, "brick {brick:?} lap {lap:?}: drawn at another place");
        let want = seeable(d.origin, eye);
        assert_eq!(d.sides & want, want, "brick {brick:?} lap {lap:?}: sides {:06b} leave out {:06b} the eye at {eye:?} sees", d.sides, want & !d.sides);
        sum += submitted(d);
        whole += d.layers.iter().flatten().map(|f| f.len() as u64).sum::<u64>();
        by_brick.entry(*brick).or_default().insert(d.sides);
    }
    assert!(copies.iter().any(|((_, lap), _)| *lap != (0, 0)), "no copy off the first lap");
    assert!(by_brick.values().any(|s| s.len() > 1), "no brick draws other sides on another lap");
    assert_eq!(p.counts.submitted_quads, sum, "the cap's count is not the quads submitted");
    assert!(sum < whole, "the fixture: the sides left out hold quads ({sum} of {whole})");
    assert_eq!(p.counts.demoted, 0);
    // A cap of exactly the submitted quads cuts nothing and draws the same.
    let mut q = Presenter::default();
    stock(&mut q, &meshes);
    q.frame(Some(&source), &view, size, look, 0., Some((sum as u32, 1 << 30)), |_, _| (true, 0));
    assert_eq!(q.counts.demoted, 0, "a cap of the submitted quads cut a copy");
    assert_eq!(picture(&q), picture(&p));
}

/// An eye sliding across brick planes (the sides changing) under a quad cap that cuts most
/// copies, then held still: the presenter that moved draws, at the end, what a fresh presenter
/// draws of the last view, and what a whole admission draws at every step.
#[test]
fn a_moving_eye_under_a_binding_cap_ends_at_a_fresh_admission() {
    let (source, meshes) = field(6);
    let size = (320, 180);
    let look = LodLook { target_px: 1e-3, fade_s: 0.0, ..Default::default() };
    let at = |i: usize| eye_view([8.25 + 0.75 * i as f32, 18.5, -6.5], 5. + i as f32, 45., 60., size);
    // The cap: half the quads the last view submits uncapped.
    let mut free = Presenter::default();
    stock(&mut free, &meshes);
    free.frame(Some(&source), &at(40), size, look, 0., Some((1 << 30, 1 << 30)), |_, _| (true, 0));
    let cap = (free.counts.submitted_quads / 2) as u32;
    let limits = Some((cap, 1 << 30));
    let (mut a, mut r) = (Presenter::default(), Presenter::default());
    let mut sides_seen = FxHashSet::default();
    for i in 0..=40 {
        let now = 0.25 * i as f64;
        stock(&mut a, &meshes);
        stock(&mut r, &meshes);
        a.frame(Some(&source), &at(i), size, look, now, limits, |_, _| (true, 0));
        r.reference = None;
        r.frame(Some(&source), &at(i), size, look, now, limits, |_, _| (true, 0));
        assert!(a.counts.demoted > 0, "step {i}: the cap binds");
        assert!(a.counts.submitted_quads <= u64::from(cap), "step {i}: over the cap");
        assert_eq!(picture(&a), picture(&r), "step {i}: the moving presenter and a whole admission differ");
        sides_seen.extend(drawn(&a).into_iter().map(|(_, d)| d.sides));
    }
    assert!(sides_seen.len() >= 3, "the walk changes the sides drawn: {sides_seen:?}");
    // Held still at the last view; a fresh presenter given the same view and clocks.
    let mut fresh = Presenter::default();
    for (k, now) in [10.5, 11.0, 12.0].into_iter().enumerate() {
        stock(&mut a, &meshes);
        stock(&mut fresh, &meshes);
        a.frame(Some(&source), &at(40), size, look, now, limits, |_, _| (true, 0));
        fresh.frame(Some(&source), &at(40), size, look, now, limits, |_, _| (true, 0));
        if k > 0 {
            assert_eq!((a.counts.admitted, a.counts.full), (0, 0), "still picture {k}: admitted again");
        }
    }
    assert_eq!(picture(&a), picture(&fresh), "the moved presenter ends elsewhere than a fresh one");
    assert_eq!(a.counts.submitted_quads, fresh.counts.submitted_quads);
    assert_eq!(a.counts.copies_by_level, fresh.counts.copies_by_level);
}

#[test]
fn a_cut_mesh_keeps_its_bytes_until_the_last_lap_leaves() {
    let mut source = empty_source(Config {
        width: 64, height: 16, depth: 128, topology: Topology::Torus, ..Default::default()
    });
    let brick = [0, 0, 5];
    source.set_brick(brick, Some(1));
    let mut source = Arc::new(source);
    let size = (320, 180);
    let view = |yaw| eye_view([36., 4., 0.], yaw, 0., 64., size);
    let look = LodLook { target_px: 1e-3, fade_s: 0., ..Default::default() };
    let mut p = Presenter::default();
    let old = mesh(0);
    stock(&mut p, &[((brick, 1, 0), old.clone())]);
    // Looking between two copies, both show -z and both y sides (1+2+6).
    // The left also shows +x (5), the right -x (4). The mesh has 21 quads.
    p.frame(Some(&source), &view(0.), size, look, 0., Some((27, 168)), |_, _| (true, 0));
    assert_eq!((p.counts.submitted_quads, p.counts.resident_bytes), (27, 168));

    // Supply the cut's surviving ranges in the old mesh. No replacement
    // level fits. One -z, two -x and three +x quads survive.
    let edited = Arc::make_mut(&mut source);
    edited.set_brick(brick, Some(2));
    edited.membership = edited.bricks.clone();
    p.survivors.insert((brick, 1, 0), (2, Some(Arc::new(vec![0..1, 6..8, 10..13]))));
    stock(&mut p, &[((brick, 2, 0), mesh(0)), ((brick, 2, 1), mesh(1)), ((brick, 2, 2), mesh(2))]);
    let frame = |p: &mut Presenter, yaw, now, cap| {
        p.frame(Some(&source), &view(yaw), size, look, now, Some((cap, 168)), |_, _| panic!("replacement over cap"))
    };
    let cut = frame(&mut p, 0., 1., 7);
    assert!(cut.released.is_empty());
    assert_eq!(drawn(&p).iter().map(|(_, d)| submitted(d)).collect::<Vec<_>>(), [4, 3]);
    assert_eq!((p.counts.submitted_quads, p.counts.resident_bytes), (7, 168));

    let turn = frame(&mut p, 35., 2., 7);
    assert!(matches!(&turn.changes[..], [CopyChange::Gone([0, 0, 40])]));
    assert!(turn.released.is_empty());
    assert_eq!((p.counts.submitted_quads, p.counts.resident_bytes), (3, 168));

    let tight = frame(&mut p, 35., 3., 2);
    assert!(matches!(&tight.changes[..], [CopyChange::Gone([64, 0, 40])]));
    assert!(matches!(&tight.released[..], [f] if Arc::ptr_eq(f, &old)));
    assert_eq!((p.counts.submitted_quads, p.counts.resident_bytes), (0, 0));
}

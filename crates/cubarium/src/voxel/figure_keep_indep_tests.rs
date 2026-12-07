//! PIC-TESTS (independent pass on POSE-FAR): the animal keep by on-screen size.
//!
//! Requirements, not output: an animal whose largest drawn wrap copy spans less than the least
//! size is not posed; the followed and the highlighted (the keep's `always`) are posed wherever
//! they are; a body at or behind the eye is always kept; copies across the ring's x seam and
//! the torus's z seam count; a caster is kept while its shadow is at least the shadow size; a
//! least size of 0 keeps what no sight keeps; an animal that comes back over the size draws
//! exactly as one that never left; a frame at the last frame's clock poses every figure.
//!
//! Expected sizes are worked by hand from a pinhole: a sphere `b` round whose nearest point is
//! `d` voxels in front of the eye spans `2 b f / d` pixels at `f` pixels a voxel at unit depth
//! (`FigureSight`'s documented measure), `2 b p` in a parallel view of `p` pixels a voxel.
use super::*;
use proptest::prelude::*;

const NO_SHADOW_KEEP: f64 = 1.0e12;
const DOWN: [f64; 3] = [0.0, 1.0, 0.0];

fn sight(eye: [f64; 3], forward: [f64; 3], focal_px: f64, flat_px: f64, min_px: f64, shadow_min_px: f64) -> FigureSight {
    FigureSight { planes: Vec::new(), bend: [0.0; 4], draw_distance: 0.0, eye, forward, focal_px, flat_px, min_px, shadow_min_px }
}

fn keep_of(grounds: Vec<([f64; 2], [f64; 2])>, toward: [f64; 3], sight: Option<FigureSight>, always: Vec<u64>) -> FigureKeep {
    FigureKeep { grounds, height: 32.0, toward, margin: 0.0, always, sight }
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-9 * b.abs().max(1.0)
}

/// A pinhole at the origin's x, 5 up, looking along +z at 100 px a voxel; a body 1 round
/// that reaches 2 from its centre at depth z has its nearest point z - 2 in front: it spans
/// 200 / (z - 2) px. At a least size of 2 the edge is z = 102.
#[test]
fn a_body_is_posed_exactly_while_its_nearest_point_spans_the_least_size() {
    let k = keep_of(
        vec![([-10.0, 10.0], [0.0, 400.0])],
        DOWN,
        Some(sight([0.0, 5.0, 0.0], [0.0, 0.0, 1.0], 100.0, 0.0, 2.0, NO_SHADOW_KEEP)),
        Vec::new(),
    );
    let at = |z: f64| [0.0, 5.0, z];
    let near = k.view_px(at(101.0), 2.0, 1.0, 256.0, 0.0).expect("in view");
    assert!(close(near, 200.0 / 99.0), "z 101: {near} px, by hand {}", 200.0 / 99.0);
    let far = k.view_px(at(103.0), 2.0, 1.0, 256.0, 0.0).expect("in view");
    assert!(close(far, 200.0 / 101.0), "z 103: {far} px, by hand {}", 200.0 / 101.0);
    assert!(k.keeps(at(101.0), 2.0, 1.0, 256.0, 0.0), "2.02 px is over 2");
    assert!(!k.keeps(at(103.0), 2.0, 1.0, 256.0, 0.0), "1.98 px is under 2");
    // The size is of the body's own sphere, not of its (larger) reach: a body twice as big
    // at z 103 spans 3.96 px.
    assert!(k.keeps(at(103.0), 2.0, 2.0, 256.0, 0.0));

    // A parallel view: 0.75 px a voxel everywhere, so a body 1 round spans 1.5 px near or far.
    let flat = |min: f64| keep_of(
        vec![([-10.0, 10.0], [0.0, 400.0])],
        DOWN,
        Some(sight([0.0, 5.0, 0.0], [0.0, 0.0, 1.0], 0.0, 0.75, min, NO_SHADOW_KEEP)),
        Vec::new(),
    );
    for z in [3.0, 300.0] {
        assert!(close(flat(1.5).view_px(at(z), 2.0, 1.0, 256.0, 0.0).unwrap(), 1.5));
        assert!(flat(1.5).keeps(at(z), 2.0, 1.0, 256.0, 0.0), "parallel, z {z}: 1.5 px at a least 1.5");
        assert!(!flat(1.51).keeps(at(z), 2.0, 1.0, 256.0, 0.0), "parallel, z {z}: 1.5 px under 1.51");
    }
}

/// A body at the eye, or one whose sphere reaches back past the eye's plane, or one behind
/// it, is never left out for its size, however large the least size.
#[test]
fn a_body_at_or_behind_the_eye_is_kept_however_large_the_least_size() {
    let k = keep_of(
        vec![([-10.0, 10.0], [-50.0, 50.0])],
        DOWN,
        Some(sight([0.0, 5.0, 0.0], [0.0, 0.0, 1.0], 1.0e-3, 0.0, 1.0e6, NO_SHADOW_KEEP)),
        Vec::new(),
    );
    for z in [0.0, 1.5, -30.0] {
        assert!(k.keeps([0.0, 5.0, z], 2.0, 1.0, 256.0, 0.0), "z {z}");
    }
    // The fixture leaves out a body clearly in front of the eye.
    assert!(!k.keeps([0.0, 5.0, 30.0], 2.0, 1.0, 256.0, 0.0));
}

/// A world 64 round in x. The eye at x 100 looks along -x at 20 px a voxel; a body (1 round,
/// reach 1) at x 10 is 90 deep (0.449 px), its copy a lap on at x 74 is 26 deep (40 / 25 =
/// 1.6 px). The largest drawn copy decides; a copy not drawn does not count. The same along z
/// on a torus 64 deep, and on a ring (z does not wrap) the far copy does not exist.
#[test]
fn the_largest_drawn_copy_across_the_seams_decides() {
    let s = |eye, forward| Some(sight(eye, forward, 20.0, 0.0, 1.0, NO_SHADOW_KEEP));
    let own = ([6.0, 16.0], [10.0, 20.0]);
    let lap = ([70.0, 80.0], [10.0, 20.0]);
    let x_keep = |grounds| keep_of(grounds, DOWN, s([100.0, 5.0, 15.0], [-1.0, 0.0, 0.0]), Vec::new());
    let body = [10.0, 5.0, 15.0];
    let both = x_keep(vec![own, lap]).view_px(body, 1.0, 1.0, 64.0, 0.0).unwrap();
    assert!(close(both, 1.6), "the copy at x 74: {both}");
    assert!(x_keep(vec![own, lap]).keeps(body, 1.0, 1.0, 64.0, 0.0));
    assert!(x_keep(vec![lap]).keeps(body, 1.0, 1.0, 64.0, 0.0), "only the copy across the seam drawn");
    let alone = x_keep(vec![own]).view_px(body, 1.0, 1.0, 64.0, 0.0).unwrap();
    assert!(close(alone, 2.0 * 20.0 / 89.0), "its own place: {alone}");
    assert!(!x_keep(vec![own]).keeps(body, 1.0, 1.0, 64.0, 0.0), "only the far copy drawn: 0.45 px");

    // z: the eye at z 100 looks along -z; the ground z 70..80 holds z 10 a lap on, on a torus.
    let z_keep = keep_of(vec![([10.0, 20.0], [70.0, 80.0])], DOWN, s([15.0, 5.0, 100.0], [0.0, 0.0, -1.0]), Vec::new());
    let body = [15.0, 5.0, 10.0];
    let torus = z_keep.view_px(body, 1.0, 1.0, 64.0, 64.0).unwrap();
    assert!(close(torus, 1.6), "the copy at z 74: {torus}");
    assert!(z_keep.keeps(body, 1.0, 1.0, 64.0, 64.0));
    assert_eq!(z_keep.view_px(body, 1.0, 1.0, 64.0, 0.0), None, "a ring's z does not wrap");
    assert!(!z_keep.keeps(body, 1.0, 1.0, 64.0, 0.0));
}

/// The light from +x at 45 degrees. A caster at x 30, 20 up, is outside the ground x 0..20,
/// but its light line passes x 20 at y 10: it shades what is in view. It is kept while its
/// shadow spans the shadow size, and no longer; the shadow is no smaller than the body would
/// be at the same depth (a slanted light stretches it) and not absurdly larger.
#[test]
fn a_caster_out_of_view_is_kept_exactly_while_its_shadow_is_big_enough() {
    let s = std::f64::consts::FRAC_1_SQRT_2;
    let at = |shadow_min: f64| keep_of(
        vec![([0.0, 20.0], [10.0, 20.0])],
        [s, s, 0.0],
        Some(sight([10.0, 5.0, -85.0], [0.0, 0.0, 1.0], 50.0, 0.0, 1.0e6, shadow_min)),
        Vec::new(),
    );
    let c = [30.0, 20.0, 15.0];
    assert_eq!(at(1.0).view_px(c, 1.0, 1.0, 256.0, 0.0), None, "the body itself is out of view");
    let shadow = at(1.0).shadow_px(c, 1.0, 1.0, 256.0, 0.0).expect("its shadow falls into view");
    let body_there = 2.0 * 1.0 * 50.0 / (100.0 - 1.0);
    assert!(shadow >= body_there - 1e-9, "shadow {shadow} px under the body's own {body_there}");
    assert!(shadow <= 4.0 * body_there, "shadow {shadow} px: more than four bodies across");
    assert!(at(shadow * 0.999).keeps(c, 1.0, 1.0, 256.0, 0.0), "a shadow just over the size keeps it");
    assert!(!at(shadow * 1.001).keeps(c, 1.0, 1.0, 256.0, 0.0), "a shadow just under the size does not");
    assert!(at(0.0).keeps(c, 1.0, 1.0, 256.0, 0.0));
    // A caster whose shadow lands far from the view keeps nothing, whatever the size.
    assert_eq!(at(0.0).shadow_px([140.0, 20.0, 15.0], 1.0, 1.0, 256.0, 0.0), None);
    assert!(!at(0.0).keeps([140.0, 20.0, 15.0], 1.0, 1.0, 256.0, 0.0));
}

fn unit(v: [f64; 3]) -> [f64; 3] {
    let n = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if n < 1e-6 { [0.0, 0.0, 1.0] } else { v.map(|x| x / n) }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 400, failure_persistence: None, ..ProptestConfig::default() })]

    /// A least size of 0 (body and shadow) keeps exactly what a keep with no sight keeps,
    /// across seams, shadows, the eye's side and both projections (the app's sight: no plane
    /// or draw-distance test).
    #[test]
    fn a_least_size_of_zero_keeps_what_no_sight_keeps(
        c in (-80.0f64..400.0, 0.0f64..40.0, -80.0f64..400.0),
        r in 0.5f64..6.0,
        body_share in 0.1f64..1.0,
        torus in any::<bool>(),
        grounds in prop::collection::vec((-100.0f64..300.0, 1.0f64..90.0, -100.0f64..300.0, 1.0f64..90.0), 1..4),
        toward in (-1.0f64..1.0, -0.2f64..1.0, -1.0f64..1.0),
        margin in 0.0f64..8.0,
        eye in (-100.0f64..400.0, 0.0f64..120.0, -100.0f64..400.0),
        forward in (-1.0f64..1.0, -1.0f64..0.2, -1.0f64..1.0),
        parallel in any::<bool>(),
        px in 0.01f64..400.0,
    ) {
        let grounds: Vec<_> = grounds.into_iter().map(|(x, w, z, d)| ([x, x + w], [z, z + d])).collect();
        let toward = unit([toward.0, toward.1, toward.2]);
        let s = sight([eye.0, eye.1, eye.2], unit([forward.0, forward.1, forward.2]),
            if parallel { 0.0 } else { px }, if parallel { px } else { 0.0 }, 0.0, 0.0);
        let with = FigureKeep { margin, ..keep_of(grounds.clone(), toward, Some(s), Vec::new()) };
        let without = FigureKeep { margin, ..keep_of(grounds, toward, None, Vec::new()) };
        let (width, depth) = (64.0, if torus { 64.0 } else { 0.0 });
        let c = [c.0, c.1, c.2];
        let body = r * body_share;
        prop_assert_eq!(with.keeps(c, r, body, width, depth), without.keeps(c, r, body, width, depth));
        prop_assert_eq!(with.view_px(c, r, body, width, depth).is_some(), without.view_px(c, r, body, width, depth).is_some());
    }
}

// --- through the track ------------------------------------------------------------------------

fn spec(id: u64, model: ModelId, pos: [f64; 3], h: f64) -> Spec {
    Spec { key: (id, 0), model, pos, orient: Orient::Ground(h), palette: vec![PaletteEntry::default()], pose: None, clips: Vec::new(), aim: None }
}

fn model(models: &mut FigureModels, key: u64, cells: i32) -> ModelId {
    models
        .intern(key, || {
            ((0..cells).map(|i| Cell { offset: [i, 0, 0], paint: Paint::Flat, class: CLASS_NONE, head: false, glyph: 0, bone: 0 }).collect(), 0)
        })
        .unwrap()
}

fn posed(frame: &FigureFrame) -> Vec<u64> {
    frame.figures.iter().map(|f| f.id).collect()
}

/// A keep of the ground x and z 0..64 seen by a pinhole at x 32, 30 up, z -100 looking along
/// +z at `focal` px a voxel: at 1e-3 every body there is far under 1.5 px, at 1e4 far over.
fn far_keep(focal: f64, always: Vec<u64>) -> FigureKeep {
    keep_of(
        vec![([0.0, 64.0], [0.0, 64.0])],
        DOWN,
        Some(sight([32.0, 30.0, -100.0], [0.0, 0.0, 1.0], focal, 0.0, 1.5, 1.5)),
        always,
    )
}

/// Every body too small to see is not posed, but the followed and the highlighted ones (the
/// keep's `always`) are, even out of view; the one left out keeps its place for the picker.
#[test]
fn the_followed_and_highlighted_are_posed_however_small_and_others_are_not() {
    let mut models = FigureModels::default();
    let m = model(&mut models, 1, 1);
    let specs = [
        spec(1, m, [30.0, 2.0, 40.0], 0.0),
        spec(2, m, [31.0, 2.0, 41.0], 0.0),
        spec(3, m, [32.0, 2.0, 42.0], 0.0),
        // Out of view altogether, followed.
        spec(4, m, [200.0, 2.0, 200.0], 0.0),
    ];
    let mut track = FigureTrack::new(FigureConfig::default(), 256);
    track.push(100, &specs, 5.0);
    track.keep(Some(far_keep(1.0e-3, vec![1, 2, 4])));
    let (frame, picks) = track.frame(100.0, Some((2, 0.5)), &models);
    assert_eq!(posed(&frame), [1, 2, 4]);
    assert_eq!(picks.iter().map(|p| p.id).collect::<Vec<_>>(), [1, 2, 4]);
    assert_eq!(track.unposed(), [(3, [32.0, 2.0, 42.0])]);
    // Big enough, all four bodies in view are posed; 4 still only because it is followed.
    track.keep(Some(far_keep(1.0e4, Vec::new())));
    assert_eq!(posed(&track.frame(100.2, None, &models).0), [1, 2, 3]);
}

/// Two tracks given the same ticks: in one the animals shrink under the least size for a few
/// pictures (zoomed out) and come back; in the other they never leave. Pictures after the
/// return are the same, in each movement and turn mode, with a birth fading in, a model swap
/// cross-fading and headings turning while they were away.
#[test]
fn an_animal_that_comes_back_over_the_size_draws_as_if_it_never_left() {
    let mut models = FigureModels::default();
    let (small, big) = (model(&mut models, 1, 1), model(&mut models, 2, 3));
    let tick = |t: u64| {
        let h = 0.9 * (t - 100) as f64;
        let mut s = vec![spec(1, if t >= 101 { big } else { small }, [20.0 + (t - 100) as f64 * 0.7, 2.0, 30.0], h), spec(2, small, [40.0, 2.0, 30.0 + (t - 100) as f64 * 0.4], -h)];
        if t >= 101 {
            s.push(spec(3, small, [25.0, 2.0, 25.0], 0.3 * h));
        }
        s
    };
    for cfg in [
        FigureConfig::default(),
        FigureConfig { turn: Turn::Steps, turn_blend_s: 0.2, ..FigureConfig::default() },
        FigureConfig { movement: Movement::Stepped, stepped_turn_blend_s: 0.1, ..FigureConfig::default() },
    ] {
        let (mut left, mut stayed) = (FigureTrack::new(cfg.clone(), 256), FigureTrack::new(cfg.clone(), 256));
        // (push this tick first, clock, the leaving track's picture big enough)
        let script: [(Option<u64>, f64, bool); 9] = [
            (Some(100), 100.2, true),
            (Some(101), 101.1, true),
            (None, 101.3, false),
            (None, 101.6, false),
            (Some(102), 102.1, false),
            (None, 102.5, true),
            (None, 102.8, true),
            (Some(103), 103.2, true),
            (None, 103.9, true),
        ];
        for (i, (push, t, seen)) in script.into_iter().enumerate() {
            if let Some(k) = push {
                left.push(k, &tick(k), k as f64 / 20.0);
                stayed.push(k, &tick(k), k as f64 / 20.0);
            }
            left.keep(Some(far_keep(if seen { 1.0e4 } else { 1.0e-3 }, Vec::new())));
            stayed.keep(Some(far_keep(1.0e4, Vec::new())));
            let (a, pa) = left.frame(t, None, &models);
            let (b, pb) = stayed.frame(t, None, &models);
            if seen {
                assert!(a == b, "{cfg:?}: picture {i} at {t}: the animals that left draw otherwise\n{a:?}\n{b:?}");
                assert_eq!(pa, pb, "{cfg:?}: picture {i}: picks");
            } else {
                assert!(a.figures.is_empty(), "{cfg:?}: picture {i}: too small, yet posed");
                assert_eq!(left.unposed().len(), b.figures.len(), "{cfg:?}: picture {i}: each left out keeps its place");
            }
            if i == 5 {
                // The case is exercised: the first picture back draws a swap's cross-fade and a
                // birth's fade still under way.
                assert!(a.figures.iter().any(|f| f.b.is_some()), "{cfg:?}: no cross-fade on the return");
                assert!(a.figures.iter().any(|f| f.alpha < 1.0), "{cfg:?}: no fade on the return");
            }
        }
    }
}

/// A frame at the clock of the frame before (a paused world) poses every figure whatever its
/// keep says, unless keeping when still is switched on; a keep serves one frame only.
#[test]
fn a_frame_at_an_unchanged_clock_poses_every_figure() {
    let mut models = FigureModels::default();
    let m = model(&mut models, 1, 1);
    let specs = [spec(1, m, [30.0, 2.0, 40.0], 0.0), spec(2, m, [10.0, 2.0, 10.0], 0.0)];
    let mut track = FigureTrack::new(FigureConfig::default(), 256);
    track.push(100, &specs, 5.0);
    track.keep(Some(far_keep(1.0e-3, Vec::new())));
    assert!(posed(&track.frame(100.5, None, &models).0).is_empty(), "the fixture's keep leaves both out");
    track.keep(Some(far_keep(1.0e-3, Vec::new())));
    assert_eq!(posed(&track.frame(100.5, None, &models).0), [1, 2], "the same clock: everything posed");
    assert!(track.unposed().is_empty());
    // A keep serves the frame it was given to: the next frame, given none, poses everything.
    track.keep(Some(far_keep(1.0e-3, Vec::new())));
    assert!(posed(&track.frame(100.7, None, &models).0).is_empty());
    assert_eq!(posed(&track.frame(100.9, None, &models).0), [1, 2]);
    // Keeping when still: the same clock honours the keep.
    track.keep_when_still(true);
    track.keep(Some(far_keep(1.0e-3, Vec::new())));
    assert!(posed(&track.frame(100.9, None, &models).0).is_empty(), "keeping when still: the keep applies");
}

/// `[figures] pose_min_px`, `shadow_min_px` and `pose_threads` read from a file and round-trip
/// through serde; a file that leaves them out gets the defaults (whatever they are).
#[test]
fn the_figure_size_settings_round_trip_through_serde() {
    let d = FigureConfig::default();
    let back: FigureConfig = toml::from_str(&toml::to_string(&d).unwrap()).unwrap();
    assert_eq!(back, d, "the defaults round-trip");
    let empty: FigureConfig = toml::from_str("").unwrap();
    assert_eq!(empty, d, "left out: the defaults");
    let set = FigureConfig { pose_min_px: d.pose_min_px + 2.25, shadow_min_px: d.shadow_min_px + 0.5, pose_threads: d.pose_threads + 3, ..d.clone() };
    let text = toml::to_string(&set).unwrap();
    let read: FigureConfig = toml::from_str(&text).unwrap();
    assert_eq!((read.pose_min_px, read.shadow_min_px, read.pose_threads), (set.pose_min_px, set.shadow_min_px, set.pose_threads));
    let named: FigureConfig = toml::from_str(&format!("pose_min_px = {}\nshadow_min_px = {}\npose_threads = {}\n", set.pose_min_px, set.shadow_min_px, set.pose_threads)).unwrap();
    assert_eq!(named, set, "the three keys alone change only themselves");
    assert!(toml::from_str::<FigureConfig>("pose_min_pixels = 2.0").is_err(), "a misspelt key is refused");
}

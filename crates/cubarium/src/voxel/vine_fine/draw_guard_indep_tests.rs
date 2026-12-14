//! VINE-ASIDE (independent test pass), the guard: **a pick made with a guard is a superset for
//! every camera within it, and the fit refuses every camera outside it.** The law, from the
//! plan (FINE-ASIDE section 4): for any camera whose eye moved at most `travel` voxels and whose
//! frame turned at most `turn` radians from the camera a pick was made for, every copy an exact
//! pick for that camera draws is drawn by the guarded pick, with every side the exact pick
//! draws (a missing side is a hole once the camera has moved). Cameras are drawn at random
//! (seeded) through the whole ball and the whole turn, in 3D (eye moved in any direction, the
//! camera turned and tilted), half of them at the guard's edge; the guarded presenter is
//! incremental over a walk of planned cameras, as the lister's presenter is.
//!
//! The turn between two cameras that differ by `dy` of yaw and `dp` of pitch about one eye is
//! at most `|dy| + |dp|` (the angle of a product of rotations is at most the sum of theirs), so
//! a camera built so is inside the guard's turn by construction, independently of how the
//! code measures it.
use super::*;
use crate::voxel::vine_fine::live::empty_source;
use cubarium_gpu::wgpu_backend::render_core::{CoreCamera, Projection};
use cubarium_voxel::{Config, Topology};

const SIZE: (u32, u32) = (320, 180);

/// Seeded splitmix64: the same cameras every run; the seed is in every failure message.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniform in [0, 1).
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }

    fn sign(&mut self) -> f64 {
        if self.next() & 1 == 0 { -1.0 } else { 1.0 }
    }

    /// A direction uniform on the sphere.
    fn direction(&mut self) -> [f64; 3] {
        let z = 2.0 * self.unit() - 1.0;
        let a = std::f64::consts::TAU * self.unit();
        let r = (1.0 - z * z).sqrt();
        [r * a.cos(), r * a.sin(), z]
    }
}

/// A perspective view from `eye` looking along `yaw` and down `pitch` (degrees), with the
/// ground in reach to `haze` voxels (several laps of the torus).
fn eye_view(eye: [f64; 3], yaw: f64, pitch: f64, haze: f32) -> CoreView {
    let (y, p) = (yaw.to_radians(), pitch.to_radians());
    let f = [y.sin() * p.cos(), -p.sin(), y.cos() * p.cos()];
    let view = CoreCamera {
        focus: std::array::from_fn(|i| (eye[i] + f[i] * 30.) as f32),
        yaw_deg: yaw as f32,
        pitch_deg: pitch as f32,
        zoom: 30.,
        projection: Projection::Perspective { fov_y_deg: 60. },
        slice: None,
    }
    .view(SIZE);
    CoreView { haze_full: haze, ..view }
}

/// Level `l`'s mesh of a brick: quads of every side, grouped by side (so the sides a copy
/// draws matter).
fn mesh(l: u8) -> Faces {
    Arc::new((0..6u32).flat_map(|k| (0..k + 1).map(move |i| [i | k << 18 | u32::from(l) << 21, 0])).collect())
}

/// An `n x n` field of vine bricks on the ground of a torus `8 n` round, and every level of
/// each baked.
fn field(n: i32) -> (Arc<Source>, Vec<(Key, Faces)>) {
    let c = Config { width: (8 * n) as u32, height: 24, depth: (8 * n) as u32, topology: Topology::Torus, ..Default::default() };
    let mut source = empty_source(c);
    let mut meshes = Vec::new();
    for x in 0..n {
        for z in 0..n {
            // Two layers of bricks: the ground and, on every third, one above it.
            source.set_brick([x, 0, z], Some(1));
            for l in 0..3u8 {
                meshes.push((([x, 0, z], 1, l), mesh(l)));
            }
            if (x + 2 * z) % 3 == 0 {
                source.set_brick([x, 1, z], Some(1));
                for l in 0..3u8 {
                    meshes.push((([x, 1, z], 1, l), mesh(l)));
                }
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

/// The clip w (the view depth, voxels) of brick `b`'s centre: positive in front of the eye.
fn clip_w(view: &CoreView, b: Cell) -> f32 {
    let m = &view.view_proj;
    let c = b.map(|v| (v * 8 + 4) as f32);
    m[0][3] * c[0] + m[1][3] * c[1] + m[2][3] * c[2] + m[3][3]
}

/// Every copy drawn and the sides it draws.
fn drawn(p: &Presenter) -> FxHashMap<CopyId, u8> {
    p.outcomes.iter().filter_map(|(id, o)| o.drawn.as_ref().map(|d| (*id, d.copy().sides))).collect()
}

/// A camera part of the way to the guard's edge (or past it, above 1): its eye moved
/// `travel_part * travel` in a random direction, and turned by at most `turn_part * turn`: split
/// at random between yaw and pitch (`one_axis` false: the turn is then at most that, as the
/// angle of two rotations is at most the sum of theirs), or all of it about one axis (exactly
/// that turn: a yaw about the vertical, or a tilt about the camera's right).
fn moved(rng: &mut Rng, eye: [f64; 3], yaw: f64, pitch: f64, guard: Guard, travel_part: f64, turn_part: f64, one_axis: bool, haze: f32) -> CoreView {
    let d = rng.direction();
    let r = f64::from(guard.travel) * travel_part;
    let eye = std::array::from_fn(|i| eye[i] + d[i] * r);
    let turn = f64::from(guard.turn).to_degrees() * turn_part;
    let share = if one_axis { (rng.next() & 1) as f64 } else { rng.unit() };
    eye_view(eye, yaw + rng.sign() * turn * share, pitch + rng.sign() * turn * (1.0 - share), haze)
}

/// The law over a walk of `plans` planned cameras with `guard`, `per_plan` cameras inside the
/// guard each (half at its edge). Returns the cameras checked, the copies the guard added, and
/// every copy an exact pick drew that the guarded pick did not (with its sides), and whether the
/// guarded pick judged that copy seen at all (it then chose its level).
fn superset_walk(seed: u64, guard: Guard, plans: usize, per_plan: usize) -> (usize, usize, Vec<(bool, String)>) {
    let (source, meshes) = field(10);
    let look = LodLook { target_px: 0.01, ..Default::default() };
    let limits = Some((1 << 22, 1 << 30));
    let haze = 110.;
    let mut rng = Rng(seed);
    let mut g = Presenter::default();
    g.set_guard(guard);
    let (mut eye, mut yaw, mut pitch) = ([40.0, 22.0, 40.0], 360.0 * rng.unit(), 25.0 + 20.0 * rng.unit());
    let (mut checked, mut extra, mut missing) = (0, 0, Vec::new());
    for plan in 0..plans {
        // The walk: steps well past the guard, so the incremental margins are exercised.
        let step = rng.direction();
        eye = std::array::from_fn(|i| if i == 1 { (eye[1] + step[1]).clamp(16.0, 30.0) } else { eye[i] + 3.0 * step[i] });
        yaw += 15.0 * (2.0 * rng.unit() - 1.0);
        pitch = (pitch + 6.0 * (2.0 * rng.unit() - 1.0)).clamp(20.0, 60.0);
        let planned = eye_view(eye, yaw, pitch, haze);
        let now = plan as f64 * 0.05;
        stock(&mut g, &meshes);
        g.frame(Some(&source), &planned, SIZE, look, now, limits, |_, _| (true, 0));
        let picked = drawn(&g);
        for k in 0..per_plan {
            // Just inside the edge for half, anywhere inside for the rest.
            let (tp, rp) = if k % 2 == 0 { (0.97, 0.97) } else { (0.97 * rng.unit().cbrt(), 0.97 * rng.unit()) };
            let view = moved(&mut rng, eye, yaw, pitch, guard, tp, rp, k % 4 == 0, haze);
            assert!(guard_holds(&planned, &view, SIZE, guard),
                "seed {seed} plan {plan} camera {k}: a camera inside the guard {guard:?} is refused by the fit");
            let mut e = Presenter::default();
            stock(&mut e, &meshes);
            e.frame(Some(&source), &view, SIZE, look, now, limits, |_, _| (true, 0));
            let exact = drawn(&e);
            for (id, sides) in &exact {
                let got = picked.get(id).copied();
                if !got.is_some_and(|s| s & sides == *sides) {
                    missing.push((g.book.contains_key(id), format!(
                        "seed {seed} plan {plan} camera {k} (guard {guard:?}): copy {id:?} drawn with sides {sides:#08b} by the exact pick, \
                         the guarded pick has {got:?} (its level there {:?}; the brick centre's clip w for the planned camera {:.2}, \
                         for this one {:.2}; planned eye {:?}, this eye {:?})",
                        g.book.get(id).map(LodState::level), clip_w(&planned, id.0), clip_w(&view, id.0), planned.eye, view.eye)));
                }
            }
            extra += picked.len().saturating_sub(exact.len());
            checked += 1;
        }
        // Outside the guard, by travel alone and by a turn about one axis alone: refused.
        for (tp, rp, what) in [(1.3, 0.0, "travel"), (0.0, 1.3, "turn")] {
            let view = moved(&mut rng, eye, yaw, pitch, guard, tp, rp, true, haze);
            assert!(!guard_holds(&planned, &view, SIZE, guard),
                "seed {seed} plan {plan}: a camera 1.3 times the guard's {what} away is not refused ({guard:?})");
        }
    }
    (checked, extra, missing)
}

#[test]
fn a_guarded_pick_is_a_superset_for_every_camera_inside_the_guard() {
    let mut failures = Vec::new();
    for (seed, guard) in [
        (0x5EED_0001, Guard { travel: 4.0, turn: 3f32.to_radians() }),
        // Travel dominant, and turn dominant.
        (0x5EED_0002, Guard { travel: 8.0, turn: 0.5f32.to_radians() }),
        (0x5EED_0003, Guard { travel: 1.0, turn: 10f32.to_radians() }),
    ] {
        let (checked, extra, missing) = superset_walk(seed, guard, 30, 8);
        assert_eq!(checked, 240, "seed {seed}");
        assert!(extra > 0, "seed {seed}: the guard draws copies just out of view ({extra})");
        if !missing.is_empty() {
            let judged_seen = missing.iter().filter(|m| m.0).count();
            failures.push(format!("seed {seed:#x}, guard {guard:?}: {} copies missing over {checked} cameras ({judged_seen} of them \
                judged seen by the guarded pick, at a level that draws nothing); the first: {}", missing.len(), missing[0].1));
        }
    }
    assert!(failures.is_empty(), "the guarded pick is not a superset:\n{}", failures.join("\n"));
}

/// A pick asked again with another guard is made for that guard: the presenter told a larger
/// guard than its last pick's draws the larger superset at once (a settled pick made with a
/// smaller guard is not kept). The same law, with the guard changing along the walk.
#[test]
fn a_changing_guard_keeps_the_superset_at_every_pick() {
    let (source, meshes) = field(10);
    let look = LodLook { target_px: 0.01, ..Default::default() };
    let limits = Some((1 << 22, 1 << 30));
    let haze = 110.;
    let seed = 0x5EED_0004;
    let mut rng = Rng(seed);
    let guards = [Guard::default(), Guard { travel: 2.0, turn: 1f32.to_radians() }, Guard { travel: 8.0, turn: 6f32.to_radians() }];
    let mut g = Presenter::default();
    let (eye, yaw, pitch) = ([40.0, 22.0, 40.0], 30.0, 35.0);
    let planned = eye_view(eye, yaw, pitch, haze);
    for (i, &guard) in guards.iter().chain(guards.iter().rev()).enumerate() {
        // The same camera each pick (a still camera whose guard changes): only the guard moves.
        g.set_guard(guard);
        stock(&mut g, &meshes);
        g.frame(Some(&source), &planned, SIZE, look, i as f64, limits, |_, _| (true, 0));
        g.frame(Some(&source), &planned, SIZE, look, i as f64 + 1.0, limits, |_, _| (true, 0));
        let picked = drawn(&g);
        if guard.is_zero() {
            let mut e = Presenter::default();
            stock(&mut e, &meshes);
            e.frame(Some(&source), &planned, SIZE, look, 0., limits, |_, _| (true, 0));
            assert_eq!(picked.len(), drawn(&e).len(), "pick {i}: a zero guard draws exactly its camera's copies");
            continue;
        }
        for k in 0..16 {
            let view = moved(&mut rng, eye, yaw, pitch, guard, 0.97, 0.97, k % 2 == 0, haze);
            let mut e = Presenter::default();
            stock(&mut e, &meshes);
            e.frame(Some(&source), &view, SIZE, look, 0., limits, |_, _| (true, 0));
            for (id, sides) in drawn(&e) {
                let got = picked.get(&id).copied();
                assert!(got.is_some_and(|s| s & sides == sides),
                    "seed {seed} pick {i} camera {k} (guard {guard:?}): copy {id:?} sides {sides:#08b} missing, guarded pick has {got:?}");
            }
        }
    }
}

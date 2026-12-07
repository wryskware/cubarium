//! PERCH-FOLDED-TESTS (independent pass): a landed bellwing is folded by default
//! (BELLWING-PERCH, `render.fine.bellwing_perch = "folded"`, the owner's pick 2026-12-07),
//! checked against the package's requirements through public interfaces only: the app config's
//! reader (`VoxelConfig`), `load_rigs`, `bellwing_perch`, and the pose driver's `with_clips`,
//! `set_perch`, `step_states`, `rows` and `act`.
//!
//! Geometry is read from the bellwing's own rig (`art/gen/runs/bellwing-rig-2026-12-06-perch`,
//! not in git; the tests that need it are ignored by default and run with `--run-ignored all`):
//! bones found by name (`bell`, `vane_*`, `siphon`, `coil_*`), every vertex skinned by all
//! four of its weights, in world voxels from the rig's origin (the body's anchor: what it is
//! perched on is y = 0). A fine voxel is `1 / per_world` world voxels.
//!
//! No expectation is copied from the driver's output. The oracles are the requirement's own
//! relations: nearer the axis than hovering, at the surface, no wider than hovering, the
//! fold's time equal to the setting's, a cut-short landing reversed along the path it came,
//! one body's fold the other's shifted by the time between their landings, the same rows
//! under every setting where the setting must change nothing.

use std::path::PathBuf;

use cubarium_gpu::fine_pose::{Act, PoseDriver, PoseLook, Seen, States};
use cubarium_gpu::frig::Rows;

use super::super::{BellwingPerch, FineConfig, FineRig, VoxelConfig};
use super::LoadedRig;

const FRAME: f64 = 1.0 / 60.0;
/// The world voxel the rigs load at (the shipped worlds' 125 mm).
const VOXEL_M: f64 = 0.125;

/// A look whose cross-fades end within one frame, so what is drawn after the first frame of
/// a change is the landing clip's own path (the fold's timing and path read plainly).
const SNAP: PoseLook = PoseLook { fade_s: 0.5 * FRAME, walk_min_bl_s: 0.05, speed_smooth_s: 0.25 };

fn rig_root() -> PathBuf {
    std::env::var_os("CUBARIUM_RIG_ROOT").map_or_else(|| std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."), PathBuf::from)
}

/// The app's config as read from a file that writes nothing of the bellwing: the fine pass on.
fn unwritten() -> FineConfig {
    let cfg: VoxelConfig = toml::from_str("[render.fine]\nenabled = true\n").expect("the config reads");
    cfg.render.fine
}

/// `config` with only `keep`'s rig entries, their folders under the rig root.
fn rooted(config: &FineConfig, keep: &dyn Fn(&str) -> bool) -> FineConfig {
    let root = rig_root();
    let mut c = config.clone();
    c.enabled = true;
    c.rigs = c.rigs.into_iter().filter(|(k, _)| keep(k)).map(|(k, e)| {
        let dir = root.join(&e.dir);
        (k, FineRig { dir, ..e })
    }).collect();
    c
}

/// The bellwing's rig as `config` loads it.
fn bellwing(config: &FineConfig) -> LoadedRig {
    let (name, l) = super::load_rigs(&rooted(config, &|k| k == "bellwing"), VOXEL_M).pop().expect("the bellwing's entry");
    assert_eq!(name, "bellwing");
    l.unwrap_or_else(|e| panic!("the bellwing's rig loads: {e:#}"))
}

fn driver(l: &LoadedRig) -> PoseDriver {
    PoseDriver::with_clips(&l.rig, VOXEL_M as f32, [None, None], &l.clips)
}

/// `d` set to what `perch` (with fold time `fold_s`) names, as the live setting does.
fn set(d: &mut PoseDriver, perch: BellwingPerch, fold_s: f64) {
    let c = FineConfig { bellwing_perch: perch, bellwing_perch_fold_s: fold_s, ..FineConfig::default() };
    d.set_perch(super::bellwing_perch(&c).as_ref()).unwrap_or_else(|e| panic!("{}: {e}", perch.name()));
}

/// One frame at frame `f`: `bodies` (id, in the air), each holding still at its own place;
/// those in `eating` sip, those in `asleep` sleep.
fn step_with(d: &mut PoseDriver, f: u32, bodies: &[(u64, bool)], eating: &[u64], asleep: &[u64], look: &PoseLook) {
    let seen: Vec<Seen> = bodies.iter().map(|&(id, _)| Seen { id, pos: [8.0 + 6.0 * id as f32, 4.0], eating: eating.contains(&id) }).collect();
    let states = States {
        flying: bodies.iter().filter(|b| b.1).map(|b| b.0).collect(),
        asleep: asleep.iter().copied().collect(),
        ..States::default()
    };
    d.step_states(f64::from(f) * FRAME, &seen, &states, look);
}

fn step(d: &mut PoseDriver, f: u32, bodies: &[(u64, bool)], look: &PoseLook) {
    step_with(d, f, bodies, &[], &[], look);
}

fn rows(d: &PoseDriver, id: u64, look: &PoseLook) -> Vec<Rows> {
    d.rows(id, look).unwrap_or_else(|| panic!("body {id} is posed"))
}

fn gap(a: &[Rows], b: &[Rows]) -> f32 {
    a.iter().zip(b).flat_map(|(x, y)| (0..3).flat_map(move |r| (0..4).map(move |c| (x[r][c] - y[r][c]).abs()))).fold(0.0, f32::max)
}

fn bone(l: &LoadedRig, name: &str) -> usize {
    l.rig.bones.iter().position(|b| b.name == name).unwrap_or_else(|| panic!("the rig has a bone {name:?}"))
}

/// Every vertex of the rig's first mesh posed by `rows` (all four weights), world voxels.
fn skin(l: &LoadedRig, rows: &[Rows]) -> Vec<[f32; 3]> {
    let m = &l.rig.meshes[0];
    let u = VOXEL_M as f32;
    m.positions.iter().zip(&m.joints).zip(&m.weights).map(|((p, j), w)| {
        let p = p.map(|x| x / u);
        let mut out = [0.0f32; 3];
        for i in 0..4 {
            if w[i] == 0 {
                continue;
            }
            let (r, s) = (&rows[usize::from(j[i])], f32::from(w[i]) / 255.0);
            for k in 0..3 {
                out[k] += s * (r[k][0] * p[0] + r[k][1] * p[1] + r[k][2] * p[2] + r[k][3]);
            }
        }
        out
    }).collect()
}

/// Each vertex's heaviest bone and whether that bone alone moves it.
fn owners(l: &LoadedRig) -> Vec<(usize, bool)> {
    let m = &l.rig.meshes[0];
    m.joints.iter().zip(&m.weights).map(|(j, w)| {
        let i = (0..4).max_by_key(|&i| w[i]).unwrap();
        (usize::from(j[i]), w[i] == 255)
    }).collect()
}

/// `p` in the bell's own frame under `rows` (its axis is the rig's y axis through the origin,
/// as the rig is built: the bell bone runs along x = z = 0): (distance from the axis, height).
fn in_bell(rows: &[Rows], bell: usize, p: [f32; 3]) -> (f32, f32) {
    let r = &rows[bell];
    let m = [[r[0][0], r[0][1], r[0][2]], [r[1][0], r[1][1], r[1][2]], [r[2][0], r[2][1], r[2][2]]];
    let d = [p[0] - r[0][3], p[1] - r[1][3], p[2] - r[2][3]];
    // Solve m q = d (Cramer's rule): no assumption that the bell's rows are a pure rotation.
    let det = |a: [[f32; 3]; 3]| a[0][0] * (a[1][1] * a[2][2] - a[1][2] * a[2][1]) - a[0][1] * (a[1][0] * a[2][2] - a[1][2] * a[2][0]) + a[0][2] * (a[1][0] * a[2][1] - a[1][1] * a[2][0]);
    let whole = det(m);
    let q: [f32; 3] = std::array::from_fn(|c| {
        let mut a = m;
        for k in 0..3 {
            a[k][c] = d[k];
        }
        det(a) / whole
    });
    (q[0].hypot(q[2]), q[1])
}

/// A fine voxel of the bellwing's entry, world voxels.
fn fine_of(_: &LoadedRig) -> f32 {
    1.0 / FineRig::bellwing().per_world as f32
}

/// Requirement 1 and 2: with nothing written in the config, a bellwing that has landed
/// (perched, or asleep there) is drawn folded and sits on what it is perched on. Against the
/// hover pose of the same rig (the setting's `hover`):
/// - every vane's outer end (its vertex furthest from the bell's axis while hovering, moved by
///   that vane alone) is at least a fine voxel nearer the axis;
/// - no part of a vane that is outside the bell while hovering is inside the bell's outer
///   surface (by more than a fine voxel) when folded: a vane does not pass through the bell;
/// - the siphon is drawn up (its lowest point no lower than the bell's, where hovering it
///   hangs below);
/// - the lowest drawn point of the whole body (every vertex, blended ones too) is at the
///   surface (within a fine voxel of y = 0) and the bell's lowest point is too, where hovering
///   the bell stands the siphon's length up;
/// - an asleep body is drawn as the perched one is.
#[test]
#[ignore = "needs the bellwing's rig folder (art/gen/runs, not in git)"]
fn with_no_setting_written_a_landed_bellwing_folds_its_vanes_along_the_bell_and_sits_on_its_perch() {
    let fine_cfg = unwritten();
    assert_eq!(fine_cfg.bellwing_perch, BellwingPerch::Folded, "nothing written reads as folded");
    let l = bellwing(&fine_cfg);
    assert!(l.clips.perch.is_some(), "the default loads a landing: {:?}", l.clips.perch);
    let look = PoseLook { fade_s: fine_cfg.clip_fade_s, walk_min_bl_s: fine_cfg.walk_min_bl_s, speed_smooth_s: fine_cfg.speed_smooth_s };
    let (mut fold, mut hover) = (driver(&l), driver(&l));
    hover.set_perch(None).unwrap();
    // Fly a while, then land and stay landed well past the fold and the fades.
    let settle = ((fine_cfg.bellwing_perch_fold_s + fine_cfg.clip_fade_s) / FRAME).ceil() as u32 + 30;
    for f in 1..=30 + settle {
        let air = f <= 30;
        for d in [&mut fold, &mut hover] {
            step_with(d, f, &[(1, air), (2, air)], &[], if air { &[] } else { &[2] }, &look);
        }
    }
    let (rf, rh) = (rows(&fold, 1, &look), rows(&hover, 1, &look));
    assert!(gap(&rows(&fold, 2, &look), &rf) < 1e-5, "an asleep bellwing is drawn as a perched one");
    let (pf, ph) = (skin(&l, &rf), skin(&l, &rh));
    let own = owners(&l);
    let fine = fine_of(&l);
    let bell = bone(&l, "bell");
    let vanes: Vec<usize> = l.rig.bones.iter().enumerate().filter(|(_, b)| b.name.starts_with("vane")).map(|(k, _)| k).collect();
    assert_eq!(vanes.len(), 4, "four vanes");
    let siphon: Vec<usize> = l.rig.bones.iter().enumerate().filter(|(_, b)| b.name == "siphon" || b.name.starts_with("coil")).map(|(k, _)| k).collect();
    // The vanes' outer ends.
    for &v in &vanes {
        let (tip, hr) = (0..pf.len())
            .filter(|&i| own[i] == (v, true))
            .map(|i| (i, in_bell(&rh, bell, ph[i]).0))
            .fold((usize::MAX, f32::NEG_INFINITY), |a, b| if b.1 > a.1 { b } else { a });
        assert!(tip != usize::MAX, "vane {} moves vertices of its own", l.rig.bones[v].name);
        let fr = in_bell(&rf, bell, pf[tip]).0;
        assert!(fr < hr - fine, "{}: its outer end {fr:.3} voxels from the bell's axis folded, {hr:.3} hovering", l.rig.bones[v].name);
    }
    // The bell's outer surface by height band (a fine voxel tall), in the bell's own frame.
    let band = |h: f32| (h / fine).floor() as i32;
    let mut outer: std::collections::HashMap<i32, f32> = Default::default();
    for i in (0..pf.len()).filter(|&i| own[i] == (bell, true)) {
        let (r, h) = in_bell(&rf, bell, pf[i]);
        let e = outer.entry(band(h)).or_insert(0.0);
        *e = e.max(r);
    }
    let inside = |rows: &[Rows], p: [f32; 3]| {
        let (r, h) = in_bell(rows, bell, p);
        outer.get(&band(h)).is_some_and(|&o| r < o - fine)
    };
    // Each vane's hinge: the middle of its vertices shared with the bell (weighted to both),
    // rest pose; its length: its furthest vertex from there. A vane turning about a hinge on
    // the bell's surface sweeps its root's own thickness into that surface whatever it does,
    // so the root tenth of its length is not asked; the rest of it must stay out of the bell.
    let m = &l.rig.meshes[0];
    let rest: Vec<[f32; 3]> = m.positions.iter().map(|p| p.map(|x| x / VOXEL_M as f32)).collect();
    let dist = |a: [f32; 3], b: [f32; 3]| ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt();
    let roots: Vec<(usize, [f32; 3], f32)> = vanes.iter().map(|&v| {
        let shared: Vec<usize> = (0..rest.len())
            .filter(|&i| (0..4).any(|k| usize::from(m.joints[i][k]) == v && m.weights[i][k] > 0) && (0..4).any(|k| usize::from(m.joints[i][k]) == bell && m.weights[i][k] > 0))
            .collect();
        assert!(!shared.is_empty(), "{} shares vertices with the bell", l.rig.bones[v].name);
        let hinge: [f32; 3] = std::array::from_fn(|k| shared.iter().map(|&i| rest[i][k]).sum::<f32>() / shared.len() as f32);
        let len = (0..rest.len()).filter(|&i| own[i].0 == v).map(|i| dist(rest[i], hinge)).fold(0.0, f32::max);
        (v, hinge, len)
    }).collect();
    let in_root = |i: usize| roots.iter().any(|&(v, hinge, len)| own[i].0 == v && dist(rest[i], hinge) < 0.1 * len);
    let mut through = Vec::new();
    let mut root_dips = (0, 0.0f32);
    for i in (0..pf.len()).filter(|&i| vanes.contains(&own[i].0)) {
        // A vane's root may be set into the bell by the rig itself: only what is outside the
        // bell while hovering is asked to stay outside folded.
        if !inside(&rh, ph[i]) && inside(&rf, pf[i]) {
            let (r, h) = in_bell(&rf, bell, pf[i]);
            if in_root(i) {
                root_dips = (root_dips.0 + 1, root_dips.1.max(outer[&band(h)] - r));
            } else {
                through.push((l.rig.bones[own[i].0].name.clone(), (r, h)));
            }
        }
    }
    eprintln!("vane roots dipping into the bell folded: {} vertices, at most {:.2} fine voxels deep", root_dips.0, root_dips.1 / fine);
    let checked = (0..pf.len()).filter(|&i| vanes.contains(&own[i].0) && !inside(&rh, ph[i]) && !in_root(i)).count();
    assert!(checked > 100, "the vanes have vertices outside the bell: {checked}");
    assert!(through.is_empty(), "{} of {checked} vane vertices are inside the bell folded (name, (from the axis, height)): {:?}", through.len(), &through[..through.len().min(8)]);
    // Heights.
    let low = |p: &[[f32; 3]], of: &dyn Fn(usize) -> bool| (0..p.len()).filter(|&i| of(own[i].0)).map(|i| p[i][1]).fold(f32::INFINITY, f32::min);
    let (whole_f, bell_f, siphon_f) = (low(&pf, &|_| true), low(&pf, &|b| b == bell), low(&pf, &|b| siphon.contains(&b)));
    let (whole_h, bell_h, siphon_h) = (low(&ph, &|_| true), low(&ph, &|b| b == bell), low(&ph, &|b| siphon.contains(&b)));
    eprintln!("lowest (world voxels): folded whole {whole_f:.4} bell {bell_f:.4} siphon {siphon_f:.4}; hovering whole {whole_h:.4} bell {bell_h:.4} siphon {siphon_h:.4}; a fine voxel {fine:.4}");
    assert!(siphon_h < bell_h - fine, "hovering, the siphon hangs below the bell ({siphon_h} under {bell_h})");
    assert!(siphon_f >= bell_f - fine, "folded, the siphon is drawn up: its lowest {siphon_f} under the bell's {bell_f}");
    assert!(whole_f.abs() <= fine, "folded, the lowest drawn point {whole_f} voxels from the surface");
    assert!(bell_f.abs() <= fine, "folded, the bell's lowest point {bell_f} voxels from the surface (hovering {bell_h})");
}

/// Requirement 6: a bellwing on a wall (the sim's `VineFace`) is posed as one perched on the
/// ground: nothing tells the driver about a wall (only a roof, `hanging`, is passed). So what
/// the pose does there is: the bell upright (its own up within 5 degrees of the world's), its
/// lowest point at the anchor (the body's own height, within a fine voxel), and no part of the
/// folded body reaching further out on any side (+x, -x, +z, -z) than the hovering body does,
/// by more than a fine voxel: the sim holds the hovering body clear of the wall, so the folded
/// one cannot sink into it.
#[test]
#[ignore = "needs the bellwing's rig folder (art/gen/runs, not in git)"]
fn on_a_wall_the_folded_bell_stays_upright_at_its_anchor_and_reaches_no_further_out_than_hovering() {
    let l = bellwing(&unwritten());
    let (mut fold, mut hover) = (driver(&l), driver(&l));
    hover.set_perch(None).unwrap();
    // Seen first at rest: landed already.
    for d in [&mut fold, &mut hover] {
        step(d, 1, &[(1, false)], &SNAP);
        step(d, 2, &[(1, false)], &SNAP);
    }
    let (rf, rh) = (rows(&fold, 1, &SNAP), rows(&hover, 1, &SNAP));
    let bell = bone(&l, "bell");
    let up = [rf[bell][0][1], rf[bell][1][1], rf[bell][2][1]];
    let cos = up[1] / (up[0] * up[0] + up[1] * up[1] + up[2] * up[2]).sqrt();
    assert!(cos >= 5f32.to_radians().cos(), "the folded bell leans {:.1} degrees", cos.clamp(-1.0, 1.0).acos().to_degrees());
    let (pf, ph) = (skin(&l, &rf), skin(&l, &rh));
    let fine = fine_of(&l);
    for (axis, sign, side) in [(0, 1.0f32, "+x"), (0, -1.0, "-x"), (2, 1.0, "+z"), (2, -1.0, "-z")] {
        let reach = |p: &[[f32; 3]]| p.iter().map(|q| sign * q[axis]).fold(f32::NEG_INFINITY, f32::max);
        let (f, h) = (reach(&pf), reach(&ph));
        assert!(f <= h + fine, "{side}: folded reaches {f:.3} voxels out, hovering {h:.3}");
    }
    let own = owners(&l);
    let bell_low = (0..pf.len()).filter(|&i| own[i].0 == bell).map(|i| pf[i][1]).fold(f32::INFINITY, f32::min);
    assert!(bell_low.abs() <= fine, "the bell's lowest point {bell_low} voxels from the anchor");
}

/// Requirement 3: the fold takes `bellwing_perch_fold_s` each way, and a landing cut short
/// unfolds back along the path it came, from where it was. With the fades ending inside a
/// frame (`SNAP`), for fold times of 0.25 s and 0.5 s (15 and 30 frames):
/// - landed, the pose stops changing (reaches the pose it then holds) the fold time after the
///   landing, within two frames;
/// - taking off from landed, the body is not back in the air (its act stays rest, never the
///   beat) for the fold time, within two frames;
/// - landing for half the fold time and taking off: every unfolding frame shows a pose the
///   folding frames showed, the first one within a folding frame's step of the last folded
///   one (no snap at the turn), and the unfold takes as long as the fold had run (two frames).
#[test]
#[ignore = "needs the bellwing's rig folder (art/gen/runs, not in git)"]
fn the_fold_takes_the_fold_time_each_way_and_a_short_landing_unfolds_along_its_own_path() {
    let l = bellwing(&unwritten());
    for fold_s in [0.25, 0.5] {
        let n = (fold_s / FRAME).round() as i64;
        let mut d = driver(&l);
        set(&mut d, BellwingPerch::Folded, fold_s);
        let mut f = 0;
        let mut go = |d: &mut PoseDriver, frames: u32, air: bool| -> Vec<(Vec<Rows>, Act)> {
            (0..frames).map(|_| {
                f += 1;
                step(d, f, &[(1, air)], &SNAP);
                (rows(d, 1, &SNAP), d.act(1).unwrap().0)
            }).collect()
        };
        go(&mut d, 20, true);
        let landed = go(&mut d, 3 * n as u32, false);
        let last = &landed.last().unwrap().0;
        let still = landed.iter().position(|(r, _)| gap(r, last) < 1e-5).unwrap() as i64 + 1;
        assert!((still - n).abs() <= 2, "fold {fold_s} s: landed after {still} frames, want {n}");
        let up = go(&mut d, 3 * n as u32, true);
        let unfolded = up.iter().position(|(_, a)| *a != Act::Rest).expect("it flies again") as i64;
        assert!((unfolded - n).abs() <= 2, "fold {fold_s} s: in the air after {unfolded} frames, want {n}");
        // Cut short at half the fold.
        go(&mut d, 20, true);
        let k = n / 2;
        let down = go(&mut d, k as u32, false);
        let path: Vec<&Vec<Rows>> = down[1..].iter().map(|(r, _)| r).collect();
        let fold_step = path.windows(2).map(|w| gap(w[0], w[1])).fold(0.0, f32::max);
        let back = go(&mut d, 3 * n as u32, true);
        let turn = back.iter().position(|(_, a)| *a != Act::Rest).expect("it flies again") as i64;
        assert!((turn - k).abs() <= 2, "fold {fold_s} s: cut short after {k} frames, in the air after {turn}");
        // The last unfolding frame is at the fold's first step, which the fold drew as the
        // cross-fade's start (the beat): it has no folding frame to match.
        for (j, (r, _)) in back[..(turn as usize).saturating_sub(1)].iter().enumerate() {
            let near = path.iter().map(|p| gap(p, r)).fold(f32::INFINITY, f32::min);
            assert!(near < 1e-4, "fold {fold_s} s: unfolding frame {j} is {near} off the folding path");
        }
        if turn > 0 {
            let jump = gap(&back[0].0, path.last().unwrap());
            assert!(jump <= fold_step * 1.01 + 1e-6, "fold {fold_s} s: the turn moved {jump}, a folding frame {fold_step}");
        }
    }
}

/// Requirement 5: each bellwing folds on its own clock. Two bodies land 8 frames apart (fold
/// 0.5 s, 30 frames; fades inside a frame): while both are folding, the second's pose at any
/// frame is the first's 8 frames earlier, and the two differ at the same instant. A clock that
/// does not move (frames repeated at the same time) moves nothing.
#[test]
#[ignore = "needs the bellwing's rig folder (art/gen/runs, not in git)"]
fn each_bellwing_folds_on_its_own_clock_and_a_held_clock_holds_the_pose() {
    let l = bellwing(&unwritten());
    let mut d = driver(&l);
    set(&mut d, BellwingPerch::Folded, 0.5);
    let (land_a, lag, n) = (20u32, 8u32, 30u32);
    let mut hist: Vec<(Vec<Rows>, Vec<Rows>)> = Vec::new();
    for f in 1..=land_a + n {
        step(&mut d, f, &[(1, f < land_a), (2, f < land_a + lag)], &SNAP);
        hist.push((rows(&d, 1, &SNAP), rows(&d, 2, &SNAP)));
    }
    let at = |f: u32| &hist[(f - 1) as usize];
    // Both folding: from the second's second landed frame to the first's last folding one.
    let mut compared = 0;
    for f in land_a + lag + 1..land_a + n - 2 {
        let (a_now, b_now) = at(f);
        let a_then = &at(f - lag).0;
        assert!(gap(b_now, a_then) < 1e-5, "frame {f}: the second is {} off the first's pose {lag} frames earlier", gap(b_now, a_then));
        assert!(gap(a_now, b_now) > 1e-3, "frame {f}: both at the same point of the fold");
        compared += 1;
    }
    assert!(compared >= 10, "{compared} frames compared");
    // Held: the same instant stepped again and again, mid-fold for the second.
    let f = land_a + lag + 6;
    let mut d = driver(&l);
    set(&mut d, BellwingPerch::Folded, 0.5);
    for g in 1..=f {
        step(&mut d, g, &[(1, g < land_a), (2, g < land_a + lag)], &SNAP);
    }
    let held = (rows(&d, 1, &SNAP), rows(&d, 2, &SNAP));
    for _ in 0..30 {
        step(&mut d, f, &[(1, false), (2, false)], &SNAP);
    }
    assert!(gap(&rows(&d, 2, &SNAP), &held.1) == 0.0 && gap(&rows(&d, 1, &SNAP), &held.0) == 0.0, "a held clock moved a pose");
}

/// Requirement 4: flying and sipping are the same under hover, folded and idle: a body in the
/// air, one sipping in the air, one sipping from the moment it is seen (not flying), and one
/// that flies and then starts sipping, frame for frame, have the same rows under all three.
#[test]
#[ignore = "needs the bellwing's rig folder (art/gen/runs, not in git)"]
fn flying_and_sipping_bellwings_pose_the_same_under_every_landed_look() {
    let l = bellwing(&unwritten());
    let mut runs = Vec::new();
    for perch in BellwingPerch::ALL {
        let mut d = driver(&l);
        set(&mut d, perch, 0.35);
        let look = PoseLook { fade_s: 0.3, walk_min_bl_s: 0.05, speed_smooth_s: 0.25 };
        let mut frames = Vec::new();
        for f in 1..=120u32 {
            let eating: &[u64] = if f > 50 { &[2, 3, 4] } else { &[2, 3] };
            step_with(&mut d, f, &[(1, true), (2, true), (3, false), (4, true)], eating, &[], &look);
            frames.push([1, 2, 3, 4].map(|id| rows(&d, id, &look)));
        }
        runs.push((perch, frames));
    }
    let base = &runs[0].1;
    assert!(gap(&base[10][0], &base[22][0]) > 0.01, "the beat moves");
    for (perch, frames) in &runs[1..] {
        for (f, (got, want)) in frames.iter().zip(base).enumerate() {
            for k in 0..4 {
                assert!(got[k] == want[k], "{}: body {} at frame {} differs from hover by {}", perch.name(), k + 1, f + 1, gap(&got[k], &want[k]));
            }
        }
    }
}

/// Requirement 7: switching the setting while a bellwing is landed changes its pose from the
/// next frame on, and back, without reloading anything: folded, then hover (the hover pose
/// of a driver that never had a landing), then idle (neither of those), then folded again
/// (the folded pose it had). A flying body keeps flying through every switch.
#[test]
#[ignore = "needs the bellwing's rig folder (art/gen/runs, not in git)"]
fn switching_the_setting_reposes_landed_bellwings_and_back() {
    let l = bellwing(&unwritten());
    let mut d = driver(&l);
    let mut hover = driver(&l);
    hover.set_perch(None).unwrap();
    let bodies = [(1, false), (2, true)];
    let mut f = 0;
    let mut settle = |d: &mut PoseDriver| {
        for _ in 0..3 {
            f += 1;
            step(d, f, &bodies, &SNAP);
        }
        (rows(d, 1, &SNAP), d.act(2).unwrap().0)
    };
    let (folded, a) = settle(&mut d);
    assert_eq!(a, Act::Walk, "the flyer beats");
    let (want_hover, _) = settle(&mut hover);
    assert!(gap(&folded, &want_hover) > 0.05, "folded and hovering differ");
    set(&mut d, BellwingPerch::Hover, 0.35);
    let (got, a) = settle(&mut d);
    assert!(gap(&got, &want_hover) < 1e-6 && a == Act::Walk, "switched to hover: {} off the hover pose", gap(&got, &want_hover));
    set(&mut d, BellwingPerch::Idle, 0.35);
    let (idle, a) = settle(&mut d);
    assert!(gap(&idle, &folded) > 0.01 && gap(&idle, &want_hover) > 0.01 && a == Act::Walk, "switched to idle: {} off folded, {} off hover", gap(&idle, &folded), gap(&idle, &want_hover));
    set(&mut d, BellwingPerch::Folded, 0.35);
    let (back, a) = settle(&mut d);
    assert!(gap(&back, &folded) < 1e-5 && a == Act::Walk, "switched back to folded: {} off the folded pose", gap(&back, &folded));
}

/// Requirement 7: a bellwing rig built before the landed looks (a FRIG1 folder with no `perch`,
/// `settle` or `idle` clip) is refused under `folded` (the default, nothing written) and
/// `idle`, by an error that names the setting `render.fine.bellwing_perch`; under `hover` it
/// loads.
#[test]
fn an_old_bellwing_rig_is_refused_by_the_settings_name() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/perch-folded-old-rig-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    cubarium_gpu::frig::write(&dir, &cubarium_gpu::frig::bending_cylinder(0.06, 0.25, 0.06, 1.2, 12, 0.05)).unwrap();
    let entry = FineRig { dir: dir.clone(), per_world: 4, levels: 2, ..FineRig::default() };
    let with = |perch: Option<BellwingPerch>| {
        let mut c = unwritten();
        if let Some(p) = perch {
            c.bellwing_perch = p;
        }
        c.rigs = std::collections::BTreeMap::from([("bellwing".to_string(), entry.clone())]);
        super::load_rigs(&c, VOXEL_M).pop().unwrap().1
    };
    let results = [(None, with(None)), (Some(BellwingPerch::Idle), with(Some(BellwingPerch::Idle))), (Some(BellwingPerch::Hover), with(Some(BellwingPerch::Hover)))];
    let _ = std::fs::remove_dir_all(&dir);
    for (perch, got) in results {
        match (perch, got) {
            (Some(BellwingPerch::Hover), got) => assert!(got.is_ok(), "hover loads an old rig: {:?}", got.err()),
            (perch, Ok(_)) => panic!("{perch:?}: an old rig was loaded"),
            (perch, Err(e)) => assert!(format!("{e:#}").contains("render.fine.bellwing_perch"), "{perch:?}: the error does not name the setting: {e:#}"),
        }
    }
}

/// Requirement 9: the setting touches the bellwing alone. Every other shipped rig loads with
/// the same clips (no landing) under the default (folded), hover and idle, so its landed,
/// resting and asleep poses are the same whatever the setting.
#[test]
#[ignore = "needs the shipped rig folders (art/gen/runs, not in git)"]
fn other_animals_load_the_same_under_every_landed_look() {
    let others = |perch: BellwingPerch| {
        let c = rooted(&FineConfig { bellwing_perch: perch, ..unwritten() }, &|k| k != "bellwing");
        super::load_rigs(&c, VOXEL_M).into_iter().map(|(n, l)| (n.clone(), l.unwrap_or_else(|e| panic!("{n}: {e:#}")).clips)).collect::<Vec<_>>()
    };
    let base = others(BellwingPerch::Folded);
    assert!(base.len() >= 2, "other rigs to compare: {:?}", base.iter().map(|b| &b.0).collect::<Vec<_>>());
    for (name, clips) in &base {
        assert_eq!(clips.perch, None, "{name} has a landing");
    }
    for perch in [BellwingPerch::Hover, BellwingPerch::Idle] {
        assert_eq!(others(perch), base, "{}: another animal's clips changed", perch.name());
    }
}

//! RS-DRAW-TESTS (independent pass): the presenter puts each rimling swarm where the renderer
//! draws it (RS-DRAW "Deliver" 1 and 2), through its public face only (`Effects::observe`,
//! `Effects::pods_world`) on hand-built sim state:
//! - a flying pod moves from its previous to its current position over one motion step, and
//!   holds there (never overshoots) until the next;
//! - across the ring's x seam, and a torus's z seam, it takes the short way: it never sweeps
//!   across the map;
//! - a pod settled on a plant is drawn on that plant's leafy crown (its dots inside the leaf-
//!   holding layers, not round the sim's own landing point); a flying pod never is.
//!
//! Positions are hand-worked in metres and voxels (0.125 m a voxel); the motion step is this
//! file's own `pod_move_s`; the dots' knobs are this file's own.
use super::*;
use cubarium_gpu::particles::Pod;
use cubarium_gpu::wgpu_backend::render_core::CoreCamera;
use cubarium_gpu::wgpu_backend::render_core::pod_dots::{PodBook, PodLook, evaluate_pods, instance_id};
use cubarium_voxel::{Command as WorldCommand, Config, Material, Topology, World};
use cubarium_voxel_fauna::larva::LarvaHost;
use cubarium_voxel_fauna::pods::{AgeBin, PodState, RimlingPod, Trip};
use cubarium_voxel_fauna::{Fauna, FaunaConfig};
use cubarium_voxel_flora::{Command as FloraCommand, Flora, FloraConfig, Species as Plant};

const V: f64 = 0.125;
/// This file's motion step: 10 ticks at 20 Hz.
const MOVE_S: f64 = 0.5;

fn world(width: u32, height: u32, depth: u32, topology: Topology) -> World {
    let mut w = World::empty(Config { width, height, depth, voxel_m: V, seed: 3, topology, ..Config::default() });
    let c = w.config().clone();
    let m = cubarium_voxel::Materials::DEFAULT;
    let water = m.field_capacity(Material::Soil) * m.pore_capacity(Material::Soil) * c.voxel_volume();
    for z in 0..depth {
        for x in 0..i64::from(width) {
            for y in 0..=2 {
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
                if y > 0 {
                    w.apply(WorldCommand::AddWater { x, y, z, volume_m3: water });
                }
            }
        }
    }
    w
}

fn fauna() -> Fauna {
    let mut c = FaunaConfig::default();
    c.rimling.pod_move_s = MOVE_S;
    Fauna::new(c)
}

/// A pod of `count` heads now at `pos`, at its last motion step at `prev` (metres).
fn pod(count: u32, pos: [f64; 3], prev: [f64; 3], state: PodState, trip: Trip) -> RimlingPod {
    RimlingPod {
        id: 0,
        pos,
        prev_pos: prev,
        state,
        count,
        body: 1e-4 * f64::from(count),
        reserve: 0.0,
        mineral: 0.0,
        energy: 0.0,
        ages: vec![AgeBin { count, born_s: 0.0 }],
        unfed_s: 0.0,
        lay_s: 0.0,
        dose: 0.0,
        trip,
    }
}

const FLYING: PodState = PodState::Flying { goal: None };

/// The presenter's pods at `t` seconds on the world clock (world and fauna both at tick 0).
fn drawn(w: &World, flora: &Flora, fauna: &Fauna, t: f64) -> Vec<Pod> {
    let mut fx = Effects::default();
    fx.observe(&w.view(), flora.view(), fauna.view(), Some(1));
    let mut out = Vec::new();
    fx.pods_world(t, &mut out);
    out
}

fn close(a: [f32; 3], b: [f32; 3], tol: f32) -> bool {
    (0..3).all(|k| (a[k] - b[k]).abs() <= tol)
}

/// Now at (2, 1, 1.25) m, at its last step at (1, 0.5, 1.25) m: in voxels (16, 8, 10) and
/// (8, 4, 10). Observed at the step's own tick, it is drawn at the previous point at the step,
/// a quarter, half and all the way at a quarter, half and one step later, and still at its
/// current point after that. Its id, heads and flying come through unchanged.
#[test]
fn a_flying_pod_moves_from_its_last_step_to_where_it_is_over_one_motion_step() {
    let w = world(32, 16, 20, Topology::Ring);
    let flora = Flora::new(FloraConfig::default());
    let mut f = fauna();
    let id = f.pods_mut().add(pod(17, [2.0, 1.0, 1.25], [1.0, 0.5, 1.25], FLYING, Trip::default())).expect("a pod");
    for (t, want) in [(0.0, [8.0, 4.0, 10.0]), (0.125, [10.0, 5.0, 10.0]), (0.25, [12.0, 6.0, 10.0]), (0.5, [16.0, 8.0, 10.0]), (0.9, [16.0, 8.0, 10.0])] {
        let out = drawn(&w, &flora, &f, t);
        assert_eq!(out.len(), 1, "at {t} s");
        let p = out[0];
        assert!(close(p.at, want, 1e-3), "at {t} s: drawn at {:?}, want {want:?}", p.at);
        assert_eq!((p.id, p.count, p.flying, p.crown), (id, 17, true, None), "at {t} s");
    }
}

/// On a torus 32 x 16 voxels, a pod steps from (31.5, 4, 15.5) to (0.5, 4, 0.5) voxels:
/// one voxel each way across both seams. Every drawn point along the step lies within that
/// one voxel of its start the short way round (never near the middle of the map), and on the
/// canonical lap; a quarter of the way it is at (31.75, 4, 15.75). On a ring the x seam is
/// crossed the same way.
#[test]
fn a_pod_crossing_a_seam_takes_the_short_way_round() {
    let flora = Flora::new(FloraConfig::default());
    let m = |v: [f64; 3]| v.map(|x| x * V);
    let wrapped = |a: f32, b: f32, size: f32| {
        let d = (a - b).rem_euclid(size);
        d.min(size - d)
    };
    for (topology, depth, prev, now) in [
        (Topology::Torus, 16u32, [31.5, 4.0, 15.5], [0.5, 4.0, 0.5]),
        (Topology::Ring, 16, [31.5, 4.0, 8.0], [0.5, 4.0, 8.0]),
    ] {
        let w = world(32, 12, depth, topology);
        let mut f = fauna();
        f.pods_mut().add(pod(6, m(now), m(prev), FLYING, Trip::default())).expect("a pod");
        for i in 0..=8 {
            let t = MOVE_S * f64::from(i) / 8.0;
            let at = drawn(&w, &flora, &f, t)[0].at;
            let (dx, dz) = (wrapped(at[0], prev[0] as f32, 32.0), wrapped(at[2], prev[2] as f32, depth as f32));
            assert!(dx <= 1.0 + 1e-3 && dz <= 1.0 + 1e-3, "{topology:?} at {t} s: drawn at {at:?}, {dx} and {dz} voxels from where it set off");
            assert!((0.0..=32.0).contains(&at[0]) && (0.0..=depth as f32).contains(&at[2]), "{topology:?} at {t} s: {at:?} off the canonical lap");
        }
        if topology == Topology::Torus {
            let q = drawn(&w, &flora, &f, 0.25 * MOVE_S)[0].at;
            assert!(close(q, [31.75, 4.0, 15.75], 1e-3), "a quarter step: {q:?}");
        }
    }
}

/// A full-grown vaulttree, and a pod settled on it whose own (sim) point is on the ground at
/// its foot: the presenter draws it on the tree's leafy crown. Every dot drawn lies inside
/// the tree's leaf-holding layers (within the widest leaf disc of the trunk's column, between
/// the lowest and highest leaf cells), none round the sim's point on the ground; a flying pod
/// at the same point is not put on the crown.
#[test]
fn a_settled_pod_is_drawn_on_its_host_plants_leaves() {
    let w = world(48, 128, 48, Topology::Ring);
    let mut flora = Flora::new(FloraConfig::default());
    let wood = flora.config().species(Plant::Vaulttree).wood_max;
    assert!(flora.apply(&w, FloraCommand::Seed { x: 24, z: 24, species: Plant::Vaulttree, wood }), "fixture: a vaulttree");
    let fv = flora.view();
    let stand = fv.stands.iter().find(|s| s.site.x == 24 && s.site.z == 24).expect("fixture: the stand").clone();
    // The leaf-holding layers' extent, voxels: the widest disc, the lowest and highest cells.
    let (mut lo, mut hi, mut r) = (f64::INFINITY, f64::NEG_INFINITY, 0.0f64);
    for l in fv.layers(&stand).filter(|l| l.foliage_index.is_some() && l.stock > 0.0) {
        lo = lo.min(l.band_v[0]).min(l.cell as f64);
        hi = hi.max(l.band_v[1]).max(l.cell as f64 + 1.0);
        r = r.max(l.radius_v);
    }
    assert!(r > 0.0 && lo > 3.0, "fixture: a leafy crown above the ground ({lo}..{hi}, {r})");
    let mid = [24.5f32, 0.5 * (lo + hi) as f32, 24.5];
    let ground = [24.5 * V, 3.2 * V, 24.5 * V];
    let mut f = fauna();
    let trip = Trip { site: Some(stand.site), ..Trip::default() };
    let settled = f.pods_mut().add(pod(30, ground, ground, PodState::Settled { host: LarvaHost::Stand(stand.id) }, trip)).expect("a pod");
    let flyer = f.pods_mut().add(pod(30, ground, ground, FLYING, trip)).expect("a pod");
    let out = drawn(&w, &flora, &f, 0.0);
    let get = |id| *out.iter().find(|p| p.id == id).expect("drawn");
    let (s, fl) = (get(settled), get(flyer));
    assert!(s.crown.is_some() && !s.flying, "the settled pod knows its crown: {s:?}");
    assert!(fl.crown.is_none() && fl.flying, "a flying pod is never on a crown: {fl:?}");
    // Its dots, every one drawn (a camera on the crown, the cap over its heads).
    let look = PodLook { on: true, dots_max: 64, budget: 10_000, full_vox: 1.0e6, dot_vox: 0.05, flying_spread_vox: 1.0, settled_spread_vox: 2.0, rgb: [0.5; 3], ..PodLook::default() };
    let mut book = PodBook::default();
    book.set_look(look);
    book.take(&[s]);
    let view = CoreCamera::perspective(mid, 30.0, 45.0, 40.0, 4.0 * r as f32 + 20.0).view((320, 180));
    let mut dots = Vec::new();
    evaluate_pods(&book, &view, [48.0, 128.0, 48.0], false, &mut dots);
    // The canonical copy (lap 0); the ring's other laps in view repeat it.
    let dots: Vec<[f32; 3]> = dots.iter().filter(|i| i.id == instance_id(settled) && i.lap == 0 && i.lap_z == 0).map(|i| i.p.pos).collect();
    assert_eq!(dots.len(), 30, "a dot a head");
    for d in &dots {
        let across = (d[0] - 24.5).hypot(d[2] - 24.5);
        assert!(across <= r as f32 + 0.05 + 1e-3, "dot {d:?}: {across} voxels from the trunk, the widest leaf disc is {r}");
        assert!((lo as f32 - 0.05 - 1e-3..=hi as f32 + 0.05 + 1e-3).contains(&d[1]), "dot {d:?} outside the leaves' height {lo}..{hi}");
    }
}

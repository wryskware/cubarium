//! **POLLINATION: vine flowers in clusters** (Wrysk 2026-10-22, "lets do 2 and 3";
//! `design/pollination-carrion-plan-2026-10-22.md`), written from the brief:
//!
//! - one bloom spans neighbouring vine faces ([`VineConfig::cluster_m`]) that open together
//!   and close together;
//! - one visit to any face of it pollinates the whole bloom, and is booked once;
//! - its nectar is the faces' together, and a draw on the pool keeps the books;
//! - with the knob off every face flowers on its own, as before;
//! - the bloomcrown's flower fills to its cap and holds no more.
//!
//! The fixture sets the clock and purse it needs; the shipped cluster size and caps are
//! read from the config, never asserted.

use std::collections::BTreeMap;

use cubarium_voxel::weather::DayClock;
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, DT, Material, World};
use cubarium_voxel_flora::{Command, Face, FaceDir, Flora, FloraConfig, Site, Species, SpurPhase, VineConfig, VineSeed};

fn ticks(seconds: f64) -> usize {
    (seconds / DT).round() as usize
}

/// A wet soil plain `w × 18 × d` at 0.25 m, the day clock held at noon, the rock `cells`.
fn plain(w: u32, d: u32, cells: &[(i64, u32, u32)]) -> World {
    let mut world = World::empty(VoxelConfig {
        width: w,
        height: 18,
        depth: d,
        voxel_m: 0.25,
        seed: 5,
        day: DayClock { start_hour: 12.0, ..DayClock::default() },
        ..VoxelConfig::default()
    });
    let m = cubarium_voxel::Materials::DEFAULT;
    let cap = m.pore_capacity(Material::Soil) * world.config().voxel_volume();
    let fc = m.field_capacity(Material::Soil);
    for z in 0..d {
        for x in 0..i64::from(w) {
            for y in 1..=2 {
                world.apply(WorldCommand::AddWater { x, y, z, volume_m3: fc * cap });
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    for &(x, y, z) in cells {
        world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Rock });
    }
    world
}

/// A rock wall at `x = 6` across `z = 0..12`, its west faces `y = 3..=10` covered by one vine
/// with a purse that pays every spur; no spreading, no drinking, a short spur clock. Blooms
/// `cluster_m` metres a side (0.75 m: 3 faces on this 0.25 m grid).
fn vine_wall(cluster_m: f64) -> (World, Flora, Vec<Face>) {
    let mut cells = Vec::new();
    for z in 0..12 {
        for y in 1..=10 {
            cells.push((6, y, z));
        }
    }
    let w = plain(12, 12, &cells);
    let mut c = FloraConfig::default();
    c.step_every = 1;
    let v = &mut c.latticevine;
    v.spread_cost = 1e12;
    v.sister_cost = 1e12;
    v.transpiration_m3_per_s = 0.0;
    v.spur_share = 0.5;
    v.cluster_m = cluster_m;
    let mut flora = Flora::new(c);
    let wf = |y: u32, z: u32| Face::new(6, y, z, FaceDir::NegX);
    let id = flora
        .seed_vine(&w, VineSeed { root: Site { x: 5, y: 2, z: 0 }, first: wf(3, 0), reserve: 1e4, lineage: None })
        .expect("the vine roots");
    let mut faces = vec![wf(3, 0)];
    for z in 0..12 {
        for y in 3..=10 {
            if (y, z) != (3, 0) {
                assert!(flora.cover_face(&w, id, wf(y, z), 1.0), "fixture: cover {:?}", wf(y, z));
                faces.push(wf(y, z));
            }
        }
    }
    (w, flora, faces)
}

fn closes(flora: &Flora, when: &str) {
    let v = flora.view();
    for (name, got, want) in [
        ("organic", v.organic(), v.ledger.expected_organic()),
        ("mineral", v.mineral(), v.ledger.expected_mineral()),
        ("energy", v.energy(), v.ledger.expected_energy()),
    ] {
        assert!((got - want).abs() <= 1e-9 * got.abs().max(1.0), "{when}: the {name} ledger must close: {got} against {want}");
    }
}

/// The wall's faces grouped by bloom, each with its faces' phases now.
fn blooms(flora: &Flora, faces: &[Face]) -> BTreeMap<Face, Vec<(Face, SpurPhase)>> {
    let side = flora.config().vine_bloom_side();
    let mut out: BTreeMap<Face, Vec<(Face, SpurPhase)>> = BTreeMap::new();
    for &f in faces {
        let c = flora.view().cover.face(f).copied().expect("covered");
        out.entry(f.bloom(side)).or_default().push((f, c.spur));
    }
    out
}

/// Step until some face is in flower; the faces in flower then.
fn until_open(flora: &mut Flora, w: &mut World, faces: &[Face], cap_s: f64) -> Vec<Face> {
    for _ in 0..ticks(cap_s) {
        flora.step(w);
        let open: Vec<Face> = faces
            .iter()
            .copied()
            .filter(|&f| flora.view().cover.face(f).is_some_and(|c| c.spur == SpurPhase::Flower))
            .collect();
        if !open.is_empty() {
            return open;
        }
    }
    panic!("no face flowered within {cap_s} s");
}

/// **The side in voxels is the metres over the cell, at least one.** Hand-worked: 0.75 m on a
/// 0.125 m grid is 6, on 0.25 m 3; a bloom no wider than a cell, or none, is one face.
#[test]
fn a_blooms_side_is_its_metres_in_cells_and_never_below_one() {
    let mut v = VineConfig { cluster_m: 0.75, ..VineConfig::default() };
    assert_eq!(v.cluster_side(0.125), 6);
    assert_eq!(v.cluster_side(0.25), 3);
    assert_eq!(v.cluster_side(1.0), 1, "a bloom narrower than a cell is one face");
    v.cluster_m = 0.0;
    assert_eq!(v.cluster_side(0.125), 1, "off: every face its own flower");
    // The bloom a face is in: the low corner of its cube, the direction kept.
    let f = Face::new(7, 4, 11, FaceDir::PosZ);
    assert_eq!(f.bloom(3), Face::new(6, 3, 9, FaceDir::PosZ));
    assert_eq!(f.bloom(1), f);
}

/// **A bloom's faces open together and close together; different blooms keep their own
/// time.** On a covered wall every face of a bloom is in the same phase at every tick of a long
/// run: they bud, flower, fruit and rest as one. The blooms are not in step with each other:
/// with each bloom in flower a share `q` of the time (`flower_s` over the mean cycle), some bloom
/// is in flower about `1 − (1 − q)^n` of the time, as for `n` independent blooms (blooms that
/// started together would show only about `q`); the bound is set well under that, above what
/// four blooms in step would give.
#[test]
fn a_blooms_faces_open_and_close_together_and_blooms_keep_their_own_time() {
    let (mut w, mut flora, faces) = vine_wall(0.75);
    assert_eq!(flora.config().vine_bloom_side(), 3, "fixture: 3-face blooms on the 0.25 m grid");
    let n_blooms = blooms(&flora, &faces).len();
    assert_eq!(n_blooms, 12, "fixture: 3 rows × 4 columns of blooms on the wall");
    let vc = flora.config().latticevine.clone();
    let cycle = vc.spur_cycle_s();
    let q = vc.flower_s / cycle;
    let independent = 1.0 - (1.0 - q).powi(n_blooms as i32);
    let rows_in_step = 1.0 - (1.0 - q).powi(4);
    assert!(independent - rows_in_step > 0.25, "fixture: the bound tells the two apart ({independent} vs {rows_in_step})");
    // Settle from the founding, then count.
    for _ in 0..ticks(cycle) {
        flora.step(&mut w);
    }
    let (mut any_open, mut samples) = (0usize, 0usize);
    for _ in 0..ticks(6.0 * cycle) {
        flora.step(&mut w);
        let now = blooms(&flora, &faces);
        let mut open_blooms = 0;
        for (b, members) in &now {
            let p = members[0].1;
            for &(f, q) in members {
                assert_eq!(q, p, "every face of the bloom at {b:?} in one phase: {f:?} is {q:?}, {:?} is {p:?}", members[0].0);
            }
            open_blooms += usize::from(p == SpurPhase::Flower);
        }
        any_open += usize::from(open_blooms > 0);
        samples += 1;
    }
    let share = any_open as f64 / samples as f64;
    let bound = 0.5 * (independent + rows_in_step);
    assert!(share > bound, "some bloom in flower {share} of the time: blooms in step? (independent {independent}, bound {bound})");
    closes(&flora, "after the run");
}

/// **A bloom flowers as often as a lone face would.** Over forty mean cycles each face of the
/// wall starts a cycle about once a mean cycle (`spur_cycle_s`), within 15 % (about three
/// standard deviations for twelve blooms over forty cycles): the start drawn for the bloom
/// keeps each face's share in flower, and so its nectar and fruit per area.
#[test]
fn a_bloom_flowers_as_often_as_a_lone_face() {
    let (mut w, mut flora, faces) = vine_wall(0.75);
    let cycle = flora.config().latticevine.spur_cycle_s();
    for _ in 0..ticks(cycle) {
        flora.step(&mut w);
    }
    let mut phase: Vec<SpurPhase> = faces.iter().map(|&f| flora.view().cover.face(f).expect("covered").spur).collect();
    let mut starts = 0usize;
    let n = 40.0;
    for _ in 0..ticks(n * cycle) {
        flora.step(&mut w);
        for (i, &f) in faces.iter().enumerate() {
            let s = flora.view().cover.face(f).expect("covered").spur;
            starts += usize::from(s == SpurPhase::Bud && phase[i] != SpurPhase::Bud);
            phase[i] = s;
        }
    }
    let want = n * faces.len() as f64;
    let ratio = starts as f64 / want;
    assert!((ratio - 1.0).abs() <= 0.15, "{starts} starts against {want}: {ratio}");
}

/// **One visit pollinates the whole bloom.** A visit to one face of an open bloom counts on
/// every face of that bloom and on no face of any other, and the ledger books one visit. At
/// the set every face of the visited bloom holds a full bunch; an unvisited bloom the floor.
#[test]
fn one_visit_to_a_face_pollinates_every_face_of_its_bloom_and_no_other() {
    let (mut w, mut flora, faces) = vine_wall(0.75);
    let open = until_open(&mut flora, &mut w, &faces, 7200.0);
    let side = flora.config().vine_bloom_side();
    let target = open[0];
    let bloom = target.bloom(side);
    let members: Vec<Face> = faces.iter().copied().filter(|f| f.bloom(side) == bloom).collect();
    assert!(members.len() >= 2, "fixture: the bloom spans several faces");
    let v0 = flora.view().ledger.flower_visits[1];
    assert!(flora.visit_face(target), "a visit to a face in flower is booked");
    assert_eq!(flora.view().ledger.flower_visits[1], v0 + 1, "one visit booked for the bloom");
    for &f in &faces {
        let visits = flora.view().cover.face(f).expect("covered").visits;
        if f.bloom(side) == bloom {
            assert_eq!(visits, 1, "{f:?} in the visited bloom counts the visit");
        } else {
            assert_eq!(visits, 0, "{f:?} outside the visited bloom has none");
        }
    }
    // An unvisited bloom in flower beside it, if one opened on the same tick.
    let other: Vec<Face> = open.iter().copied().filter(|f| f.bloom(side) != bloom).collect();
    let vc = flora.config().latticevine.clone();
    let bunch = vc.fruit_per_bunch();
    for _ in 0..ticks(vc.flower_s + 2.0) {
        flora.step(&mut w);
    }
    for &f in &members {
        let c = flora.view().cover.face(f).copied().expect("covered");
        assert_eq!(c.spur, SpurPhase::Fruit, "{f:?} set with its bloom");
        assert!((c.fruit - bunch).abs() <= 1e-12, "{f:?} visited with its bloom: a full bunch, {} of {bunch}", c.fruit);
    }
    for &f in &other {
        let c = flora.view().cover.face(f).copied().expect("covered");
        assert!((c.fruit - vc.pollination_floor * bunch).abs() <= 1e-12, "{f:?} unvisited: the floor, {}", c.fruit);
    }
    closes(&flora, "after the bunches set");
}

/// **A bloom's nectar is its faces' together, and drawing on it keeps the books.** Each face of
/// an open bloom opens with the flower's nectar, so the pool is that times the faces. A sip
/// across the bloom draws from every face in proportion, the faces left all at the same
/// fraction; what was taken plus what is left is the pool; the vine's books close; at the close
/// what the visitors left goes back to the vine.
#[test]
fn a_blooms_nectar_is_one_pool_and_the_draw_on_it_closes() {
    let (mut w, mut flora, faces) = vine_wall(0.75);
    let open = until_open(&mut flora, &mut w, &faces, 7200.0);
    let side = flora.config().vine_bloom_side();
    let bloom = open[0].bloom(side);
    let members: Vec<Face> = faces.iter().copied().filter(|f| f.bloom(side) == bloom).collect();
    let each = flora.config().latticevine.nectar_per_flower();
    let held = |f: &Flora| -> Vec<f64> { members.iter().map(|&m| f.view().cover.face(m).expect("covered").nectar).collect() };
    let pool: f64 = held(&flora).iter().sum();
    assert!((pool - each * members.len() as f64).abs() <= 1e-12, "the pool is the faces' flowers together: {pool}");
    let taken = flora.take_nectar_patch(&members, 0.4 * pool).expect("the bloom holds nectar");
    assert!((taken.organic - 0.4 * pool).abs() <= 1e-12, "the sip got what it asked: {}", taken.organic);
    let left = held(&flora);
    for (&m, &n) in members.iter().zip(&left) {
        assert!((n - 0.6 * each).abs() <= 1e-12, "{m:?} drawn in proportion: {n} of {each}");
    }
    assert!((left.iter().sum::<f64>() + taken.organic - pool).abs() <= 1e-12, "taken and left make the pool");
    closes(&flora, "after the sip");
    let reserve0 = flora.view().cover.vines()[0].reserve;
    for _ in 0..ticks(flora.config().latticevine.flower_s + 2.0) {
        flora.step(&mut w);
    }
    assert!(members.iter().all(|&m| flora.view().cover.face(m).expect("covered").nectar == 0.0), "closed: no nectar left on the faces");
    assert!(flora.view().cover.vines()[0].reserve.is_finite() && reserve0.is_finite());
    closes(&flora, "after the bloom closed");
}

/// **Off, every face flowers on its own.** With `cluster_m` at 0 a visit counts on the face
/// visited alone, and over a run faces side by side are not held in one phase.
#[test]
fn with_clusters_off_a_visit_counts_on_one_face_and_faces_keep_their_own_time() {
    let (mut w, mut flora, faces) = vine_wall(0.0);
    assert_eq!(flora.config().vine_bloom_side(), 1);
    let open = until_open(&mut flora, &mut w, &faces, 7200.0);
    let target = open[0];
    assert!(flora.visit_face(target));
    let visited = faces.iter().filter(|&&f| flora.view().cover.face(f).expect("covered").visits > 0).count();
    assert_eq!(visited, 1, "the visit counts on the face visited alone");
    // Faces of what would be one bloom: seen in different phases at some tick.
    let group: Vec<Face> = faces.iter().copied().filter(|f| f.bloom(3) == target.bloom(3)).collect();
    let cycle = flora.config().latticevine.spur_cycle_s();
    let mut apart = false;
    for _ in 0..ticks(2.0 * cycle) {
        flora.step(&mut w);
        let phases: Vec<SpurPhase> = group.iter().map(|&f| flora.view().cover.face(f).expect("covered").spur).collect();
        apart |= phases.iter().any(|&p| p != phases[0]);
        if apart {
            break;
        }
    }
    assert!(apart, "neighbouring faces keep their own time when clusters are off");
}

/// **The bloomcrown's flower fills to its cap and holds no more.** A grown bloomcrown at noon,
/// never visited, makes nectar until it holds the shipped cap, and over a long wait after that
/// its stock stays at the cap.
#[test]
fn a_bloomcrown_fills_to_its_cap_and_holds_no_more() {
    let mut w = plain(8, 8, &[]);
    assert!(w.life_daylight() > 0.9, "fixture: noon");
    let mut c = FloraConfig::default();
    c.step_every = 1;
    let cap = c.bloomcrown.nectar_cap;
    let rate = c.bloomcrown.nectar_per_s;
    let wood = c.bloomcrown.wood_max;
    assert!(cap > 0.0 && rate > 0.0, "the spec: the bloomcrown makes nectar");
    let mut flora = Flora::new(c);
    assert!(flora.apply(&w, Command::Seed { x: 4, z: 4, species: Species::Bloomcrown, wood }), "fixture: a grown bloomcrown");
    let site = Site { x: 4, y: 2, z: 4 };
    let nectar = |f: &Flora| f.view().stand_at(site).map_or(0.0, |s| s.nectar);
    let mut n = 0;
    while nectar(&flora) < cap - 1e-12 {
        assert!(n < ticks(20.0 * cap / rate), "the flower fills within twenty fill times");
        flora.step(&mut w);
        assert!(nectar(&flora) <= cap + 1e-12, "never above the cap: {}", nectar(&flora));
        n += 1;
    }
    for _ in 0..ticks(5.0 * cap / rate) {
        flora.step(&mut w);
        assert!((nectar(&flora) - cap).abs() <= 1e-12, "full, it holds the cap: {}", nectar(&flora));
    }
}

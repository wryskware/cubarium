//! **FRUIT-BUNCH, the independent pass** (BUNCH-TESTS, 2026-12-07). Written from the
//! requirement (Wrysk 2026-12-07: fewer, bigger bunches; the sim changed to match the picture),
//! not from the implementer's tests:
//!
//! - a bloom flowers and fruits only at its bunches, one per square of `bunch_square` faces a
//!   side of its wall, at least one a bloom; `bunch_square` 1 is every face; blooms off is as
//!   before, every face its own;
//! - each bunch carries its share of its bloom's faces, so a bloom's production does not
//!   depend much on `bunch_square`;
//! - `spur_share` is the long-run share of bunches in flower or fruit;
//! - nothing is made or lost; a save and reload keeps the bunches where they were.
//!
//! Every knob a test reads is set here; no shipped value is asserted. Squares are read as the
//! wall's plane cut from its origin (the requirement's "a square of the wall"): for a face
//! looking along `x`, `(z / side, y / side)`.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use cubarium_voxel::weather::DayClock;
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, DT, Material, Topology, World};
use cubarium_voxel_flora::{Face, FaceDir, Flora, FloraConfig, Site, SpurPhase, VineId, VineSeed, snapshot};

const WALL_X: u32 = 6;
/// The covered rows of the wall (the rock runs `y = 1..=12`).
const ROWS: std::ops::RangeInclusive<u32> = 3..=10;

fn ticks(seconds: f64) -> usize {
    (seconds / DT).round() as usize
}

fn wf(y: u32, z: u32) -> Face {
    Face::new(WALL_X, y, z, FaceDir::NegX)
}

/// A wet soil plain 12 wide and `depth` deep at 0.25 m with a rock wall at `x = 6`,
/// `y = 1..=12`, across every `z`; the day held at noon; `z` wraps on a torus.
fn world(depth: u32, torus: bool) -> World {
    let mut world = World::empty(VoxelConfig {
        width: 12,
        height: 18,
        depth,
        voxel_m: 0.25,
        seed: 11,
        topology: if torus { Topology::Torus } else { Topology::Ring },
        day: DayClock { start_hour: 12.0, ..DayClock::default() },
        soil_hold_deg: 0.0, ..VoxelConfig::default()
    });
    let m = cubarium_voxel::Materials::DEFAULT;
    let cap = m.pore_capacity(Material::Soil) * world.config().voxel_volume();
    let fc = m.field_capacity(Material::Soil);
    for z in 0..depth {
        for x in 0..12i64 {
            for y in 1..=2 {
                world.apply(WorldCommand::AddWater { x, y, z, volume_m3: fc * cap });
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
        for y in 1..=12 {
            world.apply(WorldCommand::SetMaterial { x: i64::from(WALL_X), y, z, material: Material::Rock });
        }
    }
    world
}

/// Vine knobs for a fixture: no spreading, sisters or drinking; phases 2 / 4 / 60 / 2 s with
/// no rest (`spur_share` 1), so every bunch starts on the first step; a flower opens with
/// about 7e-5 of nectar a face and a bunch sets about 1.3e-4 of fruit a face; blooms of about
/// `per_bloom` faces from 4 m root cubes; bunches in squares of `square`.
fn vines(per_bloom: f64, square: u32) -> FloraConfig {
    let mut c = FloraConfig::default();
    c.step_every = 1;
    let v = &mut c.latticevine;
    v.spread_cost = 1e12;
    v.sister_cost = 1e12;
    v.transpiration_m3_per_s = 0.0;
    v.spur_share = 1.0;
    v.bud_s = 2.0;
    v.flower_s = 4.0;
    v.fruit_s = 60.0;
    v.spent_s = 2.0;
    v.nectar_per_face_s = 1.1e-6;
    v.fruit_per_face_s = 2.1e-6;
    v.spur_reserve_min = 1e-9;
    v.faces_per_bloom = per_bloom;
    v.bloom_span_m = 4.0;
    v.bunch_square = square;
    v.bunch_handful = 1.0;
    c
}

/// The wall faces next to `f` (4-neighbours), `z` wrapped on a torus.
fn next_to(f: Face, depth: u32, torus: bool) -> Vec<Face> {
    let mut out = Vec::new();
    if f.y > 0 {
        out.push(wf(f.y - 1, f.z));
    }
    out.push(wf(f.y + 1, f.z));
    if f.z > 0 {
        out.push(wf(f.y, f.z - 1));
    } else if torus {
        out.push(wf(f.y, depth - 1));
    }
    if f.z + 1 < depth {
        out.push(wf(f.y, f.z + 1));
    } else if torus {
        out.push(wf(f.y, 0));
    }
    out
}

/// Root a vine at the foot of `first` (row 3) holding `reserve`, and the faces of `want`
/// reachable from it through `want` in breadth-first order (each joins a covered one), as a
/// list to cover. The vine covers only `first`; the caller covers the rest.
fn plan(flora: &mut Flora, world: &World, first: Face, want: &BTreeSet<Face>, reserve: f64) -> (VineId, Vec<Face>) {
    assert_eq!(first.y, 3, "fixture: a first face sits on the root's row");
    let c = world.config();
    let id = flora
        .seed_vine(world, VineSeed { root: Site { x: WALL_X - 1, y: 2, z: first.z }, first, reserve, lineage: None })
        .expect("fixture: the vine roots");
    let torus = c.topology == Topology::Torus;
    let mut seen = BTreeSet::from([first]);
    let mut queue = VecDeque::from([first]);
    let mut order = Vec::new();
    while let Some(f) = queue.pop_front() {
        for g in next_to(f, c.depth, torus) {
            if want.contains(&g) && seen.insert(g) {
                order.push(g);
                queue.push_back(g);
            }
        }
    }
    (id, order)
}

fn cover_all(flora: &mut Flora, world: &World, id: VineId, faces: &[Face]) {
    for &f in faces {
        assert!(flora.cover_face(world, id, f, 1.0), "fixture: cover {f:?}");
    }
}

/// Every covered face now.
fn covered(flora: &Flora) -> BTreeSet<Face> {
    let c = &flora.view().cover;
    c.vines().iter().flat_map(|v| c.faces_of(v.id)).map(|cf| cf.face).collect()
}

/// Each bloom (by name) with its faces and each face's bunch share (`Cover::bunch_carry`).
fn blooms(flora: &Flora) -> BTreeMap<Face, Vec<(Face, f64)>> {
    let c = &flora.view().cover;
    let mut out: BTreeMap<Face, Vec<(Face, f64)>> = BTreeMap::new();
    for f in covered(flora) {
        let slot = c.slot(f).expect("a covered face has a slot");
        out.entry(c.bloom_of(f)).or_default().push((f, c.bunch_carry(slot)));
    }
    out
}

fn bunch_faces(b: &BTreeMap<Face, Vec<(Face, f64)>>) -> BTreeSet<Face> {
    b.values().flatten().filter(|m| m.1 > 0.0).map(|m| m.0).collect()
}

/// The bunch rules on every bloom: at least one bunch; the bunches' shares equal and summing
/// to the bloom's faces; a bloom with more than one bunch holds them in different squares; and
/// every square of the wall that is fully covered holds a bunch.
fn assert_bunch_rules(flora: &Flora, side: u32, depth: u32, what: &str) {
    let b = blooms(flora);
    for (name, members) in &b {
        let n = members.len() as f64;
        let shares: Vec<(Face, f64)> = members.iter().copied().filter(|m| m.1 > 0.0).collect();
        assert!(!shares.is_empty(), "{what}: bloom {name:?} of {n} faces has no bunch");
        let sum: f64 = shares.iter().map(|m| m.1).sum();
        assert!((sum - n).abs() <= 1e-9 * n, "{what}: bloom {name:?}: its bunches carry {sum} of its {n} faces");
        assert!(shares.iter().all(|m| (m.1 - shares[0].1).abs() <= 1e-12 * n), "{what}: bloom {name:?}: unequal shares {shares:?}");
        assert!(members.iter().all(|m| m.1 >= 0.0 && m.1.is_finite()), "{what}: bloom {name:?}: a share out of range {members:?}");
        if shares.len() > 1 && side > 0 {
            let squares: BTreeSet<(u32, u32)> = shares.iter().map(|m| (m.0.z / side, m.0.y / side)).collect();
            assert_eq!(squares.len(), shares.len(), "{what}: bloom {name:?}: two bunches in one square of {side}: {shares:?}");
        }
    }
    if side > 0 {
        let cov = covered(flora);
        let on = bunch_faces(&b);
        let rows = 18 / side;
        for zq in 0..depth / side {
            for yq in 0..rows {
                let sq: Vec<Face> = (0..side).flat_map(|dz| (0..side).map(move |dy| wf(yq * side + dy, zq * side + dz))).collect();
                if sq.iter().all(|f| cov.contains(f)) {
                    assert!(sq.iter().any(|f| on.contains(f)), "{what}: the fully covered square ({zq}, {yq}) of {side} holds no bunch");
                }
            }
        }
    }
}

/// **With blooms off every face is a bunch of its own, whatever `bunch_square` says**, and
/// every face flowers with its own flower's nectar (the old behaviour). Distinguishes a square
/// applied to unbloomed cover (most faces bare) or a share other than one.
#[test]
fn with_blooms_off_every_face_is_its_own_bunch_whatever_the_square() {
    let mut w = world(16, false);
    let mut flora = Flora::new(vines(0.0, 4));
    let want: BTreeSet<Face> = (0..16).flat_map(|z| ROWS.map(move |y| wf(y, z))).collect();
    let (id, order) = plan(&mut flora, &w, wf(3, 0), &want, 1e4);
    cover_all(&mut flora, &w, id, &order);
    flora.step(&mut w);
    let b = blooms(&flora);
    assert_eq!(b.len(), want.len(), "blooms off: every face its own bloom");
    assert!(b.values().flatten().all(|m| m.1 == 1.0), "blooms off: every face a bunch carrying itself");
    let per_flower = flora.config().latticevine.nectar_per_flower();
    for _ in 0..ticks(2.0 + 1.0) {
        flora.step(&mut w);
    }
    for f in &want {
        let cf = flora.view().cover.face(*f).copied().expect("covered");
        assert_eq!(cf.spur, SpurPhase::Flower, "{f:?} flowers with blooms off");
        assert!((cf.nectar - per_flower).abs() <= 1e-12 * per_flower, "{f:?}: one flower's nectar {per_flower}, got {}", cf.nectar);
    }
}

/// **The bunches follow the cover face by face, across the wrap seam, and a fresh read of the
/// same cover puts them in the same places.** A ragged cover (its bottom row whole, about
/// three faces in four above it, of a wall 14 deep on a torus, so the last square in `z` is cut by the seam) is indexed, then
/// grown one face at a time, then loses three faces to the terrain; after every change the
/// bunch rules hold. Squares of 4 and 3, and of 64 (every bloom smaller than a square: one
/// bunch each). Last, the layer saved and read back (the blooms re-cut from scratch) has the
/// same blooms and the same bunch on every face. Distinguishes a share not re-cut when a bloom
/// gains or loses a face, a stale share left in a slot moved by a removal, and a save that
/// does not keep `bunch_square`.
#[test]
fn bunches_follow_the_cover_face_by_face_and_read_back_the_same() {
    let depth = 14;
    for side in [4u32, 3, 64] {
        let mut w = world(depth, true);
        let mut cfg = vines(12.0, side);
        cfg.latticevine.spur_share = 0.0;
        let mut flora = Flora::new(cfg);
        let mut state = 0x2545_f491_4f6c_dd1du64 ^ u64::from(side);
        let mut want = BTreeSet::new();
        for z in 0..depth {
            for y in 3..=12 {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                // The bottom row whole, so the cover hangs together; above it, ragged.
                if y == 3 || state % 4 != 0 {
                    want.insert(wf(y, z));
                }
            }
        }
        let (id, order) = plan(&mut flora, &w, wf(3, 0), &want, 1e4);
        assert!(order.len() > 60, "fixture: a ragged cover of {} faces", order.len());
        assert!(order.iter().any(|f| f.z == depth - 1) && order.iter().any(|f| f.z == 0), "fixture: cover on both sides of the seam");
        // A few faces first, then the layer is indexed, then the rest one at a time.
        cover_all(&mut flora, &w, id, &order[..5]);
        flora.step(&mut w);
        assert_bunch_rules(&flora, side, depth, &format!("side {side}, indexed"));
        for (k, &f) in order[5..].iter().enumerate() {
            assert!(flora.cover_face(&w, id, f, 1.0), "fixture: cover {f:?}");
            assert_bunch_rules(&flora, side, depth, &format!("side {side}, after covering {f:?} (#{k})"));
        }
        if side == 64 {
            for (name, m) in blooms(&flora) {
                assert_eq!(m.iter().filter(|x| x.1 > 0.0).count(), 1, "bloom {name:?} smaller than a square of 64: one bunch");
            }
        }
        // Three faces lose their rock.
        for &f in [order[11], order[30], order[47]].iter() {
            w.apply(WorldCommand::SetMaterial { x: i64::from(f.x), y: f.y, z: f.z, material: Material::Air });
        }
        flora.step(&mut w);
        for f in [order[11], order[30], order[47]] {
            assert!(flora.view().cover.face(f).is_none(), "fixture: {f:?} lost its rock and its cover");
        }
        assert_bunch_rules(&flora, side, depth, &format!("side {side}, after the terrain took three faces"));
        let before = blooms(&flora);
        let back = snapshot::decode_in_world(&snapshot::encode(&flora), &w).expect("the layer reads back");
        assert_eq!(back.config().latticevine.bunch_square, side, "the square is saved");
        assert_eq!(blooms(&back), before, "side {side}: read back, every face keeps its bloom and bunch share");
    }
}

/// **A bunch whose face loses its rock while in fruit takes its fruit out of the cover and
/// nothing else**: the cover's fruit falls by exactly that bunch's, no other face's fruit
/// changes, the layer's books close, and the bloom it left still has a bunch. Distinguishes
/// fruit vanishing or being booked twice, or handed to a bloom-mate.
#[test]
fn a_bunch_losing_its_rock_in_fruit_takes_its_fruit_out_and_the_books_close() {
    let mut w = world(16, false);
    let mut flora = Flora::new(vines(30.0, 4));
    let want: BTreeSet<Face> = (0..16).flat_map(|z| ROWS.map(move |y| wf(y, z))).collect();
    let (id, order) = plan(&mut flora, &w, wf(3, 0), &want, 1e4);
    cover_all(&mut flora, &w, id, &order);
    let vc = flora.config().latticevine.clone();
    for _ in 0..ticks(vc.bud_s + vc.flower_s + 1.0) {
        flora.step(&mut w);
    }
    let fruit = |flora: &Flora| -> BTreeMap<Face, f64> {
        covered(flora).into_iter().map(|f| (f, flora.view().cover.face(f).expect("covered").fruit)).collect()
    };
    let b = blooms(&flora);
    // The bunch carrying the most faces, not on the root's face.
    let (gone, carry) = b
        .values()
        .flatten()
        .filter(|m| m.1 > 1.0 && m.0 != wf(3, 0))
        .map(|m| (m.0, m.1))
        .max_by(|p, q| p.1.total_cmp(&q.1).then(q.0.cmp(&p.0)))
        .expect("fixture: a bunch carrying more than its own face");
    let held = fruit(&flora);
    let f_gone = held[&gone];
    assert!(f_gone > 0.0, "fixture: the bunch {gone:?} (carrying {carry}) hangs fruit");
    let mates: Vec<Face> = b[&flora.view().cover.bloom_of(gone)].iter().map(|m| m.0).filter(|&f| f != gone).collect();
    w.apply(WorldCommand::SetMaterial { x: i64::from(gone.x), y: gone.y, z: gone.z, material: Material::Air });
    flora.step(&mut w);
    assert!(flora.view().cover.face(gone).is_none(), "the face lost its cover with its rock");
    let after = fruit(&flora);
    for (f, q) in &after {
        assert_eq!(*q, held[f], "{f:?}: another face's fruit is untouched by the loss");
    }
    let lost: f64 = held.values().sum::<f64>() - after.values().sum::<f64>();
    assert!((lost - f_gone).abs() <= 1e-12 * f_gone.max(1e-12), "the cover lost exactly the bunch's fruit: {lost} of {f_gone}");
    let v = flora.view();
    assert!((v.organic() - v.ledger.expected_organic()).abs() <= 1e-9 * v.organic().max(1.0), "the organic books close: {} against {}", v.organic(), v.ledger.expected_organic());
    assert!((v.energy() - v.ledger.expected_energy()).abs() <= 1e-9 * v.energy().abs().max(1.0), "the energy books close");
    let now = blooms(&flora);
    for f in mates {
        let name = flora.view().cover.bloom_of(f);
        assert!(now[&name].iter().any(|m| m.1 > 0.0), "the bloom-mate {f:?} is in a bloom with a bunch");
    }
    assert_bunch_rules(&flora, 4, 16, "after the loss");
}

/// **`spur_share` is the long-run share of bunches in flower or fruit**, and a face off the
/// bunches never leaves bare. Phases 1 / 2 / 2 / 1 s and a share of 0.25 make a mean cycle of
/// 16 s; over 900 s about 56 cycles a bloom, several blooms, the measured share of bunch-time
/// in flower or fruit has a relative standard error of about 5 % (the rest is exponential,
/// mean 10 s), so 0.25 within a fifth is a wide band. Distinguishes a share counted over all
/// faces (bunches cycling far more often) or bunches resting as if they were single faces.
#[test]
fn spur_share_is_the_share_of_bunches_in_flower_or_fruit() {
    let mut w = world(16, false);
    let mut cfg = vines(30.0, 4);
    let v = &mut cfg.latticevine;
    v.spur_share = 0.25;
    v.bud_s = 1.0;
    v.flower_s = 2.0;
    v.fruit_s = 2.0;
    v.spent_s = 1.0;
    let mut flora = Flora::new(cfg);
    let want: BTreeSet<Face> = (0..16).flat_map(|z| ROWS.map(move |y| wf(y, z))).collect();
    let (id, order) = plan(&mut flora, &w, wf(3, 0), &want, 1e5);
    cover_all(&mut flora, &w, id, &order);
    flora.step(&mut w);
    let on = bunch_faces(&blooms(&flora));
    assert!(on.len() >= 4 && on.len() < want.len() / 4, "fixture: a few bunches ({})", on.len());
    let (mut busy, mut seen) = (0u64, 0u64);
    for _ in 0..ticks(900.0) {
        flora.step(&mut w);
        let c = &flora.view().cover;
        for &f in &want {
            let cf = c.face(f).expect("covered");
            if on.contains(&f) {
                seen += 1;
                busy += u64::from(matches!(cf.spur, SpurPhase::Flower | SpurPhase::Fruit));
            } else {
                assert_eq!(cf.spur, SpurPhase::Bare, "{f:?}, no bunch, stays bare");
            }
        }
    }
    let share = busy as f64 / seen as f64;
    assert!((0.2..=0.3).contains(&share), "bunches in flower or fruit {share:.3} of the time, wanted 0.25");
    let v = flora.view();
    assert!((v.organic() - v.ledger.expected_organic()).abs() <= 1e-9 * v.organic().max(1.0), "the books close over the run");
}

/// **A saved and reloaded layer goes on as the unsaved one**: both knobs keep their
/// (non-default) values, and five seconds on every face holds the same phase, nectar and
/// fruit in both. Distinguishes a reload that re-cuts bunches under another square, drops
/// `bunch_handful`, or loses a bunch's place in its cycle.
#[test]
fn a_reloaded_layer_keeps_its_bunches_and_goes_on_the_same() {
    let mut w = world(16, false);
    let mut cfg = vines(30.0, 3);
    cfg.latticevine.bunch_handful = 2.5;
    let mut flora = Flora::new(cfg);
    let want: BTreeSet<Face> = (0..16).flat_map(|z| ROWS.map(move |y| wf(y, z))).collect();
    let (id, order) = plan(&mut flora, &w, wf(3, 0), &want, 1e4);
    cover_all(&mut flora, &w, id, &order);
    for _ in 0..ticks(3.0) {
        flora.step(&mut w);
    }
    let mut back = snapshot::decode_in_world(&snapshot::encode(&flora), &w).expect("the layer reads back");
    assert_eq!(back.config().latticevine.bunch_square, 3);
    assert_eq!(back.config().latticevine.bunch_handful, 2.5);
    assert_eq!(blooms(&back), blooms(&flora), "the same bunches after the reload");
    let mut w2 = w.clone();
    // Past the flower's end (2 s bud, 4 s flower), so the bunches have set fruit.
    for _ in 0..ticks(5.0) {
        flora.step(&mut w);
        back.step(&mut w2);
    }
    for f in &want {
        let (a, b) = (flora.view().cover.face(*f).copied().expect("covered"), back.view().cover.face(*f).copied().expect("covered"));
        assert_eq!((a.spur, a.nectar, a.fruit), (b.spur, b.nectar, b.fruit), "{f:?} goes on the same after the reload");
    }
    assert!(bunch_faces(&blooms(&flora)).iter().any(|f| flora.view().cover.face(*f).expect("covered").fruit > 0.0), "fixture: bunches set fruit");
}

/// **Two vines on one wall (blooms of mixed owners): a bloom's nectar does not depend much on
/// `bunch_square`** when each vine can pay for its own faces. Vine A covers one column of the
/// wall (8 faces, chosen as the column holding the most bunch spots), vine B the rest; A's
/// reserve pays 1.25 times its own faces' flowers, B's is ample. With a square of 1
/// every face opens its own flower; with a square of 4, each bloom's opening nectar should be
/// within a tenth of that. Distinguishes a bunch that bills its own vine for its bloom-mates'
/// faces (a small vine whose face holds a bunch cannot pay, and the bloom flowers short).
#[test]
fn a_mixed_owner_bloom_flowers_the_same_whatever_the_square() {
    let want: BTreeSet<Face> = (0..16).flat_map(|z| ROWS.map(move |y| wf(y, z))).collect();
    // A probe: where the bunches of this wall hang with a square of 4 (a function of the
    // cover, not of its owners).
    // A torus, so vine B reaches round the wall past A's column.
    let probe_bunches = {
        let mut w = world(16, true);
        let mut flora = Flora::new(vines(30.0, 4));
        let (id, order) = plan(&mut flora, &w, wf(3, 0), &want, 1e4);
        cover_all(&mut flora, &w, id, &order);
        flora.step(&mut w);
        bunch_faces(&blooms(&flora))
    };
    let col = (1..15u32).max_by_key(|&z| (probe_bunches.iter().filter(|f| f.z == z).count(), std::cmp::Reverse(z))).expect("a column");
    assert!(probe_bunches.iter().any(|f| f.z == col), "fixture: column {col} holds a bunch");
    let per_flower = vines(30.0, 4).latticevine.nectar_per_flower();
    let run = |square: u32| -> (BTreeMap<Face, f64>, BTreeMap<Face, Vec<Face>>, BTreeSet<Face>) {
        let mut w = world(16, true);
        let mut flora = Flora::new(vines(30.0, square));
        let a_faces: BTreeSet<Face> = want.iter().copied().filter(|f| f.z == col).collect();
        let b_faces: BTreeSet<Face> = want.difference(&a_faces).copied().collect();
        let (a, a_order) = plan(&mut flora, &w, wf(3, col), &a_faces, 1.25 * 8.0 * per_flower);
        cover_all(&mut flora, &w, a, &a_order);
        let b_first = wf(3, (col + 8) % 16);
        let (b, b_order) = plan(&mut flora, &w, b_first, &b_faces, 1e4);
        cover_all(&mut flora, &w, b, &b_order);
        assert_eq!(covered(&flora), want, "fixture: the two vines cover the wall");
        for _ in 0..ticks(2.0 + 1.0) {
            flora.step(&mut w);
        }
        let bl = blooms(&flora);
        let mut nectar: BTreeMap<Face, f64> = BTreeMap::new();
        let mut members: BTreeMap<Face, Vec<Face>> = BTreeMap::new();
        for (name, m) in &bl {
            for &(f, _) in m {
                *nectar.entry(*name).or_default() += flora.view().cover.face(f).expect("covered").nectar;
                members.entry(*name).or_default().push(f);
            }
        }
        (nectar, members, bunch_faces(&bl))
    };
    let (one, members, _) = run(1);
    let (four, members4, bunches4) = run(4);
    assert_eq!(members, members4, "fixture: the same blooms either way");
    assert_eq!(bunches4, probe_bunches, "fixture: the bunches hang where the probe's did, whoever owns the faces");
    let mixed = members.values().filter(|m| m.iter().any(|f| f.z == col) && m.iter().any(|f| f.z != col)).count();
    assert!(mixed >= 1, "fixture: a bloom of both vines");
    for (name, m) in &members {
        let full = m.len() as f64 * per_flower;
        assert!((one[name] - full).abs() <= 1e-9 * full, "fixture, square 1: bloom {name:?} opens every face's flower: {} of {full}", one[name]);
        assert!(
            four[name] >= 0.9 * one[name],
            "square 4: bloom {name:?} ({} faces, {} of them vine A's) opens {:.3e} of nectar against {:.3e} face by face",
            m.len(),
            m.iter().filter(|f| f.z == col).count(),
            four[name],
            one[name]
        );
    }
}

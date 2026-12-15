//! **POLLINATION-2-TESTS: vine blooms of about 30 faces** (Wrysk 2026-10-22: "vine flowers
//! open in clusters. One bloom spans about 30 faces and one sip pollinates the cluster"),
//! written independently of the implementer's tests from the requirements:
//!
//! 1. a bloom holds about `faces_per_bloom` covered faces of one direction whatever the
//!    coverage density; 0 means every face is its own bloom;
//! 2. blooms are stable while vines grow: covering or clearing one face changes a bounded
//!    handful of faces' blooms near it, never blooms in another root cube, and the blooms kept
//!    face by face are always what a fresh grouping of the same cover gives;
//! 3. one bloom is one flower: its faces start together and one visit pollinates them all,
//!    booked once;
//! 4. faces of different directions or different root cubes never share or shape each other's
//!    blooms, across the x-wrap seam too.
//!
//! Every fixture sets `faces_per_bloom` and `bloom_span_m` explicitly; no shipped value is
//! asserted. "About the target" is read as: no bloom holds more than twice the target, and the
//! bloom an average face sits in holds between half and one and a half times the target.

use std::collections::{BTreeMap, BTreeSet};

use cubarium_voxel::weather::DayClock;
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, DT, Material, World};
use cubarium_voxel_flora::{Face, FaceDir, Flora, FloraConfig, Site, SpurPhase, VineSeed, snapshot};

/// A wet soil plain `w × h × d` at 0.25 m (soil `y` 1..=2, at field capacity), the day clock
/// held at noon, and rock at `cells`.
fn plain(w: u32, h: u32, d: u32, cells: impl IntoIterator<Item = (i64, u32, u32)>) -> World {
    let mut world = World::empty(VoxelConfig {
        width: w,
        height: h,
        depth: d,
        voxel_m: 0.25,
        seed: 7,
        day: DayClock { start_hour: 12.0, ..DayClock::default() },
        soil_hold_deg: 0.0, ..VoxelConfig::default()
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
    for (x, y, z) in cells {
        world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Rock });
    }
    world
}

/// A one-voxel-thick rock wall at `x = 6`, `y` 1..=`top`, across `z` 0..`d`, in a plain 12
/// wide and `top + 4` tall.
fn wall_world(top: u32, d: u32) -> World {
    plain(12, top + 4, d, (0..d).flat_map(move |z| (1..=top).map(move |y| (6, y, z))))
}

/// A plant layer cutting blooms of about `target` faces from root cubes `span_m` wide; vines
/// that never spread, drink or bud sisters, flowering half the time.
fn layer(target: f64, span_m: f64) -> Flora {
    let mut c = FloraConfig::default();
    c.step_every = 1;
    let v = &mut c.latticevine;
    v.faces_per_bloom = target;
    v.bloom_span_m = span_m;
    // FRUIT-BUNCH: every face a bunch of its own (a square of one face), as before bunches:
    // this file is about the spur clock and the blooms, not where bunches hang
    // (`vine_bunch.rs` is).
    v.bunch_square = 1;
    v.spread_cost = 1e12;
    v.sister_cost = 1e12;
    v.transpiration_m3_per_s = 0.0;
    v.spur_share = 0.5;
    Flora::new(c)
}

/// West (`NegX`) face of the wall at `(y, z)`.
fn west(y: u32, z: u32) -> Face {
    Face::new(6, y, z, FaceDir::NegX)
}

/// Root one vine at the foot of `first` (a side face at `y = 3`) and cover `faces` with it.
/// The faces are tried in the order given, pass after pass, until all are covered (each must
/// touch one already covered, so the order given is the order they are first reachable in).
fn grow(flora: &mut Flora, world: &World, first: Face, faces: &[Face]) {
    let (fx, fy, fz) = match first.dir {
        FaceDir::NegX => (first.x as i64 - 1, first.y, first.z),
        FaceDir::PosX => (first.x as i64 + 1, first.y, first.z),
        FaceDir::NegZ => (first.x as i64, first.y, first.z - 1),
        FaceDir::PosZ => (first.x as i64, first.y, first.z + 1),
        FaceDir::Down => unreachable!("fixtures root side faces"),
    };
    let w = i64::from(world.config().width);
    let root = Site { x: fx.rem_euclid(w) as u32, y: fy - 1, z: fz };
    let id = flora.seed_vine(world, VineSeed { root, first, reserve: 1e4, lineage: None }).expect("fixture: the vine roots");
    let mut pending: Vec<Face> = faces.iter().copied().filter(|&f| f != first).collect();
    while !pending.is_empty() {
        let before = pending.len();
        pending.retain(|&f| !flora.cover_face(world, id, f, 1.0));
        assert!(pending.len() < before, "fixture: {} faces unreachable, e.g. {:?}", pending.len(), pending[0]);
    }
}

/// The faces by bloom name.
fn blooms(flora: &Flora, faces: &[Face]) -> BTreeMap<Face, Vec<Face>> {
    let mut out: BTreeMap<Face, Vec<Face>> = BTreeMap::new();
    for &f in faces {
        out.entry(flora.view().cover.bloom_of(f)).or_default().push(f);
    }
    out
}

/// Each face's bloom name.
fn names(flora: &Flora, faces: &[Face]) -> BTreeMap<Face, Face> {
    faces.iter().map(|&f| (f, flora.view().cover.bloom_of(f))).collect()
}

/// The bloom size the average face sits in (`Σ n² / Σ n`) and the largest bloom.
fn face_mean_and_max(flora: &Flora, faces: &[Face]) -> (f64, usize) {
    let sizes: Vec<usize> = blooms(flora, faces).values().map(Vec::len).collect();
    let n: usize = sizes.iter().sum();
    let mean = sizes.iter().map(|&k| (k * k) as f64).sum::<f64>() / n as f64;
    (mean, sizes.into_iter().max().unwrap_or(0))
}

/// A fresh grouping of the same cover: the layer saved and read back (the blooms are never
/// saved), its indexes rebuilt by a call that needs them (a visit to a face not in flower,
/// which books nothing).
fn fresh_cut(flora: &Flora, any_face: Face) -> Flora {
    let mut back = snapshot::decode(&snapshot::encode(flora)).expect("the layer reads back");
    assert!(!back.visit_face(any_face), "fixture: no face is in flower, so the visit books nothing");
    back
}

/// A west-face cover on a 32 × 32 patch of the wall (`y` 3..=34, `z` 0..32): the bottom row
/// and every `every`-th column (every column: the full wall). The bottom row first, then
/// column by column upwards, so [`grow`] covers it in one pass.
fn stripes(every: u32) -> Vec<Face> {
    let mut out: Vec<Face> = (0..32).map(|z| west(3, z)).collect();
    for z in (0..32).filter(|z| z % every == 0) {
        out.extend((4..=34).map(|y| west(y, z)));
    }
    out
}

/// **Blooms hold about the target whatever the density.** One root cube (16 m: 64 voxels)
/// holds the whole 32 × 32 wall, covered fully (1,024 faces), in stripes every 3rd column
/// (about 1/3) and every 7th (about 1/6, the census's thin cover). At a target of 30 every
/// cover cuts into blooms of about 30 — a fixed cube sized for the full wall would give the
/// thin stripes blooms of a handful of faces, a cube sized for thin cover far more than 30 on
/// the full wall. At a target of 12 the same covers give blooms of about 12: the knob, not a
/// built-in number, sets the size.
#[test]
fn blooms_hold_about_the_target_whatever_the_cover_density() {
    let world = wall_world(36, 34);
    for target in [30.0, 12.0] {
        for every in [1, 3, 7] {
            let cover = stripes(every);
            let mut flora = layer(target, 16.0);
            assert_eq!(flora.config().vine_bloom_shape().root, 64, "fixture: one root cube holds the wall");
            grow(&mut flora, &world, west(3, 0), &cover);
            let (mean, max) = face_mean_and_max(&flora, &cover);
            let label = format!("target {target}, a column in {every} ({} faces)", cover.len());
            assert!(max as f64 <= 2.0 * target, "{label}: a bloom of {max} faces, over twice the target");
            assert!(
                (0.5 * target..=1.5 * target).contains(&mean),
                "{label}: the average face's bloom holds {mean:.1}, not about the target"
            );
        }
    }
    // 0 is off: every face its own bloom, on the full wall.
    let cover = stripes(1);
    let mut flora = layer(0.0, 16.0);
    grow(&mut flora, &world, west(3, 0), &cover);
    assert!(cover.iter().all(|&f| flora.view().cover.bloom_of(f) == f), "target 0: every face names its own bloom");
}

/// **A small isolated patch is one smaller bloom, even beside a big cover in its root cube.**
/// A patch of 19 faces (a 4 × 4 square on a 3-face stalk from its own root; well under the
/// target 30) stands alone four bare columns from a fully covered block of the same wall
/// (6 columns × 13 rows, 78 faces), both in one 16-voxel root cube. The patch, touching no
/// other cover, is one bloom holding none of the block's faces. It sits across the root
/// cube's middle row (`y` 6..=9 around 8), where a cut fixed in space would part it.
#[test]
fn a_small_isolated_patch_is_one_bloom_even_beside_a_big_cover() {
    let world = wall_world(18, 16);
    let mut flora = layer(30.0, 4.0);
    assert_eq!(flora.config().vine_bloom_shape().root, 16, "fixture: a 16-voxel root cube");
    let block: Vec<Face> = (3..=15).flat_map(|y| (0..6).map(move |z| west(y, z))).collect();
    let mut block_cover: Vec<Face> = (0..6).map(|z| west(3, z)).collect();
    block_cover.extend(block.iter().copied().filter(|f| f.y > 3));
    grow(&mut flora, &world, west(3, 0), &block_cover);
    // The patch: rows 6..=9 of columns 10..=13 on a stalk of column 10 (rows 3..=5), its own
    // vine; columns 6..=9 bare.
    let mut patch: Vec<Face> = (3..=5).map(|y| west(y, 10)).collect();
    patch.extend((6..=9).flat_map(|y| (10..=13).map(move |z| west(y, z))));
    grow(&mut flora, &world, west(3, 10), &patch);
    let all: Vec<Face> = block_cover.iter().chain(&patch).copied().collect();
    let by_bloom = blooms(&flora, &all);
    let patch_blooms: BTreeSet<Face> = patch.iter().map(|&f| flora.view().cover.bloom_of(f)).collect();
    assert_eq!(patch_blooms.len(), 1, "the isolated patch is one bloom: {patch_blooms:?}");
    let b = *patch_blooms.iter().next().unwrap();
    assert_eq!(by_bloom[&b].len(), patch.len(), "the patch's bloom holds the patch and nothing else");
}

/// A full wall of two root cubes (8 m: 32 voxels; `y` 3..=30, `z` 0..64) with a hole of 8 × 8
/// faces left bare in the first (`y` 10..=17, `z` 8..=15), and the bottom row's odd columns of
/// the first cube held by one-face vines of their own (so clearing such a vine clears one
/// face). The main vine's faces, the one-face vines' faces, the hole.
fn holed_wall(flora: &mut Flora, world: &World) -> (Vec<Face>, Vec<Face>, Vec<Face>) {
    let hole: Vec<Face> = (10..=17).flat_map(|y| (8..=15).map(move |z| west(y, z))).collect();
    let singles: Vec<Face> = (1..32).step_by(2).map(|z| west(3, z)).collect();
    let mut main: Vec<Face> = (0..64).filter(|z| z % 2 == 0 || *z >= 32).map(|z| west(3, z)).collect();
    for y in 4..=30 {
        for z in 0..64 {
            if !hole.contains(&west(y, z)) {
                main.push(west(y, z));
            }
        }
    }
    grow(flora, world, west(3, 0), &main);
    for &f in &singles {
        grow(flora, world, f, &[f]);
    }
    (main, singles, hole)
}

/// **Covering or clearing one face changes few blooms, all near it, and never another root
/// cube's; and the blooms kept face by face are a fresh cut's.** On [`holed_wall`] at a target
/// of 30, one face at a time: the hole is covered (row by row), the bottom row's single-face
/// vines are cleared, and then three rows of an 8 × 8 block (`y` 16..=18, `z` 16..=23, 24
/// faces) are cleared by taking their rock away (the plants' step drops a face whose rock is
/// gone), thinning that block from 64 faces — about two blooms — to 40, about one. After every
/// step:
/// - no face of the second root cube changes bloom (distant blooms are never reshuffled);
/// - at most twice the target faces change bloom (the faces of the one or two blooms around
///   the changed face, not a re-cut of the whole cube of ~800 faces);
/// - every face's bloom is what a fresh grouping of the same cover gives (the kept cut has not
///   drifted, whichever order the faces came and went in).
#[test]
fn covering_or_clearing_one_face_changes_only_blooms_near_it() {
    let mut world = wall_world(32, 64);
    let mut flora = layer(30.0, 8.0);
    assert_eq!(flora.config().vine_bloom_shape().root, 32, "fixture: 32-voxel root cubes, two along the wall");
    let (main, singles, hole) = holed_wall(&mut flora, &world);
    let main_id = flora.view().cover.face(west(3, 0)).expect("covered").owner;
    let mut covered: Vec<Face> = main.iter().chain(&singles).copied().collect();
    let far: Vec<Face> = covered.iter().copied().filter(|f| f.z >= 32).collect();
    assert!(far.len() > 500, "fixture: the second root cube holds a big cover");
    let far_names = names(&flora, &far);
    let target = 30.0;
    let check = |flora: &Flora, before: &BTreeMap<Face, Face>, covered: &[Face], what: &str| {
        assert_eq!(names(flora, &far), far_names, "{what}: a bloom in the other root cube changed");
        let now = names(flora, covered);
        let changed = before.iter().filter(|(f, b)| now.get(f).is_some_and(|n| n != *b)).count();
        assert!(changed as f64 <= 2.0 * target, "{what}: {changed} faces changed bloom");
        let fresh = fresh_cut(flora, covered[0]);
        let mismatch: Vec<&Face> = covered.iter().filter(|&&f| fresh.view().cover.bloom_of(f) != now[&f]).collect();
        assert!(mismatch.is_empty(), "{what}: {} faces named otherwise than a fresh cut, e.g. {:?}", mismatch.len(), mismatch[0]);
    };
    for &f in &hole {
        let before = names(&flora, &covered);
        assert!(flora.cover_face(&world, main_id, f, 1.0), "fixture: cover {f:?}");
        covered.push(f);
        check(&flora, &before, &covered, &format!("after covering {f:?}"));
    }
    for &f in &singles {
        let before = names(&flora, &covered);
        let root = Site { x: 5, y: 2, z: f.z };
        assert_eq!(flora.clear_vines_at(root), 1, "fixture: the single-face vine at {root:?} cleared");
        covered.retain(|&c| c != f);
        assert!(flora.view().cover.face(f).is_none(), "fixture: {f:?} cleared");
        check(&flora, &before, &covered, &format!("after clearing {f:?}"));
    }
    let block_names = |flora: &Flora| -> BTreeSet<Face> {
        (16..=23).flat_map(|y| (16..=23).map(move |z| west(y, z))).filter_map(|f| flora.view().cover.face(f).map(|_| flora.view().cover.bloom_of(f))).collect()
    };
    assert!(block_names(&flora).len() >= 2, "fixture: the full block holds more than one bloom");
    for f in (16..=18).flat_map(|y| (16..=23).map(move |z| west(y, z))) {
        let before = names(&flora, &covered);
        world.apply(WorldCommand::SetMaterial { x: 6, y: f.y, z: f.z, material: Material::Air });
        flora.step(&mut world);
        covered.retain(|&c| c != f);
        assert!(flora.view().cover.face(f).is_none(), "fixture: {f:?} dropped with its rock");
        assert_eq!(flora.view().cover.face_count(), covered.len(), "fixture: only {f:?} dropped");
        check(&flora, &before, &covered, &format!("after clearing {f:?} by its rock"));
    }
    assert_eq!(block_names(&flora).len(), 1, "fixture: the thinned block (40 faces) is one bloom");
}

/// **The blooms are a function of the cover alone.** The same 3-in-a-column stripes covered
/// bottom row first and, on a second layer, top rows first (the reverse order, reached pass by
/// pass) name every face's bloom alike, and alike to a fresh grouping read back from a save.
#[test]
fn the_same_cover_grown_in_another_order_has_the_same_blooms() {
    let world = wall_world(36, 34);
    let cover = stripes(3);
    let mut forward = layer(30.0, 16.0);
    grow(&mut forward, &world, west(3, 0), &cover);
    let mut reverse = layer(30.0, 16.0);
    let mut backwards = cover.clone();
    backwards.reverse();
    grow(&mut reverse, &world, west(3, 0), &backwards);
    let want = names(&forward, &cover);
    assert!(blooms(&forward, &cover).len() >= 5, "fixture: several blooms");
    assert_eq!(names(&reverse, &cover), want, "grown in reverse order");
    assert_eq!(names(&fresh_cut(&forward, cover[0]), &cover), want, "a fresh cut of the same cover");
}

/// **One visit pollinates every face of a wide, thin bloom and is booked once.** On the
/// thin stripes (a column in 7) at a target of 30, blooms reach across more than one stripe
/// and more than six voxels — wider than the cube the census found. With every face in
/// flower, a visit to the member farthest from the bloom's name counts once on every face of
/// that bloom, on no face outside it, and the plant layer books one visit.
#[test]
fn one_visit_pollinates_every_face_of_a_wide_thin_bloom_once() {
    let world = wall_world(36, 34);
    let cover = stripes(7);
    let mut flora = layer(30.0, 16.0);
    grow(&mut flora, &world, west(3, 0), &cover);
    for &f in &cover {
        assert!(flora.set_spur(f, SpurPhase::Flower, 1e-3), "fixture: a flower on {f:?}");
    }
    let by_bloom = blooms(&flora, &cover);
    let span = |m: &[Face]| {
        let (ys, zs): (Vec<u32>, Vec<u32>) = m.iter().map(|f| (f.y, f.z)).unzip();
        (ys.iter().max().unwrap() - ys.iter().min().unwrap()).max(zs.iter().max().unwrap() - zs.iter().min().unwrap())
    };
    let (name, members) = by_bloom
        .iter()
        .filter(|(_, m)| span(m) > 6 && m.iter().map(|f| f.z).collect::<BTreeSet<_>>().len() >= 2)
        .max_by_key(|(_, m)| m.len())
        .expect("fixture: a bloom over two stripes wider than six voxels");
    let target = *members.iter().max_by_key(|f| f.y.abs_diff(name.y) + f.z.abs_diff(name.z)).unwrap();
    let v0 = flora.view().ledger.flower_visits[1];
    assert!(flora.visit_face(target), "a visit to a face in flower is booked");
    assert_eq!(flora.view().ledger.flower_visits[1], v0 + 1, "the bloom's visit booked once");
    for &f in &cover {
        let visits = flora.view().cover.face(f).expect("covered").visits;
        let want = u32::from(members.contains(&f));
        assert_eq!(u32::from(visits), want, "{f:?} ({} the visited bloom of {})", if want == 1 { "in" } else { "outside" }, members.len());
    }
}

/// **The faces of a wide bloom open together.** On the thin stripes at a target of 30,
/// stepped until a face first flowers: every face of each bloom then in flower is in flower
/// (they budded on one tick), and not every bloom is (each keeps its own time).
#[test]
fn the_faces_of_a_wide_bloom_open_on_the_same_tick() {
    let mut world = wall_world(36, 34);
    let cover = stripes(7);
    let mut flora = layer(30.0, 16.0);
    grow(&mut flora, &world, west(3, 0), &cover);
    let by_bloom = blooms(&flora, &cover);
    assert!(by_bloom.len() >= 3, "fixture: several blooms");
    let cap_s = 4.0 * flora.config().latticevine.spur_cycle_s();
    let in_flower = |flora: &Flora, f: Face| flora.view().cover.face(f).expect("covered").spur == SpurPhase::Flower;
    let mut ticks = 0;
    while !cover.iter().any(|&f| in_flower(&flora, f)) {
        assert!((ticks as f64) * DT < cap_s, "no face flowered within {cap_s} s");
        flora.step(&mut world);
        ticks += 1;
    }
    let mut open = 0;
    for (b, members) in &by_bloom {
        let n = members.iter().filter(|&&f| in_flower(&flora, f)).count();
        assert!(n == 0 || n == members.len(), "the bloom at {b:?}: {n} of {} faces in flower", members.len());
        open += usize::from(n > 0);
    }
    assert!(open < by_bloom.len(), "every bloom opened on one tick: blooms not apart");
}

/// **Faces of different directions neither share nor shape each other's blooms.** The wall is
/// one voxel thick, so its east (`PosX`) and west faces have the same voxels. With the west
/// face fully covered (16 × 16) the west blooms are the same whether or not the east face is
/// covered too, and no bloom name is shared by an east and a west face.
#[test]
fn the_two_sides_of_a_thin_wall_never_share_or_shape_blooms() {
    let world = wall_world(20, 16);
    let west_cover: Vec<Face> = (3..=18).flat_map(|y| (0..16).map(move |z| west(y, z))).collect();
    let east_cover: Vec<Face> = west_cover.iter().map(|f| Face::new(6, f.y, f.z, FaceDir::PosX)).collect();
    let mut alone = layer(30.0, 8.0);
    grow(&mut alone, &world, west(3, 0), &west_cover);
    let mut both = layer(30.0, 8.0);
    grow(&mut both, &world, west(3, 0), &west_cover);
    grow(&mut both, &world, east_cover[0], &east_cover);
    assert!(blooms(&alone, &west_cover).len() >= 4, "fixture: the west face cut into several blooms");
    assert_eq!(names(&both, &west_cover), names(&alone, &west_cover), "the east cover reshaped the west blooms");
    let west_names: BTreeSet<Face> = names(&both, &west_cover).into_values().collect();
    let east_names: BTreeSet<Face> = names(&both, &east_cover).into_values().collect();
    assert!(west_names.is_disjoint(&east_names), "an east and a west face share a bloom");
    let (_, max) = face_mean_and_max(&both, &east_cover);
    assert!(max as f64 <= 2.0 * 30.0, "the east blooms hold about the target: {max}");
}

/// **The x-wrap seam parts root cubes and nothing else.** A world 12 wide with 8-voxel root
/// cubes (2 m): the cube from `x = 8` is cut short by the seam. A south-facing (`NegZ`) wall
/// along `x` carries one 30-face patch across the seam (`x` 9..=11 and 0..=2, rows 3..=7),
/// grown by one vine across it. The halves either side of the seam are in different root
/// cubes, so they never share a bloom; each half alone in its cube (15 faces, under the
/// target 30) is one bloom — the short cube is not split by the seam.
#[test]
fn the_seam_parts_root_cubes_and_keeps_each_side_whole() {
    let world = plain(12, 14, 12, (0..12).flat_map(|x| (1..=10).map(move |y| (x, y, 6))));
    let mut flora = layer(30.0, 2.0);
    assert_eq!(flora.config().vine_bloom_shape().root, 8, "fixture: 8-voxel root cubes");
    let south = |x: u32, y: u32| Face::new(x, y, 6, FaceDir::NegZ);
    let xs = [9u32, 10, 11, 0, 1, 2];
    let mut patch: Vec<Face> = xs.iter().map(|&x| south(x, 3)).collect();
    patch.extend((4..=7).flat_map(|y| xs.iter().map(move |&x| south(x, y))));
    grow(&mut flora, &world, south(9, 3), &patch);
    let east_of_seam: BTreeSet<Face> = patch.iter().filter(|f| f.x >= 8).map(|&f| flora.view().cover.bloom_of(f)).collect();
    let west_of_seam: BTreeSet<Face> = patch.iter().filter(|f| f.x < 8).map(|&f| flora.view().cover.bloom_of(f)).collect();
    assert_eq!(east_of_seam.len(), 1, "the side in the short cube is one bloom: {east_of_seam:?}");
    assert_eq!(west_of_seam.len(), 1, "the side from x = 0 is one bloom: {west_of_seam:?}");
    assert!(east_of_seam.is_disjoint(&west_of_seam), "a bloom crosses the seam between root cubes");
}

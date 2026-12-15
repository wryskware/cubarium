//! **TICK-TAIL-2, independent pass: the two-pass vine reads and the sharded stand index answer
//! as main's scans when the covered faces and the stands split into several runs** (mounted in
//! `colony`).
//!
//! The round-1 tests (`tick_tail_colony_indep_tests`) hold a few hundred faces and stands, so
//! the new first pass (runs of 16,384 faces, of 8,192 stands) never splits there. Here 34,048
//! covered faces of four vines are covered round-robin, so every vine's faces run through
//! storage from end to end and across the cut between two runs, and 20,000 stands carry ids
//! repeated within a run and across runs.
//!
//! References (main's b1c49ba61 meaning, written as slow scans): per vine, over
//! `cover.iter()` (storage order): its face count, `Σ leafiness.max(0)` folded from 0, any face
//! in fruit, any face leafy (> 0), `Σ leafiness × leaf_mass` over the leafy faces folded from 0;
//! per stand id, its first place in `stands` and whether any stand of that id holds reserve.
//! Floats by their bits.

use super::*;
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::{Command as FloraCommand, Face, FaceDir, FloraConfig, Species as Plant, SpurPhase, VineSeed};

const WALL: u32 = 4;
const DEPTH: u32 = 128;
const HEIGHT: u32 = 140;
const TOP_ROW: u32 = 135;

/// fixture: soil rows 1–2, a rock wall at x 4 up to row 138, a world 8 wide.
fn world() -> World {
    let mut w = World::empty(VoxelConfig {
        width: 8,
        height: HEIGHT,
        depth: DEPTH,
        voxel_m: 0.25,
        seed: 7,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        soil_hold_deg: 0.0,
        ..VoxelConfig::default()
    });
    for z in 0..DEPTH {
        for x in 0..8_i64 {
            for y in 1..=2 {
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
        for y in 1..=HEIGHT - 2 {
            w.apply(WorldCommand::SetMaterial { x: i64::from(WALL), y, z, material: Material::Rock });
        }
    }
    w
}

/// Order-sensitive leafiness, with bare faces among them.
fn leafiness(k: usize) -> f64 {
    if k % 9 == 4 { 0.0 } else { ((k as f64) * 0.618_033_988_7 + 0.0137).fract().max(1e-3) }
}

/// fixture: four vines, two on each side of the wall, each over half the rows of z, covered
/// one face of each in turn so their faces interleave through the whole of storage.
fn flora(world: &World) -> (Flora, Vec<VineId>) {
    let mut flora = Flora::new(FloraConfig::default());
    let mut plans: Vec<(VineId, Vec<Face>)> = Vec::new();
    for (dir, root_x) in [(FaceDir::NegX, WALL - 1), (FaceDir::PosX, WALL + 1)] {
        for zs in [0..DEPTH / 2, DEPTH / 2..DEPTH] {
            let first = Face::new(WALL, 3, zs.start, dir);
            let id = flora.seed_vine(world, VineSeed { root: Site { x: root_x, y: 2, z: zs.start }, first, reserve: 50.0, lineage: None }).expect("fixture: a vine");
            let faces: Vec<Face> = zs.flat_map(|z| (3..=TOP_ROW).map(move |y| Face::new(WALL, y, z, dir))).filter(|&f| f != first).collect();
            plans.push((id, faces));
        }
    }
    let longest = plans.iter().map(|p| p.1.len()).max().unwrap_or(0);
    let mut k = 0;
    for step in 0..longest {
        for (id, faces) in &plans {
            if let Some(&f) = faces.get(step) {
                assert!(flora.cover_face(world, *id, f, leafiness(k)), "fixture: cover {f:?}");
                if k % 11 == 3 {
                    assert!(flora.set_spur(f, SpurPhase::Fruit, 1e-3), "fixture: fruit");
                }
                k += 1;
            }
        }
    }
    (flora, plans.into_iter().map(|p| p.0).collect())
}

type Read = (usize, u64, bool, bool, u64);

fn ref_reads(fv: &FloraView<'_>) -> BTreeMap<VineId, Read> {
    let leaf_mass = fv.config.latticevine.leaf_mass;
    let mut out: BTreeMap<VineId, (usize, f64, bool, bool, f64)> = BTreeMap::new();
    for f in fv.cover.iter() {
        let e = out.entry(f.owner).or_insert((0, 0.0, false, false, 0.0));
        e.0 += 1;
        e.1 += f.leafiness.max(0.0);
        e.2 |= f.fruit > 0.0;
        if f.leafiness > 0.0 {
            e.3 = true;
            e.4 += f.leafiness * leaf_mass;
        }
    }
    out.into_iter().map(|(id, e)| (id, (e.0, e.1.to_bits(), e.2, e.3, e.4.to_bits()))).collect()
}

fn got_reads(vines: &rustc_hash::FxHashMap<VineId, VineRead>) -> BTreeMap<VineId, Read> {
    vines.iter().map(|(&id, v)| (id, (v.faces, v.leafiness.to_bits(), v.fruit, v.leafy, v.leaf.to_bits()))).collect()
}

#[test]
fn the_vine_reads_are_the_storage_order_scan_across_runs_at_any_share_and_thread_count() {
    let world = world();
    let (flora, ids) = flora(&world);
    let fv = flora.view();
    let n = fv.cover.face_count();
    assert!(n >= 2 * FACES_PER_JOB, "fixture: {n} faces split into two runs or more");
    let want = ref_reads(&fv);
    assert_eq!(want.len(), 4, "fixture: four vines");

    // The fixture is order-sensitive where it matters: some vine's leafiness summed with the two
    // runs swapped differs in its bits from the storage-order sum.
    let cut = crate::par::ranges(n, 2, FACES_PER_JOB)[0].end;
    let swapped = |id: VineId| {
        let faces: Vec<&cubarium_voxel_flora::CoveredFace> = fv.cover.iter().collect();
        faces[cut..].iter().chain(&faces[..cut]).filter(|f| f.owner == id).fold(0.0, |s, f| s + f.leafiness.max(0.0))
    };
    assert!(ids.iter().any(|&id| swapped(id).to_bits() != want[&id].1), "fixture: a sum that depends on run order");
    assert!(ids.iter().all(|&id| fv.cover.iter().take(cut).any(|f| f.owner == id) && fv.cover.iter().skip(cut).any(|f| f.owner == id)), "fixture: every vine on both sides of the cut");

    for threads in [1, 2, 3, 8] {
        for parts in [1, 2, 3, 4, 7, 64] {
            assert_eq!(got_reads(&vine_reads_in(&fv, parts, threads)), want, "{parts} shares, {threads} threads");
        }
        // The colony phase's own entry (vine_leaf's pass): its share count from the thread count.
        assert_eq!(got_reads(&vine_reads(&fv, threads)), want, "vine_reads at {threads} threads");
    }
    let leaf: BTreeMap<VineId, u64> = vine_leaf(&fv).into_iter().map(|(k, x)| (k, x.to_bits())).collect();
    let want_leaf: BTreeMap<VineId, u64> = want.iter().filter(|(_, r)| r.3).map(|(&k, r)| (k, r.4)).collect();
    assert_eq!(leaf, want_leaf, "vine_leaf");

    // More shares than faces: a one-face vine alone.
    let small_world = world;
    let mut small = Flora::new(FloraConfig::default());
    small.seed_vine(&small_world, VineSeed { root: Site { x: WALL - 1, y: 2, z: 5 }, first: Face::new(WALL, 3, 5, FaceDir::NegX), reserve: 1.0, lineage: None }).expect("fixture: a one-face vine");
    let sv = small.view();
    for threads in [1, 8] {
        assert_eq!(got_reads(&vine_reads_in(&sv, 100, threads)), ref_reads(&sv), "100 shares, one face, {threads} threads");
    }
}

/// Main's stand index: first place and any reserve, by id.
fn ref_stands(stands: &[cubarium_voxel_flora::Stand]) -> BTreeMap<u64, (usize, bool)> {
    let mut out: BTreeMap<u64, (usize, bool)> = BTreeMap::new();
    for (k, s) in stands.iter().enumerate() {
        out.entry(s.id).or_insert((k, false)).1 |= s.reserve > 0.0;
    }
    out
}

#[test]
fn the_stand_index_keeps_each_ids_first_place_across_runs_at_any_thread_count() {
    // A small world for one crowned vaulttree, the stand every fixture stand copies.
    let mut w = World::empty(VoxelConfig { width: 16, height: 12, depth: 16, voxel_m: 0.25, seed: 7, day: DayClock { mode: DayMode::Off, ..DayClock::default() }, soil_hold_deg: 0.0, ..VoxelConfig::default() });
    for z in 0..16 {
        for x in 0..16_i64 {
            for y in 1..=2 {
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    let mut flora = Flora::new(FloraConfig::default());
    let wood = flora.config().species(Plant::Vaulttree).wood_max;
    assert!(flora.apply(&w, FloraCommand::Seed { x: 8, z: 8, species: Plant::Vaulttree, wood }), "fixture: a vaulttree");
    let fv = flora.view();
    let template = *fv.stands.first().expect("fixture: a stand");
    // 20,000 stands (two runs of 10,000 at 2 threads and more): ids `k % 12,000`, so ids below
    // 8,000 sit once in each run; stands 300..400 repeat ids 0..100 inside the first run.
    // Every seventh holds reserve (so a twin 12,000 on may hold it where the first does not); foliage differs by place, so the first place is visible in
    // the foliage fraction too.
    let stands: Vec<cubarium_voxel_flora::Stand> = (0..20_000usize)
        .map(|k| {
            let id = if (300..400).contains(&k) { (k - 300) as u64 } else { (k % 12_000) as u64 };
            let mut s = template;
            s.id = id;
            s.reserve = if k % 7 == 0 { 0.25 } else { 0.0 };
            s.foliage = template.foliage * (0.5 + (k % 17) as f64 / 40.0);
            s
        })
        .collect();
    assert!(stands.len() >= 2 * STANDS_PER_JOB, "fixture: two runs");
    let want = ref_stands(&stands);
    let fixture = FloraView { stands: (&stands).into(), ..fv };
    // The fixture's cases: an id first in run 1 with its repeat in run 2 where only the repeat
    // holds reserve; an id three times over.
    assert!(want.iter().any(|(&id, &(k, r))| k < 10_000 && r && stands[k].reserve == 0.0 && id < 8_000), "fixture: reserve only on a later twin");
    let mut ids: Vec<u64> = want.keys().copied().collect();
    ids.push(12_345_678);
    for threads in [1, 2, 3, 8] {
        let shards = stand_reads(&fixture, threads);
        let reads = HostReads { vines: Default::default(), stands: shards };
        for &id in &ids {
            assert_eq!(reads.stand(id), want.get(&id).copied(), "stand id {id} at {threads} threads");
        }
        // And through the pass the colony phase builds (any share count).
        for parts in [1, 4] {
            let pass = HostReads::of_in(&fixture, parts, threads);
            for &id in ids.iter().step_by(37).chain([&0, &99, &7_999, &8_000, &11_999]) {
                assert_eq!(pass.stand(id), want.get(&id).copied(), "stand id {id}, {parts} shares, {threads} threads");
                let host = LarvaHost::Stand(id);
                let want_fraction = want.get(&id).and_then(|&(k, _)| {
                    let s = &stands[k];
                    let cap = fixture.config.species(s.species).alpha * s.wood.max(0.0);
                    (cap > 0.0).then(|| (s.foliage.max(0.0) / cap).max(0.0))
                });
                assert_eq!(pass.foliage_fraction(&fixture, host).map(f64::to_bits), want_fraction.map(f64::to_bits), "stand id {id}'s foliage, {parts} shares, {threads} threads");
                assert_eq!(pass.topup(host), want.get(&id).is_some_and(|w| w.1), "stand id {id}'s top-up, {parts} shares, {threads} threads");
            }
        }
    }
    // No stands at all.
    let none = FloraView { stands: (&[]).into(), ..fv };
    for threads in [1, 8] {
        let reads = HostReads { vines: Default::default(), stands: stand_reads(&none, threads) };
        assert_eq!(reads.stand(0), None, "no stands at {threads} threads");
    }
}

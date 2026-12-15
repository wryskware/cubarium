//! **TICK-TAIL: the colony scene's reads, gathered once, answer as the scans they replace.**
//!
//! The colony phase's samples read each host's plant through [`HostReads`] (one pass over the
//! covered faces and the stands, split over jobs by vine id) and each colony's hosts through
//! [`held_on_pool`] (the territory rule host by host on the pool). The oracles are the code they
//! replaced, still in this module: [`foliage_fraction`], [`vine_leaf`], the top-up channel's two
//! `any` scans (written out below as they stood), and [`held_by`] over [`territories`] walked in
//! host order. Every number is compared to the bit, at several job and thread counts. Fixture
//! values are labelled `fixture:`; no tuned number is asserted.

use super::*;
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::{Command as FloraCommand, Face, FaceDir, FloraConfig, Species as Plant, SpurPhase, VineSeed};

const V: f64 = 0.25;
/// fixture: the rock walls the vines climb, one vine pair per wall.
const WALLS: [u32; 3] = [6, 14, 22];

fn world() -> World {
    let mut w = World::empty(VoxelConfig {
        width: 32,
        height: 16,
        depth: 16,
        voxel_m: V,
        seed: 7,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        soil_hold_deg: 0.0,
        ..VoxelConfig::default()
    });
    let c = w.config().clone();
    let m = cubarium_voxel::Materials::DEFAULT;
    let cap = m.pore_capacity(Material::Soil) * c.voxel_volume();
    let fc = m.field_capacity(Material::Soil);
    for z in 0..c.depth {
        for x in 0..i64::from(c.width) {
            for y in 1..=2 {
                w.apply(WorldCommand::AddWater { x, y, z, volume_m3: fc * cap });
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
        for &wx in &WALLS {
            for y in 1..=12 {
                w.apply(WorldCommand::SetMaterial { x: i64::from(wx), y, z, material: Material::Rock });
            }
        }
    }
    w
}

/// A leafiness for the `k`th face covered: fractions whose sums depend on their order, and
/// some bare runners (0).
fn leafiness(k: usize) -> f64 {
    if k % 7 == 3 { 0.0 } else { ((k as f64) * 0.137_913 + 0.011).fract() }
}

/// fixture: two vines on each wall's `−x` and `+x` faces, covered alternately so their faces
/// interleave in storage; some faces in fruit; three vaulttrees and a sapling.
fn flora(world: &World) -> Flora {
    let mut flora = Flora::new(FloraConfig::default());
    let mut k = 0;
    for &wx in &WALLS {
        let mut vines = Vec::new();
        for (dir, root_x) in [(FaceDir::NegX, wx - 1), (FaceDir::PosX, wx + 1)] {
            let first = Face::new(wx, 3, 1, dir);
            let id = flora
                .seed_vine(world, VineSeed { root: Site { x: root_x, y: 2, z: 1 }, first, reserve: 100.0, lineage: None })
                .expect("fixture: a vine");
            vines.push((id, dir));
        }
        for z in 1..12 {
            for y in 3..9 {
                for &(id, dir) in &vines {
                    let f = Face::new(wx, y, z, dir);
                    if flora.view().cover.face(f).is_none() && flora.cover_face(world, id, f, leafiness(k)) {
                        k += 1;
                        if k % 5 == 0 {
                            assert!(flora.set_spur(f, SpurPhase::Fruit, 0.003 * (k % 11) as f64), "fixture: fruit");
                        }
                    }
                }
            }
        }
    }
    assert!(k > 200, "fixture: the walls are covered ({k} faces)");
    for (x, z, wood) in [(2_i64, 3_u32, 1.0), (10, 8, 1.0), (18, 12, 0.6), (27, 5, 0.05)] {
        let wood = wood * flora.config().species(Plant::Vaulttree).wood_max;
        assert!(flora.apply(world, FloraCommand::Seed { x, z, species: Plant::Vaulttree, wood }), "fixture: a vaulttree");
    }
    flora
}

fn bits(x: Option<f64>) -> Option<u64> {
    x.map(f64::to_bits)
}

/// **One pass answers as the scans**: every vine's and stand's foliage fraction to the bit, its
/// top-up channel, and the vines' leaf map, whatever the number of jobs and threads.
#[test]
fn the_one_pass_reads_answer_as_the_scans() {
    let world = world();
    let flora = flora(&world);
    let fv = flora.view();
    let mut hosts: Vec<LarvaHost> = fv.cover.vines().iter().map(|v| LarvaHost::Vine(v.id)).collect();
    hosts.extend(fv.stands.iter().map(|s| LarvaHost::Stand(s.id)));
    // A vine and a stand that do not exist.
    hosts.push(LarvaHost::Vine(9_999));
    hosts.push(LarvaHost::Stand(9_999));
    assert!(hosts.len() >= 10, "fixture: vines and stands");
    let leaf = vine_leaf(&fv);
    assert!(leaf.len() >= 6, "fixture: leafy vines");
    for (parts, threads) in [(1, 1), (2, 1), (3, 2), (5, 8), (8, 8)] {
        let reads = HostReads::of_in(&fv, parts, threads);
        for &h in &hosts {
            assert_eq!(bits(reads.foliage_fraction(&fv, h)), bits(foliage_fraction(&fv, h)), "{h:?} at {parts} jobs, {threads} threads");
            let scan = match h {
                LarvaHost::Stand(id) => fv.stands.iter().any(|s| s.id == id && s.reserve > 0.0),
                LarvaHost::Vine(id) => fv.cover.iter().any(|f| f.owner == id && f.fruit > 0.0),
                LarvaHost::Field { .. } => false,
            };
            assert_eq!(reads.topup(h), scan, "{h:?}'s top-up at {parts} jobs");
        }
        let got = reads.vine_leaf();
        assert_eq!(got.len(), leaf.len(), "the leafy vines at {parts} jobs");
        for ((a, x), (b, y)) in got.iter().zip(&leaf) {
            assert_eq!((a, x.to_bits()), (b, y.to_bits()), "vine leaf at {parts} jobs");
        }
    }
    // And the fixture is not trivial: some vine has fruit, some has none, and a fraction is
    // neither 0 nor 1.
    let fruit: Vec<bool> = fv.cover.vines().iter().map(|v| HostReads::of_in(&fv, 1, 1).topup(LarvaHost::Vine(v.id))).collect();
    assert!(fruit.iter().any(|&b| b), "fixture: a vine in fruit");
    assert!(fv.cover.vines().iter().any(|v| foliage_fraction(&fv, LarvaHost::Vine(v.id)).is_some_and(|f| f > 0.0 && f < 1.0)), "fixture: a part-leafy vine");
}

/// A small keyed generator for the synthetic hosts (no tuned number depends on it).
struct Lcg(u64);

impl Lcg {
    fn next(&mut self, n: u32) -> u32 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        ((self.0 >> 33) % u64::from(n)) as u32
    }
}

/// **The territories on the pool are the ordered walk's**: for nests and hosts scattered over a
/// ring (some hosts a nest's home, two nests on one home, hosts at the seam), every colony's
/// hosts are [`held_by`] over [`territories`] walked in host order, whatever order the hosts
/// come in and however many threads ask.
#[test]
fn the_territories_on_the_pool_are_the_ordered_walks() {
    let c = VoxelConfig { width: 512, height: 8, depth: 512, voxel_m: 0.125, soil_hold_deg: 0.0, ..VoxelConfig::default() };
    let ring = c.wrap_m();
    let t = crate::larva::insect_config().colony;
    assert!(t.forage_m > 0.0 && t.forage_m < 30.0, "fixture: territories smaller than the world");
    for seed in [3_u64, 41, 977] {
        let mut rng = Lcg(seed);
        let mut site = || Site { x: rng.next(512), y: 4, z: rng.next(512) };
        // fixture: 5,000 hosts, enough for several pool jobs; stands and vines share ids.
        let mut hosts: BTreeMap<LarvaHost, Site> = BTreeMap::new();
        for id in 0..2_500_u64 {
            hosts.insert(LarvaHost::Stand(id), site());
            hosts.insert(LarvaHost::Vine(id), site());
        }
        hosts.insert(LarvaHost::Stand(5_000), Site { x: 0, y: 4, z: 0 });
        hosts.insert(LarvaHost::Vine(5_000), Site { x: 511, y: 4, z: 511 });
        // fixture: 40 nests, each on a host's home; nests 100 and 101 share one home.
        let mut nests: Vec<(u64, LarvaHost, Site)> = Vec::new();
        for k in 0..40_u64 {
            let home = if k % 2 == 0 { LarvaHost::Stand(k * 37) } else { LarvaHost::Vine(k * 53) };
            nests.push((200 + k, home, hosts[&home]));
        }
        nests.push((100, LarvaHost::Stand(5_000), Site { x: 0, y: 4, z: 0 }));
        nests.push((101, LarvaHost::Stand(5_000), Site { x: 2, y: 4, z: 1 }));
        let owner = territories(&nests, hosts.iter().map(|(k, s)| (*k, *s)), &t, c.voxel_m, ring);
        let want = held_by(&owner, hosts.iter().map(|(k, s)| (*k, (*k, *s))));
        assert!(want.len() > 20 && want.values().any(|l| l.len() > 3), "fixture: colonies hold hosts");
        // The hosts in another order than the map's: reversed, then interleaved.
        let mut list: Vec<(LarvaHost, Site)> = hosts.iter().rev().map(|(k, s)| (*k, *s)).collect();
        let n = list.len();
        list = (0..n).map(|i| list[(i * 7) % n]).collect();
        assert_eq!(list.len(), n);
        for threads in [1, 2, 8] {
            let got = held_on_pool(&nests, &list, &t, c.voxel_m, ring, threads);
            assert_eq!(got.len(), want.len(), "seed {seed}, {threads} threads: the colonies holding hosts");
            for (id, hs) in &want {
                assert_eq!(got.get(id), Some(hs), "seed {seed}, {threads} threads: colony {id}'s hosts");
            }
        }
    }
}

/// BIRTH-HITCHES: **the bud targets and the crowned vaulttrees read in runs on the pool are the
/// serial reads'**, row for row in order, at any split (jobs of one stand and one vine on up to
/// three threads); with every leafy vine big enough to guard, and with the default bar.
#[test]
fn the_targets_and_tree_sites_read_on_the_pool_are_the_serial_reads() {
    let world = world();
    let flora = flora(&world);
    let fv = flora.view();
    let vines = vine_leaf(&fv);
    for big in [0.0, ColonyTable::default().big_vine_leaf] {
        let t = ColonyTable { big_vine_leaf: big, ..ColonyTable::default() };
        let serial = guardable(&fv, &t, &vines);
        if big == 0.0 {
            assert!(serial.iter().any(|r| matches!(r.0, LarvaHost::Vine(_))) && serial.iter().any(|r| matches!(r.0, LarvaHost::Stand(_))), "fixture: trees and vines to guard");
        }
        for (threads, stands_per, vines_per) in [(1, 1, 1), (2, 1, 1), (3, 2, 3), (3, STANDS_PER_JOB, VINES_PER_JOB)] {
            let got = guardable_in(&fv, &t, &vines, threads, stands_per, vines_per);
            assert_eq!(format!("{got:?}"), format!("{serial:?}"), "bar {big}, {threads} threads, jobs of {stands_per} stands, {vines_per} vines");
        }
    }
    let mut serial: rustc_hash::FxHashMap<u64, Site> = rustc_hash::FxHashMap::default();
    for s in fv.stands.iter().filter(|s| is_stand_host(s)) {
        serial.insert(s.id, s.site);
    }
    assert!(serial.len() >= 2, "fixture: crowned vaulttrees");
    for (threads, per) in [(1, 1), (3, 1), (3, 2)] {
        assert_eq!(stand_host_sites_in(&fv, threads, per), serial, "{threads} threads, jobs of {per} stands");
    }
}

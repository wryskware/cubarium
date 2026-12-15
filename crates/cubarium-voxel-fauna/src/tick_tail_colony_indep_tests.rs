//! **TICK-TAIL, independent pass: the colony scene's one-pass reads and pooled territories
//! answer exactly as main's scans** (mounted in `colony`).
//!
//! The references are main's (d24fd30e2) meanings written out as slow scans here, not the
//! functions the package kept or changed:
//! - a host's foliage fraction: a stand's by the *first* stand of its id; a vine's as the mean of
//!   `leafiness.max(0)` over its covered faces, folded from 0 in storage order; `None` with no
//!   such stand (or no capacity) or no face;
//! - the vines' leaf: each vine with a face of leafiness above 0, `leafiness × leaf_mass` summed
//!   in storage order;
//! - the top-up channel: any stand of the id with reserve, any face of the vine with fruit;
//! - the territories: a host is its home colony's (the lowest id among the nests calling it
//!   home), else the least `(distance, id)` nest within `forage_m` (inclusive) by every nest
//!   scanned, else nobody's; each colony's hosts in host order (the ordered map's walk).
//!
//! Floats are compared by their bits. Test settings are explicit; no tuned default is
//! asserted.

use super::*;
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World, WrapM};
use cubarium_voxel_flora::{Face, FaceDir, FloraConfig, Species as Plant, SpurPhase, VineSeed, Command as FloraCommand};

// ------------------------------------------------------------------ the references

fn ref_fraction(fv: &FloraView<'_>, host: LarvaHost) -> Option<f64> {
    match host {
        LarvaHost::Stand(id) => {
            let s = fv.stands.iter().find(|s| s.id == id)?;
            let cap = fv.config.species(s.species).alpha * s.wood.max(0.0);
            if cap > 0.0 { Some((s.foliage.max(0.0) / cap).max(0.0)) } else { None }
        }
        LarvaHost::Vine(id) => {
            let mut n = 0usize;
            let mut sum = 0.0;
            for f in fv.cover.iter() {
                if f.owner == id {
                    n += 1;
                    sum += f.leafiness.max(0.0);
                }
            }
            if n > 0 { Some(sum / n as f64) } else { None }
        }
        LarvaHost::Field { .. } => None,
    }
}

fn ref_vine_leaf(fv: &FloraView<'_>) -> BTreeMap<VineId, u64> {
    let mut out: BTreeMap<VineId, f64> = BTreeMap::new();
    for f in fv.cover.iter() {
        if f.leafiness > 0.0 {
            *out.entry(f.owner).or_insert(0.0) += f.leafiness * fv.config.latticevine.leaf_mass;
        }
    }
    out.into_iter().map(|(k, x)| (k, x.to_bits())).collect()
}

fn ref_topup(fv: &FloraView<'_>, host: LarvaHost) -> bool {
    match host {
        LarvaHost::Stand(id) => fv.stands.iter().any(|s| s.id == id && s.reserve > 0.0),
        LarvaHost::Vine(id) => fv.cover.iter().any(|f| f.owner == id && f.fruit > 0.0),
        LarvaHost::Field { .. } => false,
    }
}

fn ref_held(nests: &[(u64, LarvaHost, Site)], hosts: &BTreeMap<LarvaHost, Site>, forage_m: f64, v: f64, ring: WrapM) -> BTreeMap<u64, Vec<(LarvaHost, Site)>> {
    let mut out: BTreeMap<u64, Vec<(LarvaHost, Site)>> = BTreeMap::new();
    for (&k, &s) in hosts {
        let home = nests.iter().filter(|n| n.1 == k).map(|n| n.0).min();
        let owner = home.or_else(|| {
            let mut best: Option<(f64, u64)> = None;
            for &(id, _, at) in nests {
                let d = site_distance(at, s, v, ring);
                if d <= forage_m && best.is_none_or(|(bd, bid)| d < bd || (d == bd && id < bid)) {
                    best = Some((d, id));
                }
            }
            best.map(|b| b.1)
        });
        if let Some(id) = owner {
            out.entry(id).or_default().push((k, s));
        }
    }
    out
}

// ------------------------------------------------------------------ the reads

const V: f64 = 0.25;

fn world() -> World {
    let mut w = World::empty(VoxelConfig {
        width: 24,
        height: 14,
        depth: 14,
        voxel_m: V,
        seed: 3,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        soil_hold_deg: 0.0,
        ..VoxelConfig::default()
    });
    let c = w.config().clone();
    let m = cubarium_voxel::Materials::DEFAULT;
    let water = m.field_capacity(Material::Soil) * m.pore_capacity(Material::Soil) * c.voxel_volume();
    for z in 0..c.depth {
        for x in 0..i64::from(c.width) {
            for y in 1..=2 {
                w.apply(WorldCommand::AddWater { x, y, z, volume_m3: water });
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
        for wx in [6_i64, 15] {
            for y in 1..=11 {
                w.apply(WorldCommand::SetMaterial { x: wx, y, z, material: Material::Rock });
            }
        }
    }
    w
}

/// A leafiness whose running sums depend on their order (fractions of an irrational-looking
/// step), with bare faces (0) among them.
fn leafiness(k: usize) -> f64 {
    if k % 6 == 2 { 0.0 } else { ((k as f64) * 0.618_033_988_7 + 0.013).fract().max(1e-3) }
}

/// fixture: wall x 6 carries vines A (−x side) and B (+x side) covered alternately face by
/// face, so their faces interleave in storage; wall x 15 carries vine C, covered after them,
/// and a one-face vine D; every fifth face in fruit; two crowned vaulttrees and a sapling.
fn flora(world: &World) -> (Flora, [VineId; 4]) {
    let mut flora = Flora::new(FloraConfig::default());
    let seed = |flora: &mut Flora, wx: u32, dir: FaceDir, root_x: u32| {
        flora
            .seed_vine(world, VineSeed { root: Site { x: root_x, y: 2, z: 1 }, first: Face::new(wx, 3, 1, dir), reserve: 100.0, lineage: None })
            .expect("fixture: a vine")
    };
    let a = seed(&mut flora, 6, FaceDir::NegX, 5);
    let b = seed(&mut flora, 6, FaceDir::PosX, 7);
    let c = seed(&mut flora, 15, FaceDir::NegX, 14);
    let d = flora
        .seed_vine(world, VineSeed { root: Site { x: 16, y: 2, z: 12 }, first: Face::new(15, 3, 12, FaceDir::PosX), reserve: 100.0, lineage: None })
        .expect("fixture: a one-face vine");
    let mut k = 0;
    for z in 1..12 {
        for y in 3..11 {
            for (id, dir, wx) in [(a, FaceDir::NegX, 6), (b, FaceDir::PosX, 6), (c, FaceDir::NegX, 15)] {
                let f = Face::new(wx, y, z, dir);
                if flora.view().cover.face(f).is_none() && flora.cover_face(world, id, f, leafiness(k)) {
                    k += 1;
                    if k % 5 == 0 {
                        assert!(flora.set_spur(f, SpurPhase::Fruit, 0.002 * (k % 7 + 1) as f64), "fixture: fruit");
                    }
                }
            }
        }
    }
    assert!(k > 150, "fixture: the walls are covered ({k} faces)");
    for (x, z, wood) in [(2_i64, 3_u32, 1.0), (10, 8, 0.7), (20, 5, 0.05)] {
        let wood = wood * flora.config().species(Plant::Vaulttree).wood_max;
        assert!(flora.apply(world, FloraCommand::Seed { x, z, species: Plant::Vaulttree, wood }), "fixture: a vaulttree");
    }
    (flora, [a, b, c, d])
}

/// Every read of [`HostReads`] against the references, at several job and thread counts.
fn assert_reads(fv: &FloraView<'_>, hosts: &[LarvaHost], what: &str) {
    let want_leaf = ref_vine_leaf(fv);
    let mut answers: Vec<(String, HostReads)> = vec![("of, 1 thread".into(), HostReads::of(fv, 1)), ("of, 8 threads".into(), HostReads::of(fv, 8))];
    // Fewer jobs than vines, as many, more, and many more.
    for (parts, threads) in [(1, 1), (2, 2), (3, 8), (4, 8), (7, 2), (16, 8), (64, 8)] {
        answers.push((format!("{parts} jobs, {threads} threads"), HostReads::of_in(fv, parts, threads)));
    }
    for (how, reads) in &answers {
        for &h in hosts {
            assert_eq!(reads.foliage_fraction(fv, h).map(f64::to_bits), ref_fraction(fv, h).map(f64::to_bits), "{what}, {how}: {h:?}'s foliage fraction");
            assert_eq!(reads.topup(h), ref_topup(fv, h), "{what}, {how}: {h:?}'s top-up");
        }
        let got: BTreeMap<VineId, u64> = reads.vine_leaf().into_iter().map(|(k, x)| (k, x.to_bits())).collect();
        assert_eq!(got, want_leaf, "{what}, {how}: the vines' leaf");
    }
}

/// **The reads answer as the scans** on the interleaved walls, with two stands of one id (the
/// first's fraction, either's reserve), a stand with no wood (no capacity: `None`), a vine of
/// one face, a vine and a stand that do not exist, `leaf_mass` 0, and an empty cover.
#[test]
fn the_reads_answer_as_mains_scans_at_any_job_count() {
    let world = world();
    let (flora, [a, b, c, d]) = flora(&world);
    let fv = flora.view();
    let mut hosts: Vec<LarvaHost> = [a, b, c, d, 999].into_iter().map(LarvaHost::Vine).collect();
    hosts.extend(fv.stands.iter().map(|s| LarvaHost::Stand(s.id)));
    hosts.push(LarvaHost::Stand(999));

    // The fixture is order-sensitive: some vine's leafiness summed backwards differs in its bits.
    let back = |id: VineId| fv.cover.iter().filter(|f| f.owner == id).map(|f| f.leafiness.max(0.0)).collect::<Vec<f64>>().iter().rev().fold(0.0, |s, x| s + x);
    let fwd = |id: VineId| fv.cover.iter().filter(|f| f.owner == id).fold(0.0, |s, f| s + f.leafiness.max(0.0));
    assert!([a, b, c].iter().any(|&id| back(id).to_bits() != fwd(id).to_bits()), "fixture: a sum that depends on its order");
    // And A's and B's faces interleave in storage.
    let owners: Vec<VineId> = fv.cover.iter().map(|f| f.owner).filter(|o| *o == a || *o == b).collect();
    assert!(owners.windows(2).filter(|w| w[0] != w[1]).count() > 20, "fixture: interleaved vines");
    assert!(ref_topup(&fv, LarvaHost::Vine(a)) && !ref_topup(&fv, LarvaHost::Vine(d)), "fixture: a vine in fruit and one not");
    assert_reads(&fv, &hosts, "the walls");

    // Two stands of one id: the first has no reserve, the second (other foliage) has.
    let mut stands = fv.stands.to_vec();
    assert!(stands.len() >= 3, "fixture: stands");
    let mut twin = stands[0].clone();
    stands[0].reserve = 0.0;
    twin.reserve = 0.5;
    twin.foliage = 0.5 * stands[0].foliage + 0.1;
    stands.push(twin);
    stands[1].wood = 0.0;
    let twins = FloraView { stands: (&stands).into(), ..fv };
    assert!(ref_fraction(&twins, LarvaHost::Stand(stands[1].id)).is_none(), "fixture: a stand with no capacity");
    assert_reads(&twins, &hosts, "two stands of one id");

    // leaf_mass 0: every leafy vine in the map at 0.
    let mut config = flora.config().clone();
    config.latticevine.leaf_mass = 0.0;
    let massless = FloraView { config: &config, ..fv };
    assert!(!ref_vine_leaf(&massless).is_empty(), "fixture: leafy vines at no mass");
    assert_reads(&massless, &hosts, "leaf_mass 0");

    // An empty cover.
    let bare = Flora::new(FloraConfig::default());
    let empty = FloraView { cover: bare.view().cover, ..fv };
    assert_reads(&empty, &hosts, "an empty cover");
}

// ------------------------------------------------------------------ the territories

fn st(k: u64) -> LarvaHost {
    LarvaHost::Stand(k)
}

fn at(x: u32, z: u32) -> Site {
    Site { x, y: 1, z }
}

/// `held_on_pool` against the reference: the same colonies, each with the same hosts in the
/// same order, for the hosts handed over in two scrambled orders and at 1, 2 and 8 threads.
fn assert_held(nests: &[(u64, LarvaHost, Site)], hosts: &BTreeMap<LarvaHost, Site>, forage_m: f64, v: f64, ring: WrapM, what: &str) -> BTreeMap<u64, Vec<(LarvaHost, Site)>> {
    let want = ref_held(nests, hosts, forage_m, v, ring);
    let t = ColonyTable { forage_m, ..crate::larva::insect_config().colony };
    let rev: Vec<(LarvaHost, Site)> = hosts.iter().rev().map(|(k, s)| (*k, *s)).collect();
    let n = rev.len();
    // A stride coprime with any n not a multiple of 7919: a permutation.
    let stride: Vec<(LarvaHost, Site)> = if n % 7919 != 0 { (0..n).map(|i| rev[(i * 7919) % n]).collect() } else { rev.clone() };
    for (order, list) in [("reversed", &rev), ("strided", &stride)] {
        for threads in [1, 2, 8] {
            let got: BTreeMap<u64, Vec<(LarvaHost, Site)>> = held_on_pool(nests, list, &t, v, ring, threads).into_iter().collect();
            assert_eq!(got, want, "{what}: {order} hosts at {threads} threads");
        }
    }
    want
}

/// **Hand-worked territories**: exact ties go to the lower id whichever nest is listed first,
/// the reach is inclusive, a colony with nothing in reach holds nothing, two colonies on one
/// home give it to the lower id, and a home outranks a nearer nest. On a 16 m ring of 0.25 m
/// cells, `forage_m` 1:
/// - stand 1 at x 10 (2.5 m): nests 7 at x 8 and 3 at x 12 are both exactly 0.5 m: 3;
/// - stand 2 at x 22: nests 5 (x 20, listed after 9) and 9 (x 24) both 0.5 m: 5;
/// - stand 4 at x 40 (10 m): nest 3 is 7 m off, nothing within 1 m: nobody's;
/// - stand 6 at x 16: nests 3 (x 12) and 5 (x 20) both exactly 1 m (inclusive): 3;
/// - stand 8: the home of 11 and 13 (far away): 11;
/// - stand 12 at x 12 is 7's home although nest 3 sits on it: 7.
#[test]
fn hand_worked_ties_reach_and_homes() {
    let ring = WrapM::ring(16.0, 16.0);
    let nests = vec![
        (7, st(12), at(8, 0)),
        (3, st(100), at(12, 0)),
        (9, st(101), at(24, 0)),
        (5, st(102), at(20, 0)),
        (13, st(8), at(60, 40)),
        (11, st(8), at(60, 44)),
        (21, st(103), at(60, 60)),
    ];
    let hosts: BTreeMap<LarvaHost, Site> = [(st(1), at(10, 0)), (st(2), at(22, 0)), (st(4), at(40, 0)), (st(6), at(16, 0)), (st(8), at(0, 30)), (st(12), at(12, 0))].into_iter().collect();
    let got = assert_held(&nests, &hosts, 1.0, V, ring, "hand-worked");
    let owner = |h: LarvaHost| got.iter().find(|(_, l)| l.iter().any(|x| x.0 == h)).map(|(id, _)| *id);
    // By hand, independent of the reference.
    assert_eq!(owner(st(1)), Some(3), "a tie goes to the lower id");
    assert_eq!(owner(st(2)), Some(5), "a tie goes to the lower id, listed second");
    assert_eq!(owner(st(4)), None, "nothing in reach");
    assert_eq!(owner(st(6)), Some(3), "the reach is inclusive");
    assert_eq!(owner(st(8)), Some(11), "a shared home is the lower id's");
    assert_eq!(owner(st(12)), Some(7), "a home outranks a nearer nest");
    assert!(!got.contains_key(&21), "a colony with nothing in reach holds nothing");
    assert_eq!(got[&3], vec![(st(1), at(10, 0)), (st(6), at(16, 0))], "colony 3's hosts in host order");

    // No hosts at all, and no nests at all.
    assert!(assert_held(&nests, &BTreeMap::new(), 1.0, V, ring, "no hosts").is_empty());
    assert!(assert_held(&[], &hosts, 1.0, V, ring, "no nests").is_empty());
}

/// **A `forage_m` the bins cannot take** (NaN, infinite, 0, negative) and a ring with no z
/// bound: main scanned every nest then, keeping only `d <= forage_m` (so NaN reaches nothing,
/// infinity everything, 0 only a nest's own cell), homes always.
#[test]
fn unbinnable_reaches_answer_as_the_full_scan() {
    let nests = vec![(4, st(1), at(3, 3)), (2, st(2), at(9, 3)), (6, st(3), at(3, 9))];
    let hosts: BTreeMap<LarvaHost, Site> = [(st(1), at(3, 3)), (st(2), at(9, 3)), (st(5), at(3, 3)), (st(7), at(6, 3)), (st(8), at(20, 20)), (LarvaHost::Vine(1), at(3, 8))].into_iter().collect();
    for ring in [WrapM::ring(8.0, 8.0), WrapM::torus(8.0, 8.0), WrapM::ring(8.0, f64::INFINITY)] {
        let nan = assert_held(&nests, &hosts, f64::NAN, V, ring, "NaN reach");
        assert_eq!(nan.values().map(Vec::len).sum::<usize>(), 2, "NaN: the homes alone");
        let inf = assert_held(&nests, &hosts, f64::INFINITY, V, ring, "infinite reach");
        assert_eq!(inf.values().map(Vec::len).sum::<usize>(), hosts.len(), "infinity: every host");
        let zero = assert_held(&nests, &hosts, 0.0, V, ring, "zero reach");
        assert_eq!(zero.get(&4).map(Vec::len), Some(2), "zero: the home and the host on the nest's cell");
        assert_held(&nests, &hosts, -1.0, V, ring, "negative reach");
        assert_held(&nests, &hosts, 1.0, V, ring, "a finite reach");
    }
}

/// **Thousands of hosts over many pool jobs** (more than two jobs' worth at 8 threads), stands
/// and vines sharing ids, scattered over a ring with 30 nests, some sharing homes, some exactly
/// equidistant from hosts: every colony's list is the reference's, in its order.
#[test]
fn thousands_of_hosts_on_the_pool_answer_as_the_scan() {
    let ring = WrapM::ring(64.0, 64.0);
    let mut x: u64 = 0x9e37_79b9_7f4a_7c15;
    let mut next = |n: u32| {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        (x % u64::from(n)) as u32
    };
    let mut hosts: BTreeMap<LarvaHost, Site> = BTreeMap::new();
    for id in 0..1_700_u64 {
        hosts.insert(st(id), at(next(256), next(256)));
        hosts.insert(LarvaHost::Vine(id), at(next(256), next(256)));
    }
    let mut nests: Vec<(u64, LarvaHost, Site)> = (0..28_u64).map(|k| (900 - 7 * k, if k % 2 == 0 { st(k * 61) } else { LarvaHost::Vine(k * 59) }, at(next(256), next(256)))).collect();
    nests.push((5, st(3 * 61 + 1), nests[0].2));
    nests.push((4, st(4 * 61), at(0, 0)));
    // Two nests 4 cells either side of a host: an exact tie (to 4, not 905).
    nests.push((905, st(1_699), at(8, 0)));
    hosts.insert(st(1_698), at(4, 0));
    let forage_m = 3.0;
    let got = assert_held(&nests, &hosts, forage_m, V, ring, "thousands");
    assert!(got.len() > 20 && got.values().any(|l| l.len() > 5), "fixture: colonies hold several hosts");
    assert_eq!(got.get(&4).and_then(|l| l.iter().find(|x| x.0 == st(1_698))).map(|x| x.0), Some(st(1_698)), "the tie at x 4 is colony 4's");
}

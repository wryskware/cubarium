//! **BEACON-PATCH, the independent pass: after every read, the beacons are a full build's.**
//!
//! The law (the package brief): whatever path a read took (the change list, the whole live
//! read, a full build), the list (entries, order, shares, to the bit) and the cells' index are
//! what a full build from nothing gives from the plants as they stand. The reference here is
//! always `Beacons::default()` read once (asserted to be a full build); the patched path is
//! never its own oracle. The cells' index is compared node for node with the reference's
//! (bounds, largest and summed share, count), and each cell's live entries, renumbered to
//! their places in the list, with the reference's cell: a dropped entry may stay filed but
//! must bound nothing. The near-point query is also checked against a brute-force scan on
//! the world's ring, at the wrap too.
//!
//! Small worlds, explicit inputs: a plain with a rock wall under a latticevine, flowering
//! stands and glowcaps (some in one cell, some on the wrap columns), nectar that fills within
//! the run. No tuned number and no output is asserted; counts asserted are of the cases the
//! fixtures must reach for the law to mean something.

use super::*;
use cubarium_voxel::weather::DayClock;
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::{Command as FloraCommand, Face, FaceDir, FaceLayer, Flora, FloraConfig, Site, SpurPhase, VineSeed};

const V: f64 = 0.25;
const W: u32 = 32;
const H: u32 = 24;
const D: u32 = 16;
const SY: u32 = 3;
const WALL_X: u32 = 20;

/// A small deterministic stream (test inputs, not ecology).
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 33
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }
    fn unit(&mut self) -> f64 {
        self.next() as f64 / f64::from(1u32 << 31)
    }
}

struct Scene {
    world: World,
    flora: Flora,
    faces: Vec<Face>,
    flowering: Vec<Site>,
    glowcaps: Vec<Site>,
    /// The flowering stands seeded together in the cell of columns x 8..16, z 0..8.
    cluster: Vec<Site>,
}

/// The plain, its wall and vine, and the stands, on a clock of `step_every` ticks over
/// `slices` slices, grown three plant periods so that flowers hold nectar.
fn scene(seed: u64, step_every: u32, slices: u32) -> Scene {
    scene_at(seed, step_every, slices, V)
}

/// [`scene`] on voxels of `v` metres (a small voxel puts a glowcap's cap a few cells tall, so
/// its head moves with its mycelium).
fn scene_at(seed: u64, step_every: u32, slices: u32, v: f64) -> Scene {
    let mut rng = Rng(seed);
    let mut world = World::empty(VoxelConfig {
        width: W,
        height: H,
        depth: D,
        voxel_m: v,
        seed,
        day: DayClock { start_hour: 11.0, ..DayClock::default() },
        ..VoxelConfig::default()
    });
    for z in 0..D {
        for x in 0..i64::from(W) {
            for y in 1..=SY {
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
        for y in SY + 1..=SY + 8 {
            world.apply(WorldCommand::SetMaterial { x: i64::from(WALL_X), y, z, material: Material::Rock });
        }
    }
    let m = cubarium_voxel::Materials::DEFAULT;
    let fc_m3 = m.field_capacity(Material::Soil) * m.pore_capacity(Material::Soil) * world.config().voxel_volume();
    for z in 0..D {
        for x in 0..i64::from(W) {
            for y in 1..=SY {
                world.apply(WorldCommand::AddWater { x, y, z, volume_m3: fc_m3 });
            }
        }
    }
    let mut fc = FloraConfig { step_every, plant_slices: slices, plant_slice_tile: 4, ..FloraConfig::default() };
    fc.species_mut(Species::Bloomcrown).drown_depth_m = 1e-4;
    for sp in [Species::Bloomcrown, Species::Lanternberry] {
        fc.species_mut(sp).nectar_per_s = 1e-3;
        fc.species_mut(sp).nectar_cap = 2e-3;
    }
    // Several blooms on the wall, so that a bloom cut otherwise is a different list.
    fc.latticevine.faces_per_bloom = 4.0;
    let mut flora = Flora::new(fc);
    let (mut flowering, mut glowcaps, mut cluster) = (Vec::new(), Vec::new(), Vec::new());
    let seed_at = |flora: &mut Flora, x: u32, z: u32, species: Species, rng: &mut Rng| -> Option<Site> {
        let wood = flora.config().species(species).wood_max * (0.3 + 0.5 * rng.unit());
        flora.apply(&world, FloraCommand::Seed { x: i64::from(x), z, species, wood }).then_some(Site { x, y: SY, z })
    };
    // One cell crowded with flowers (drops in one cell, a cell left with only drops).
    for (k, (x, z)) in [(9u32, 1u32), (11, 3), (13, 5), (10, 6), (14, 2)].into_iter().enumerate() {
        let sp = if k % 2 == 0 { Species::Bloomcrown } else { Species::Lanternberry };
        if let Some(s) = seed_at(&mut flora, x, z, sp, &mut rng) {
            cluster.push(s);
            flowering.push(s);
        }
    }
    // The wrap columns (x 0 and W-1 are neighbours on the ring).
    for (x, z, sp) in [(0u32, 9u32, Species::Lanternberry), (W - 1, 10, Species::Bloomcrown), (1, 13, Species::Glowcap), (W - 2, 12, Species::Glowcap)] {
        if let Some(s) = seed_at(&mut flora, x, z, sp, &mut rng) {
            if sp == Species::Glowcap { glowcaps.push(s) } else { flowering.push(s) }
        }
    }
    // The rest scattered, away from the wall and the cluster.
    for k in 0..18 {
        let x = 2 + rng.below(u64::from(W - 4)) as u32;
        let z = rng.below(u64::from(D)) as u32;
        if (WALL_X - 2..=WALL_X + 1).contains(&x) || ((8..16).contains(&x) && z < 8) {
            continue;
        }
        let sp = match k % 3 {
            0 => Species::Bloomcrown,
            1 => Species::Lanternberry,
            _ => Species::Glowcap,
        };
        if let Some(s) = seed_at(&mut flora, x, z, sp, &mut rng) {
            if sp == Species::Glowcap { glowcaps.push(s) } else { flowering.push(s) }
        }
    }
    let first = Face::new(WALL_X, SY + 1, 0, FaceDir::NegX);
    let id = flora
        .seed_vine(&world, VineSeed { root: Site { x: WALL_X - 1, y: SY, z: 0 }, first, reserve: 100.0, lineage: None })
        .expect("fixture: the vine founder");
    let mut faces = vec![first];
    for z in 0..D {
        for y in SY + 1..=SY + 5 {
            let f = Face::new(WALL_X, y, z, FaceDir::NegX);
            if f != first && rng.below(4) != 0 && flora.cover_face(&world, id, f, 1.0) {
                faces.push(f);
            }
        }
    }
    for &f in &faces {
        if rng.below(2) == 0 {
            assert!(flora.set_spur(f, SpurPhase::Flower, 1e-4 * (0.2 + rng.unit())), "fixture: a flower on {f:?}");
        }
    }
    for _ in 0..3 * step_every {
        world.step();
        flora.step_clocked(&mut world, 1);
    }
    if flora.view().cover.flowers().next().is_none() {
        for &f in &faces {
            if flora.view().cover.face(f).is_some() {
                let _ = flora.set_spur(f, SpurPhase::Flower, 1e-4 * (0.2 + rng.unit()));
            }
        }
    }
    assert!(cluster.len() >= 4, "fixture: the crowded cell ({} stands)", cluster.len());
    assert!(!glowcaps.is_empty(), "fixture: glowcaps");
    Scene { world, flora, faces, flowering, glowcaps, cluster }
}

/// A consumer's withdrawals of every kind: sips (some to empty) at stands and vine faces,
/// leaf bites of the vine, caps grazed (some bare), mycelium taken (the cap's wood).
fn withdraw(rng: &mut Rng, s: &mut Scene) {
    for _ in 0..3 {
        let site = s.flowering[rng.below(s.flowering.len() as u64) as usize];
        let want = if rng.below(3) == 0 { 1e9 } else { 2e-4 * rng.unit() };
        let _ = s.flora.take_stand_nectar(site, want);
    }
    for _ in 0..3 {
        let f = s.faces[rng.below(s.faces.len() as u64) as usize];
        let want = if rng.below(2) == 0 { 1e9 } else { 3e-5 * rng.unit() };
        let _ = s.flora.take_nectar(f, want);
    }
    let f = s.faces[rng.below(s.faces.len() as u64) as usize];
    let _ = s.flora.crop(f, 1e-3 * rng.unit());
    for _ in 0..2 {
        let g = s.glowcaps[rng.below(s.glowcaps.len() as u64) as usize];
        if rng.below(2) == 0 {
            let want = if rng.below(3) == 0 { 1e9 } else { 1e-3 * rng.unit() };
            let _ = s.flora.take_foliage_of(g, FaceLayer::Fungus, want, &(i64::MIN..=i64::MAX));
        } else {
            let wood = s.flora.view().stands.iter().find(|st| st.site == g && st.species == Species::Glowcap).map_or(0.0, |st| st.wood);
            let _ = s.flora.take_mycelium(g, wood * 0.4 * rng.unit());
        }
    }
}

fn bits(b: &Beacon) -> (BeaconKind, [u64; 5], bool, u64) {
    (b.kind, [b.x, b.y_m, b.z, b.sky, b.power].map(f64::to_bits), b.moving, b.body)
}

fn agg_bits(a: &crate::beacon_grid::Agg) -> ([u64; 3], [u64; 3], u64, u64, u32) {
    (a.lo.map(f64::to_bits), a.hi.map(f64::to_bits), a.max_share.to_bits(), a.sum_share.to_bits(), a.count)
}

fn bloom_entries(b: &Beacons) -> usize {
    b.sources.iter().filter(|s| matches!(s, Source::Bloom { .. })).count()
}

/// The reference: a full build from nothing of the plants as they stand.
fn full_build(world: &World, flora: &Flora, nf: f64) -> Beacons {
    let mut fresh = Beacons::default();
    fresh.refresh_clocked(&world.view(), &flora.view(), nf, true);
    assert_eq!(fresh.full, 1, "the reference is a full build");
    fresh
}

/// **The law**: `cached` is, entry for entry, node for node and query for query, `fresh`.
fn assert_law(cached: &Beacons, fresh: &Beacons, world: &World, rng: &mut Rng, what: &str) {
    let list = |b: &Beacons| b.list.iter().map(bits).collect::<Vec<_>>();
    let shares = |b: &Beacons| b.scent.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
    assert_eq!(list(cached).len(), list(fresh).len(), "{what}: the list's length");
    assert_eq!(list(cached), list(fresh), "{what}: the list");
    assert_eq!(shares(cached), shares(fresh), "{what}: the shares");
    match (&cached.grid, &fresh.grid) {
        (Some(g), Some(f)) => {
            let (gd, gl, gc) = g.parts();
            let (fd, fl, fc) = f.parts();
            assert_eq!(gd, fd, "{what}: the levels' shapes");
            for (l, (a, b)) in gl.iter().zip(fl).enumerate() {
                for (n, (x, y)) in a.iter().zip(b).enumerate() {
                    assert_eq!(agg_bits(x), agg_bits(y), "{what}: node {n} of level {l} ({x:?} against the full build's {y:?})");
                }
            }
            // Each cell's live entries, as places in the list: the full build's cell.
            let mapped: Vec<Vec<u32>> =
                gc.iter().map(|c| c.iter().filter_map(|&i| cached.live_at(i as usize).map(|k| k as u32)).collect()).collect();
            assert_eq!(mapped, fc.to_vec(), "{what}: the cells' live entries");
            // Every built entry, dropped or live, filed once (a comeback reads its cell).
            let mut filed = vec![0u32; cached.built.len()];
            for c in gc {
                for &i in c {
                    filed[i as usize] += 1;
                }
            }
            assert!(filed.iter().all(|&n| n == 1), "{what}: every built entry filed exactly once ({filed:?})");
        }
        (None, None) => {}
        (a, b) => panic!("{what}: indexed by cells {} against the full build's {}", a.is_some(), b.is_some()),
    }
    let ring = world.view().config.wrap_m();
    let v = world.view().config.voxel_m;
    let top = f64::from(SY + 10) * v;
    let mut points: Vec<(f64, f64, f64)> = (0..8)
        .map(|_| (rng.unit() * f64::from(W) * v, f64::from(SY) * v + rng.unit() * (top - f64::from(SY) * v), rng.unit() * f64::from(D) * v))
        .collect();
    // At the wrap: beside x = 0, the stands on column W-1 are a voxel away.
    points.push((0.1 * v, f64::from(SY + 1) * v, 10.5 * v));
    points.push((f64::from(W) * v - 0.1 * v, f64::from(SY + 1) * v, 9.5 * v));
    for p in points {
        let dist = |b: &Beacon| {
            let (dx, dz) = ring.delta((p.0, p.2), (b.x, b.z));
            let dy = b.y_m - p.1;
            (dx * dx + dy * dy + dz * dz).sqrt()
        };
        for r in [2.4 * v, 10.0 * v] {
            let brute: Vec<usize> = (0..cached.list.len()).filter(|&k| dist(&cached.list[k]) <= r).collect();
            let got = cached.nearby(p, ring, r);
            assert!(got.iter().all(|&k| k < cached.list.len()), "{what}: a place past the list near {p:?}");
            let within: Vec<usize> = got.iter().copied().filter(|&k| dist(&cached.list[k]) <= r).collect();
            assert_eq!(within, brute, "{what}: every beacon within {r} of {p:?}, and only those");
        }
        for (spread, limit) in [(0.3, 1), (0.8, 6), (2.0, 40)] {
            let threshold = 1e-4 * rng.unit();
            let strongest = |b: &Beacons| -> Vec<_> { b.strongest_flowers(p, ring, v, 1.0, spread, 1.0, threshold, limit).into_iter().map(|i| bits(&b.list[i])).collect() };
            assert_eq!(strongest(cached), strongest(fresh), "{what}: the strongest flowers at {p:?}");
            for floor in [1e-3, 0.05, 0.5, 2.0] {
                assert_eq!(
                    cached.flowers_reach_floor(p, ring, v, 1.0, spread, 1.0, threshold, floor),
                    fresh.flowers_reach_floor(p, ring, v, 1.0, spread, 1.0, threshold, floor),
                    "{what}: the floor {floor} at {p:?}"
                );
            }
        }
    }
}

/// A run: the scene, its patched beacons, and the plant layer's thread count.
struct Run {
    s: Scene,
    cached: Beacons,
    rng: Rng,
    threads: usize,
    nf: f64,
    clock: bool,
    /// The last reference, and how many beacons' heads (their height) moved between two
    /// reads of which the later built nothing whole: the cases a skipped re-read would miss.
    last: Option<Beacons>,
    heads_moved: usize,
}

impl Run {
    fn new(s: Scene, seed: u64, threads: usize) -> Run {
        let nf = crate::FaunaConfig::default().scent.nectar_full;
        let mut r = Run { s, cached: Beacons::default(), rng: Rng(seed ^ 0xbeac), threads, nf, clock: true, last: None, heads_moved: 0 };
        r.read("the first read");
        r
    }

    fn tick(&mut self) {
        self.s.world.step();
        self.s.flora.step_clocked(&mut self.s.world, self.threads);
    }

    /// Read the patched beacons, then hold them to a full build; the reference returned.
    fn read(&mut self, what: &str) -> Beacons {
        let full_before = self.cached.full;
        let (view, fv) = (self.s.world.view(), self.s.flora.view());
        self.cached.refresh_clocked(&view, &fv, self.nf, self.clock);
        let fresh = full_build(&self.s.world, &self.s.flora, self.nf);
        if self.cached.full == full_before
            && let Some(last) = &self.last
        {
            self.heads_moved += fresh
                .list
                .iter()
                .filter(|b| last.list.iter().any(|a| a.x == b.x && a.z == b.z && a.kind == b.kind && a.y_m.to_bits() != b.y_m.to_bits()))
                .count();
        }
        assert_law(&self.cached, &fresh, &self.s.world, &mut self.rng, what);
        self.last = Some(fresh.clone());
        fresh
    }

    /// The crowns' (generation, spread epoch): unchanged across a tick, no plant step ran.
    fn plant_mark(&self) -> (u64, u64) {
        let c = self.s.flora.view().crowns;
        (c.generation(), c.spread_epoch())
    }

    /// Tick until a tick that ran a plant step (or a slice of one): the next tick is then
    /// not one when the clock has gaps.
    fn tick_through_a_plant_step(&mut self) {
        for _ in 0..200 {
            let before = self.plant_mark();
            self.tick();
            if self.plant_mark() != before {
                return;
            }
        }
        panic!("fixture: no plant step in 200 ticks");
    }
}

/// **Case 2 and 6: the plants' own clock** (growth, flowers filling and emptying, natural
/// deaths by drowning, the vine covering and clearing faces), with every withdrawal, at
/// `plant_slices` 1 (whole steps: the tree), 2 (slices with gaps between) and 20 (a slice a
/// tick), and the plant layer stepped on 8 threads too. The beacons are read on about two
/// ticks of three, so a read's change list may span plant steps. Every read: the law.
#[test]
fn the_beacons_are_a_full_build_on_the_plants_own_clock_at_1_2_and_20_slices() {
    let mut afresh = 0;
    for (slices, every, threads) in [(1u32, 10u32, 1usize), (2, 10, 1), (20, 20, 1), (20, 20, 8)] {
        let seed = 17;
        let mut run = Run::new(scene(seed, every, slices), seed, threads);
        let start: std::collections::BTreeSet<u64> = run.s.flora.view().stands.iter().map(|s| s.id).collect();
        let mut seen = start.clone();
        for tick in 0..300u32 {
            if (30..33).contains(&tick) {
                // Water over the bloomcrowns: they drown in the plants' own steps.
                let sites: Vec<Site> = run.s.flora.view().stands.iter().filter(|s| s.species == Species::Bloomcrown).map(|s| s.site).collect();
                for s in sites {
                    run.s.world.apply(WorldCommand::AddWater { x: i64::from(s.x), y: s.y + 1, z: s.z, volume_m3: 0.5 * V * V * V });
                }
            }
            let mut rng = Rng(u64::from(tick) * 7 + u64::from(slices));
            withdraw(&mut rng, &mut run.s);
            run.tick();
            seen.extend(run.s.flora.view().stands.iter().map(|s| s.id));
            if run.rng.below(3) != 0 {
                run.read(&format!("slices {slices} threads {threads} tick {tick}"));
            }
        }
        let now: std::collections::BTreeSet<u64> = run.s.flora.view().stands.iter().map(|s| s.id).collect();
        let (births, deaths) = (seen.difference(&start).count(), start.difference(&now).count());
        eprintln!(
            "slices {slices} threads {threads}: {births} births, {deaths} deaths; {} listed, {} whole, {} full, {} stands afresh, {} blooms afresh",
            run.cached.listed, run.cached.whole, run.cached.full, run.cached.afresh, run.cached.blooms
        );
        assert!(deaths > 0, "fixture: stands died (slices {slices})");
        if slices > 1 {
            assert!(run.cached.listed > 0, "fixture: the change list answered (slices {slices})");
        }
        afresh += run.cached.afresh;
    }
    assert!(afresh > 0, "fixture: a stand's wood moved under a built entry");
}

/// **Case 3: each cause of a re-read, alone and mixed**, on a clock with gaps (2 slices over
/// 10 ticks), each between two reads on ticks with no plant step unless the case needs one:
/// a glowcap's mycelium taken until its head moves (wood moved by a take), a flower emptied
/// and refilled the same tick and across ticks, a glowcap grazed bare and capped again, a
/// flower empty at the build that fills (a stand newly a beacon), the vine's leaves bitten
/// and its nectar sipped, then everything at once.
#[test]
fn each_cause_of_a_reread_alone_and_mixed_gives_a_full_build() {
    let seed = 29;
    let mut s = scene_at(seed, 10, 2, 0.05);
    // A flower empty at the first build: it becomes a beacon when it fills.
    let newcomer = s.flowering[s.flowering.len() - 1];
    let _ = s.flora.take_stand_nectar(newcomer, 1e9);
    let mut run = Run::new(s, seed, 1);
    // Wood moved by a take, alone: caps grazed bare (only then is mycelium offered), the
    // mycelium taken, read with no plant step between; then the caps regrow.
    for round in 0..4 {
        run.tick_through_a_plant_step();
        run.read(&format!("mycelium round {round}: before"));
        let mark = run.plant_mark();
        let glowcaps = run.s.glowcaps.clone();
        let mut took = 0.0;
        for g in glowcaps {
            for _ in 0..20 {
                let _ = run.s.flora.take_foliage_of(g, FaceLayer::Fungus, 1e9, &(i64::MIN..=i64::MAX));
            }
            took += run.s.flora.take_mycelium(g, 1e9).map_or(0.0, |t| t.organic);
            let fv = run.s.flora.view();
            if let Some(st) = fv.stands.iter().find(|st| st.site == g && st.species == Species::Glowcap) {
                eprintln!("round {round} glowcap {g:?}: wood {} foliage {} edible caps {} edible mycelium {}", st.wood, st.foliage, fv.edible_foliage(st), fv.edible_mycelium(st));
            } else {
                eprintln!("round {round} glowcap {g:?}: gone");
            }
        }
        eprintln!("round {round}: mycelium taken {took}");
        run.tick();
        assert_eq!(run.plant_mark(), mark, "fixture: no plant step between the take and the read");
        run.read(&format!("mycelium round {round}: after"));
        for k in 0..15 {
            run.tick();
            run.read(&format!("mycelium round {round}: regrowing {k}"));
        }
    }
    // A flower emptied across ticks: dropped at one read, back after a plant step refills it.
    let flower = run.s.cluster[0];
    run.tick_through_a_plant_step();
    let _ = run.s.flora.take_stand_nectar(flower, 1e9);
    run.tick();
    run.read("a flower emptied");
    for k in 0..12 {
        run.tick();
        run.read(&format!("refilling {k}"));
    }
    // Emptied and refilled within one tick: the take, then a tick that runs a slice.
    for k in 0..10 {
        let sites = run.s.flowering.clone();
        for f in sites {
            let _ = run.s.flora.take_stand_nectar(f, 1e9);
        }
        run.tick();
        run.read(&format!("emptied then stepped {k}"));
    }
    // A glowcap grazed bare (no longer a beacon), then capped again by its own growth.
    let g = run.s.glowcaps[0];
    let _ = run.s.flora.take_foliage_of(g, FaceLayer::Fungus, 1e9, &(i64::MIN..=i64::MAX));
    for k in 0..30 {
        run.tick();
        run.read(&format!("glowcap regrowing {k}"));
    }
    // The vine bitten and sipped between slices.
    for k in 0..20 {
        let faces = run.s.faces.clone();
        for (j, f) in faces.into_iter().enumerate() {
            if (j + k) % 3 == 0 {
                let _ = run.s.flora.crop(f, 1e-3);
                let _ = run.s.flora.take_nectar(f, 1e-5);
            }
        }
        run.tick();
        run.read(&format!("vine bitten {k}"));
    }
    // Everything at once.
    for k in 0..60 {
        let mut rng = Rng(1000 + k);
        withdraw(&mut rng, &mut run.s);
        run.tick();
        run.read(&format!("mixed {k}"));
    }
    let newcomer_lit = run.s.flora.view().stands.iter().any(|st| st.site == newcomer && st.nectar > 0.0);
    eprintln!(
        "newcomer in flower at the end: {newcomer_lit}; heads moved under a patch: {}; {} listed, {} whole, {} full, {} stands afresh, {} blooms afresh",
        run.heads_moved, run.cached.listed, run.cached.whole, run.cached.full, run.cached.afresh, run.cached.blooms
    );
    assert!(run.cached.afresh > 0, "fixture: a built entry's wood moved");
    assert!(run.heads_moved > 0, "fixture: a beacon's head moved between two reads that built nothing whole");
}

/// **Case 1: a load, the first read on the layer as loaded, a vine sip before any plant
/// step.** The session's path loads the plants with `decode_in_world` and steps them as they
/// come (no config set again: `cubarium-session` `store::load_save`, `create::ready_sim`).
/// Since LOAD-EQUAL a loaded cover is indexed at the load, as the running layer's is (before
/// it, every flowering face was its own bloom until a consumer's sip indexed the cover): the
/// read just after the load already lists the blooms a full build lists, and a sip, with no
/// plant step and no change of the crowns' generation, regroups nothing. The read after the
/// sip must be the full build of the cover: at 1 slice (the
/// tree) and 2 slices (the cells), on the change list and on the whole read (plant clock off).
#[test]
fn a_load_then_a_vine_sip_before_any_plant_step_reads_as_a_full_build() {
    let mut failures = Vec::new();
    for (slices, clock) in [(2u32, true), (2, false), (1, true), (1, false)] {
        let seed = 43;
        let mut run = Run::new(scene(seed, 10, slices), seed, 1);
        run.clock = clock;
        run.tick_through_a_plant_step();
        let bytes = cubarium_voxel_flora::snapshot::encode(&run.s.flora);
        run.s.flora = cubarium_voxel_flora::snapshot::decode_in_world(&bytes, &run.s.world).expect("the plants load");
        run.cached = Beacons::default();
        let loaded = run.read(&format!("slices {slices} clock {clock}: just loaded"));
        let mark = run.plant_mark();
        let sipped = run.s.faces.clone().into_iter().any(|f| run.s.flora.take_nectar(f, 1e-6).is_some());
        assert!(sipped, "fixture: a vine face in flower to sip");
        run.tick();
        assert_eq!(run.plant_mark(), mark, "fixture: no plant step between the load and the read");
        let (view, fv) = (run.s.world.view(), run.s.flora.view());
        run.cached.refresh_clocked(&view, &fv, run.nf, run.clock);
        let fresh = full_build(&run.s.world, &run.s.flora, run.nf);
        assert_eq!(bloom_entries(&loaded), bloom_entries(&fresh), "a loaded cover is indexed at the load: the read just loaded lists the full build's blooms");
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            assert_law(&run.cached, &fresh, &run.s.world, &mut Rng(5), &format!("slices {slices} clock {clock}: sipped after the load"))
        }));
        if r.is_err() {
            failures.push(format!(
                "slices {slices} clock {clock}: {} bloom entries patched against the full build's {} ({} listed, {} whole, {} full)",
                bloom_entries(&run.cached), bloom_entries(&fresh), run.cached.listed, run.cached.whole, run.cached.full
            ));
        }
    }
    assert!(failures.is_empty(), "not a full build after a load and a sip: {failures:#?}");
}

/// **Case 4: dropped entries.** Every flower of the crowded cell emptied (many drops in one
/// cell, the cell left with only drops), one refilled by its own growth (a drop re-added),
/// then the rest; between, the glowcaps on the wrap columns grazed bare. The cells' nodes
/// must be the full build's (a drop bounds nothing), and the near query must find every
/// live beacon in reach on the ring, at the wrap too ([`assert_law`]).
#[test]
fn dropped_entries_bound_nothing_and_every_live_one_is_found() {
    let seed = 53;
    let mut run = Run::new(scene(seed, 10, 2), seed, 1);
    run.tick_through_a_plant_step();
    run.read("before the drops");
    let cluster = run.s.cluster.clone();
    for &f in &cluster {
        let _ = run.s.flora.take_stand_nectar(f, 1e9);
    }
    let wrap_caps: Vec<Site> = run.s.glowcaps.iter().copied().filter(|g| g.x <= 1 || g.x >= W - 2).collect();
    for &g in &wrap_caps {
        let _ = run.s.flora.take_foliage_of(g, FaceLayer::Fungus, 1e9, &(i64::MIN..=i64::MAX));
    }
    let mark = run.plant_mark();
    run.tick();
    assert_eq!(run.plant_mark(), mark, "fixture: the drops read with no plant step between");
    run.read("the crowded cell emptied");
    let lit = |run: &Run| run.cached.list.iter().filter(|b| cluster.iter().any(|s| b.x == (f64::from(s.x) + 0.5) * V && b.z == (f64::from(s.z) + 0.5) * V)).count();
    assert_eq!(lit(&run), 0, "fixture: no beacon left in the crowded cell");
    let dropped = run.cached.live.iter().filter(|&&k| k == u32::MAX).count();
    assert!(dropped >= cluster.len(), "fixture: the cell's entries dropped, not rebuilt away ({dropped} dropped, {} full builds)", run.cached.full);
    // Refilled by the plants' own steps, one stand at a time as the slices come round.
    let mut back = 0;
    for k in 0..40 {
        run.tick();
        run.read(&format!("refilling {k}"));
        back = back.max(lit(&run));
    }
    assert!(back > 0, "fixture: a dropped flower came back");
}

/// **Case 5: what rebuilds whole**, between ticks of a slices run, the law after each: a
/// rock placed over a flower, a dig beside a stand, a roof over everything, an editor command
/// (a stand seeded), `nectar_full` halved and restored, the plant clock's mode changed
/// (2 slices to whole steps and back), the plant layer saved and loaded mid-run, and a clone
/// stepped beside its original (each must be a full build of its own plants).
#[test]
fn invalidations_between_ticks_give_a_full_build() {
    let seed = 61;
    let mut run = Run::new(scene(seed, 10, 2), seed, 1);
    let mut rng = Rng(7);
    let step = |run: &mut Run, what: &str, rng: &mut Rng| {
        for k in 0..6 {
            withdraw(rng, &mut run.s);
            run.tick();
            run.read(&format!("{what} +{k}"));
        }
    };
    step(&mut run, "settle", &mut rng);
    let st = *run.s.flora.view().stands.iter().find(|s| s.nectar > 0.0).expect("fixture: a flower");
    run.s.world.apply(WorldCommand::SetMaterial { x: i64::from(st.site.x), y: (st.site.y + 6).min(H - 2), z: st.site.z, material: Material::Rock });
    step(&mut run, "rock", &mut rng);
    let st = *run.s.flora.view().stands.iter().find(|s| s.species == Species::Glowcap).expect("fixture: a glowcap");
    run.s.world.apply(WorldCommand::SetMaterial { x: i64::from((st.site.x + 1) % W), y: SY, z: st.site.z, material: Material::Air });
    step(&mut run, "dig", &mut rng);
    let wood = run.s.flora.config().species(Species::Lanternberry).wood_max * 0.5;
    let seeded = run.s.flora.apply(&run.s.world, FloraCommand::Seed { x: 5, z: 15, species: Species::Lanternberry, wood });
    eprintln!("editor seed placed: {seeded}");
    step(&mut run, "command", &mut rng);
    let nf = run.nf;
    run.nf = 0.5 * nf;
    step(&mut run, "nectar_full halved", &mut rng);
    run.nf = nf;
    step(&mut run, "nectar_full back", &mut rng);
    for slices in [1u32, 2] {
        let mut c = run.s.flora.config().clone();
        c.plant_slices = slices;
        run.s.flora.replace_config(c).expect("the config");
        step(&mut run, &format!("mode {slices}"), &mut rng);
    }
    let bytes = cubarium_voxel_flora::snapshot::encode(&run.s.flora);
    run.s.flora = cubarium_voxel_flora::snapshot::decode_in_world(&bytes, &run.s.world).expect("the plants load");
    run.cached = Beacons::default();
    step(&mut run, "loaded", &mut rng);
    // A clone beside its original: both stepped alike, each read against its own plants.
    let mut twin = Run { s: Scene {
        world: run.s.world.clone(), flora: run.s.flora.clone(), faces: run.s.faces.clone(), flowering: run.s.flowering.clone(),
        glowcaps: run.s.glowcaps.clone(), cluster: run.s.cluster.clone(),
    }, cached: run.cached.clone(), rng: Rng(9), threads: 1, nf: run.nf, clock: true, last: None, heads_moved: 0 };
    for k in 0..12 {
        let mut a = Rng(500 + k);
        let mut b = Rng(500 + k);
        withdraw(&mut a, &mut run.s);
        withdraw(&mut b, &mut twin.s);
        run.tick();
        twin.tick();
        run.read(&format!("original beside its clone {k}"));
        twin.read(&format!("the clone {k}"));
    }
    let roof = |run: &mut Run| {
        for z in 0..D {
            for x in 0..i64::from(W) {
                run.s.world.apply(WorldCommand::SetMaterial { x, y: H - 3, z, material: Material::Rock });
            }
        }
    };
    roof(&mut run);
    step(&mut run, "roof", &mut rng);
}

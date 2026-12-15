//! **PATCH-FOLLOW, the independent pass on the beacons**: the beacon list patched from the
//! cover's listed slots (only the blooms a reshape touched re-read) must be, after every read,
//! what a full build gives from the plants as they stand.
//!
//! The reference is a full build **in whole-read mode** (`plant_clock` off): it never builds
//! the ordered spread index, so its list is the build's own order, its cells index list
//! places, and nothing of the patched path's machinery (slots, slabs, bloom keys) is in it.
//! The patched list is read the way the animals read it: rank by rank through
//! [`Beacons::ordered_entry`], the near query, the strongest flowers (at random points and
//! at the midpoints of pairs of flowers, where ties fall) and the floor query.
//!
//! The scene grows a latticevine over a wall in flower with small blooms (pieces of about two
//! faces), so its own spread steps cover faces that split and merge blooms and hand a bloom's
//! first slot to another; a cut through the wall clears faces in later steps (the swapped
//! tail). Read every tick and every 3 and 7 ticks (several reshapes, and several plant steps,
//! between two reads), at 1, 2 and 8 threads, 2 and 20 slices. Fixture counts assert that
//! listed reads met reshapes, moved bloom keys and cleared faces.

use super::*;
use cubarium_voxel::weather::DayClock;
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::{Command as FloraCommand, Face, FaceDir, Flora, FloraConfig, Site, SpurPhase, VineSeed};

const V: f64 = 0.25;
const W: u32 = 24;
const H: u32 = 20;
const D: u32 = 12;
const SY: u32 = 3;
const WALL_X: u32 = 12;
const WALL_TOP: u32 = SY + 7;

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
    flowering: Vec<Site>,
}

fn scene(seed: u64, step_every: u32, slices: u32) -> Scene {
    let mut rng = Rng(seed);
    let mut world = World::empty(VoxelConfig {
        width: W,
        height: H,
        depth: D,
        voxel_m: V,
        seed,
        day: DayClock { start_hour: 10.0, ..DayClock::default() },
        soil_hold_deg: 0.0,
        ..VoxelConfig::default()
    });
    let m = cubarium_voxel::Materials::DEFAULT;
    let water = m.field_capacity(Material::Soil) * m.pore_capacity(Material::Soil) * world.config().voxel_volume();
    for z in 0..D {
        for x in 0..i64::from(W) {
            for y in 1..=SY {
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
                world.apply(WorldCommand::AddWater { x, y, z, volume_m3: water });
            }
        }
        for y in SY + 1..=WALL_TOP {
            world.apply(WorldCommand::SetMaterial { x: i64::from(WALL_X), y, z, material: Material::Rock });
        }
    }
    let mut fc = FloraConfig { step_every, plant_slices: slices, plant_slice_tile: 4, ..FloraConfig::default() };
    for sp in [Species::Bloomcrown, Species::Lanternberry] {
        fc.species_mut(sp).nectar_per_s = 1e-3;
        fc.species_mut(sp).nectar_cap = 2e-3;
    }
    // Small blooms: a patch of four faces or more is cut into pieces of about two, so a face
    // covered or cleared re-cuts its neighbours' blooms.
    fc.latticevine.faces_per_bloom = 2.0;
    let mut flora = Flora::new(fc);
    let mut flowering = Vec::new();
    let mut seed_at = |flora: &mut Flora, x: u32, z: u32, sp: Species, rng: &mut Rng| {
        let wood = flora.config().species(sp).wood_max * (0.3 + 0.4 * rng.unit());
        if sp == Species::Glowcap {
            let caps = flora.config().mycelium.troop_min_kg;
            let _ = flora.seed_troop(&world, Site { x, y: SY, z }, caps, caps);
        } else if flora.apply(&world, FloraCommand::Seed { x: i64::from(x), z, species: sp, wood }) {
            flowering.push(Site { x, y: SY, z });
        }
    };
    // Stands in the wrap columns and scattered, away from the wall.
    for (x, z, sp) in [(0u32, 2u32, Species::Bloomcrown), (W - 1, 3, Species::Lanternberry), (0, 8, Species::Glowcap), (W - 1, 9, Species::Bloomcrown)] {
        seed_at(&mut flora, x, z, sp, &mut rng);
    }
    for k in 0..16 {
        let x = 1 + rng.below(u64::from(W - 2)) as u32;
        if (WALL_X - 2..=WALL_X + 1).contains(&x) {
            continue;
        }
        let sp = [Species::Bloomcrown, Species::Lanternberry, Species::Glowcap][k % 3];
        seed_at(&mut flora, x, rng.below(u64::from(D)) as u32, sp, &mut rng);
    }
    // The vine: a sparse start over the wall's face, every covered face in flower, so that its
    // growth fills gaps (blooms merge) and cuts big patches (blooms split).
    let first = Face::new(WALL_X, SY + 1, 0, FaceDir::NegX);
    let id = flora
        .seed_vine(&world, VineSeed { root: Site { x: WALL_X - 1, y: SY, z: 0 }, first, reserve: 200.0, lineage: None })
        .expect("fixture: the vine");
    // A connected block over z 0..7 and four rows (each face next to one covered before it),
    // the rest of the wall left for the vine to grow over.
    let mut faces = vec![first];
    for z in 0..7 {
        for y in SY + 1..=SY + 4 {
            let f = Face::new(WALL_X, y, z, FaceDir::NegX);
            if f != first && flora.cover_face(&world, id, f, 1.0) {
                faces.push(f);
            }
        }
    }
    assert!(faces.len() >= 20, "fixture: the vine's block ({} faces)", faces.len());
    for &f in &faces {
        if rng.below(3) != 0 {
            assert!(flora.set_spur(f, SpurPhase::Flower, 1e-4 * (0.2 + rng.unit())), "fixture: a flower on {f:?}");
        }
    }
    for _ in 0..2 * step_every {
        world.step();
        flora.step_clocked(&mut world, 1);
    }
    assert!(flowering.len() >= 6, "fixture: flowering stands ({})", flowering.len());
    Scene { world, flora, flowering }
}

fn bits(b: &Beacon) -> (BeaconKind, [u64; 5], bool, u64) {
    (b.kind, [b.x, b.y_m, b.z, b.sky, b.power].map(f64::to_bits), b.moving, b.body)
}

/// The reference: a full build in whole-read mode.
fn whole_build(world: &World, flora: &Flora, nf: f64) -> Beacons {
    let mut b = Beacons::default();
    b.refresh_clocked(&world.view(), &flora.view(), nf, false);
    assert_eq!(b.full, 1, "the reference is a full build");
    assert!(b.spread.is_none() && b.grid.is_some(), "the reference: cells, no spread index");
    b
}

/// The bloom entries' first slots in the reference, in list order.
fn bloom_firsts(b: &Beacons) -> Vec<u32> {
    b.sources
        .iter()
        .filter_map(|s| match *s {
            Source::Bloom { first, .. } => Some(b.members[first as usize].0),
            _ => None,
        })
        .collect()
}

/// **The law**, read as the animals read: `cached` against the whole-mode full build `fresh`.
fn assert_law(cached: &Beacons, fresh: &Beacons, world: &World, rng: &mut Rng, what: &str) {
    let n = fresh.list.len();
    assert_eq!(cached.list.len(), n, "{what}: the list's length");
    for k in 0..n {
        let (b, share) = cached.ordered_entry(k);
        assert_eq!(bits(b), bits(&fresh.list[k]), "{what}: the entry at rank {k}");
        assert_eq!(share.to_bits(), fresh.scent[k].to_bits(), "{what}: the share at rank {k}");
    }
    let entry = |b: &Beacons, k: usize| bits(b.ordered_entry(k).0);
    let (g, f) = (cached.grid.as_ref().unwrap(), fresh.grid.as_ref().unwrap());
    let ((gd, gl, gc), (fd, fl, fc)) = (g.parts(), f.parts());
    assert_eq!(gd, fd, "{what}: the levels' shapes");
    for (l, (a, b)) in gl.iter().zip(fl).enumerate() {
        for (i, (x, y)) in a.iter().zip(b).enumerate() {
            let agg = |a: &crate::beacon_grid::Agg| (a.lo.map(f64::to_bits), a.hi.map(f64::to_bits), a.max_share.to_bits(), a.sum_share.to_bits(), a.count);
            assert_eq!(agg(x), agg(y), "{what}: node {i} of level {l}");
        }
    }
    let mapped: Vec<Vec<usize>> = gc.iter().map(|c| c.iter().filter_map(|&i| cached.live_at(i as usize)).collect()).collect();
    let want: Vec<Vec<usize>> = fc.iter().map(|c| c.iter().filter_map(|&i| fresh.live_at(i as usize)).collect()).collect();
    assert_eq!(mapped, want, "{what}: the cells' live entries as ranks");
    let ring = world.view().config.wrap_m();
    let mut points: Vec<(f64, f64, f64)> = (0..6)
        .map(|_| (rng.unit() * f64::from(W) * V, f64::from(SY) * V + rng.unit() * 8.0 * V, rng.unit() * f64::from(D) * V))
        .collect();
    // Midpoints of pairs of flowers (on the ring): equal shares tie there.
    let flowers: Vec<&Beacon> = fresh.list.iter().filter(|b| b.kind == BeaconKind::Flower).collect();
    for _ in 0..6 {
        if flowers.len() >= 2 {
            let (a, b) = (flowers[rng.below(flowers.len() as u64) as usize], flowers[rng.below(flowers.len() as u64) as usize]);
            let (dx, dz) = ring.delta((a.x, a.z), (b.x, b.z));
            points.push(((a.x + 0.5 * dx).rem_euclid(f64::from(W) * V), 0.5 * (a.y_m + b.y_m), (a.z + 0.5 * dz).rem_euclid(f64::from(D) * V)));
        }
    }
    for p in points {
        let dist = |b: &Beacon| {
            let (dx, dz) = ring.delta((p.0, p.2), (b.x, b.z));
            let dy = b.y_m - p.1;
            (dx * dx + dy * dy + dz * dz).sqrt()
        };
        for r in [2.0 * V, 8.0 * V] {
            let brute: Vec<usize> = (0..n).filter(|&k| dist(&fresh.list[k]) <= r).collect();
            let got: Vec<usize> = cached.nearby(p, ring, r).into_iter().filter(|&k| dist(cached.ordered_entry(k).0) <= r).collect();
            assert_eq!(got, brute, "{what}: the beacons within {r} of {p:?}");
        }
        for (spread, limit) in [(0.3, 1), (0.8, 2), (2.0, 12)] {
            let threshold = 1e-5 * rng.unit();
            let strongest = |b: &Beacons| -> Vec<_> { b.strongest_flowers(p, ring, V, 1.0, spread, 1.0, threshold, limit).into_iter().map(|k| entry(b, k)).collect() };
            assert_eq!(strongest(cached), strongest(fresh), "{what}: the strongest {limit} flowers at {p:?}");
            for floor in [1e-3, 0.1, 1.0] {
                assert_eq!(
                    cached.flowers_reach_floor(p, ring, V, 1.0, spread, 1.0, threshold, floor),
                    fresh.flowers_reach_floor(p, ring, V, 1.0, spread, 1.0, threshold, floor),
                    "{what}: the floor {floor} at {p:?}"
                );
            }
        }
    }
}

/// What the runs met: listed reads after reshapes, those that moved bloom keys, those after
/// faces were cleared.
#[derive(Default, Debug)]
struct Met {
    listed_reshaped: u32,
    keys_moved: u32,
    cleared: u32,
}

fn run(seed: u64, slices: u32, step_every: u32, threads: usize, every: u32, met: &mut Met) {
    let mut s = scene(seed, step_every, slices);
    let nf = crate::FaunaConfig::default().scent.nectar_full;
    let mut cached = Beacons::default();
    let mut rng = Rng(seed ^ 0xb10c);
    let mut last: Option<(u64, Vec<u32>, Vec<Face>)> = None;
    for tick in 0..500u32 {
        // Sips at stands (some to empty) and small sips at vine faces.
        for _ in 0..2 {
            let site = s.flowering[rng.below(s.flowering.len() as u64) as usize];
            let _ = s.flora.take_stand_nectar(site, if rng.below(3) == 0 { 1e9 } else { 2e-4 * rng.unit() });
        }
        let faces: Vec<Face> = s.flora.view().cover.iter().map(|c| c.face).collect();
        if !faces.is_empty() {
            let f = faces[rng.below(faces.len() as u64) as usize];
            let _ = s.flora.take_nectar(f, 3e-6 * rng.unit());
        }
        // Cuts through the wall: the faces on them lose their support and are cleared by
        // later spread steps (slots swapped from the tail).
        let cut = match tick {
            150 => Some((2..5, SY + 2..=SY + 3)),
            320 => Some((0..2, SY + 1..=SY + 1)),
            _ => None,
        };
        if let Some((zs, ys)) = cut {
            for z in zs {
                for y in ys.clone() {
                    s.world.apply(WorldCommand::SetMaterial { x: i64::from(WALL_X), y, z, material: Material::Air });
                }
            }
        }
        s.world.step();
        s.flora.step_clocked(&mut s.world, threads);
        if tick % every != every - 1 {
            continue;
        }
        let (full, blooms) = (cached.full, cached.blooms);
        let (view, fv) = (s.world.view(), s.flora.view());
        cached.refresh_clocked(&view, &fv, nf, true);
        let fresh = whole_build(&s.world, &s.flora, nf);
        let what = format!("seed {seed} slices {slices} threads {threads} every {every} tick {tick}");
        assert_law(&cached, &fresh, &s.world, &mut rng, &what);
        let reshapes = fv.cover.reshapes();
        let firsts = bloom_firsts(&fresh);
        let slots: Vec<Face> = fv.cover.iter().map(|c| c.face).collect();
        if let Some((r, f, was)) = &last
            && cached.full == full
            && cached.blooms == blooms
            && *r != reshapes
        {
            met.listed_reshaped += 1;
            met.keys_moved += u32::from(*f != firsts);
            met.cleared += u32::from(slots.len() < was.len() || slots.iter().zip(was).any(|(a, b)| a != b));
        }
        last = Some((reshapes, firsts, slots));
    }
}

/// **The patched beacons are a full build however rarely they are read** while the vine's
/// own steps split and merge its blooms and clear faces.
#[test]
fn the_beacons_are_a_full_build_while_blooms_split_merge_and_clear_between_rare_reads() {
    let mut met = Met::default();
    for (seed, slices, step_every, threads, every) in
        [(3u64, 20u32, 20u32, 1usize, 1u32), (5, 20, 20, 8, 3), (7, 2, 10, 2, 1), (11, 2, 10, 1, 7), (13, 20, 20, 2, 7)]
    {
        run(seed, slices, step_every, threads, every, &mut met);
    }
    eprintln!("{met:?}");
    assert!(met.listed_reshaped > 10, "fixture: listed reads after reshapes ({met:?})");
    assert!(met.keys_moved > 3, "fixture: listed reads whose bloom keys moved ({met:?})");
    assert!(met.cleared > 0, "fixture: listed reads after faces were cleared ({met:?})");
}

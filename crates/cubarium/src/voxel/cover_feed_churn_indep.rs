//! COVER-CHURN (independent pass): a brick is rebuilt only when something its look reads has
//! changed, and each brick's place-only noise and paint are kept between builds. The law:
//! **after any sequence of world changes, every brick's every level and all paint equal a build
//! from scratch of the final world** ([`build_reference`]: a fresh cache, no input-hash skip, no
//! cells-hash reuse, no kept noise; the looks' own `cells`/`clump`/`ground` rules draw).
//!
//! The reference shares the grouping, the neighbours, the cell placement, `grid_of`, the model
//! builders and `fine.rs` with the incremental build, so it cannot see a fault there; the tests
//! below the property test check those shared parts against oracles of their own (the buried
//! moss faces against the world, the palette against the cells' colours).
//!
//! The fixture is a small world held as ground heights plus dug or filled voxels; every face's
//! solid mask is read from it as `CoverFace::solid` documents, so masks agree as a real read's do.
use super::*;
use cubarium_gpu::fine::{word_face, word_voxel};
use cubarium_voxel_flora::FloraConfig;
use std::collections::{BTreeMap, BTreeSet};

/// splitmix64: the fixture's only randomness, seeded per case.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    fn pick<T: Copy>(&mut self, xs: &[T]) -> T {
        xs[self.below(xs.len() as u64) as usize]
    }
}

/// One species' stock on one column (its face sits on the column's ground).
#[derive(Clone, Copy, Debug)]
struct Plant {
    cover: f32,
    fill: f32,
    size: f32,
    cured: bool,
    /// Which of four colour sets (0: the species' own).
    tint: u32,
    moisture: f32,
    defence: f32,
    stripped: bool,
    parcel: f32,
}

const COVERS: [f32; 6] = [0.0, 0.25, 0.6, 0.85, 1.0, 1.0];
const FILLS: [f32; 6] = [0.0, 0.2, 0.45, 0.7, 0.9, 1.0];
const SIZES: [f32; 5] = [0.0, 0.3, 0.65, 1.0, 1.0];

impl Plant {
    fn random(rng: &mut Rng) -> Plant {
        Plant {
            cover: rng.pick(&COVERS),
            fill: rng.pick(&FILLS),
            size: rng.pick(&SIZES),
            cured: rng.below(6) == 0,
            tint: rng.below(4) as u32,
            moisture: rng.below(101) as f32 / 100.0,
            defence: rng.below(101) as f32 / 100.0,
            stripped: rng.below(4) == 0,
            parcel: rng.below(101) as f32 / 50.0,
        }
    }
    /// Full and green: a plant that surely draws.
    fn full() -> Plant {
        Plant { cover: 1.0, fill: 1.0, size: 1.0, cured: false, tint: 0, moisture: 0.5, defence: 0.0, stripped: false, parcel: 0.0 }
    }
}

/// A small world: each column's ground top (the support), voxels flipped from the ground's
/// solidity (dug out below it, filled above it), and the plants by `(x, z, look)`.
#[derive(Clone)]
struct World {
    width: u32,
    height: u32,
    depth: u32,
    wrap_z: bool,
    ground: Vec<u32>,
    flipped: BTreeSet<[u32; 3]>,
    plants: BTreeMap<(u32, u32, usize), Plant>,
}

impl World {
    fn flat(width: u32, height: u32, depth: u32, wrap_z: bool, ground: u32) -> World {
        World { width, height, depth, wrap_z, ground: vec![ground; (width * depth) as usize], flipped: BTreeSet::new(), plants: BTreeMap::new() }
    }

    fn col(&self, x: u32, z: u32) -> usize {
        (x + self.width * z) as usize
    }

    /// Whether a world voxel is solid: `x` wraps, `z` wraps or reads solid past the edge, and
    /// past the top or bottom reads solid (as `CoverFace::solid` says).
    fn solid(&self, x: i64, y: i64, z: i64) -> bool {
        if y < 0 || y >= i64::from(self.height) {
            return true;
        }
        let z = if self.wrap_z { z.rem_euclid(i64::from(self.depth)) } else { z };
        if z < 0 || z >= i64::from(self.depth) {
            return true;
        }
        let (x, y, z) = (x.rem_euclid(i64::from(self.width)) as u32, y as u32, z as u32);
        (y <= self.ground[self.col(x, z)]) != self.flipped.contains(&[x, y, z])
    }

    /// The face's solid mask, bit `dy * 9 + (dz + 1) * 3 + (dx + 1)` ([`CoverFace::solid`]).
    fn mask(&self, s: Site) -> u64 {
        let mut m = 0;
        for dy in 0..4i64 {
            for dz in -1..=1i64 {
                for dx in -1..=1i64 {
                    if self.solid(i64::from(s.x) + dx, i64::from(s.y) + dy, i64::from(s.z) + dz) {
                        m |= 1 << (dy * 9 + (dz + 1) * 3 + (dx + 1));
                    }
                }
            }
        }
        m
    }

    fn site(&self, x: u32, z: u32) -> Site {
        Site { x, y: self.ground[self.col(x, z)], z }
    }

    fn faces(&self) -> CoverFaces {
        let config = FloraConfig::default();
        let mut faces: Vec<CoverFace> = self.plants.iter().map(|(&(x, z, look), p)| {
            let species = SPECIES[look];
            let c = colours(&config, species);
            let k = p.tint;
            let colours = Colours { wood: c.wood ^ (k * 0x01_02_03), crown: c.crown ^ (k * 0x03_01_02),
                heart: c.heart ^ (k * 0x02_03_01), straw: c.straw ^ (k * 0x01_01_01) };
            let site = self.site(x, z);
            let face = FaceIn { site, species, cover: p.cover, fill: p.fill, size: p.size, cured: p.cured,
                moisture: p.moisture, defence: p.defence, stripped: p.stripped, parcel: p.parcel, colours };
            CoverFace { face, solid: self.mask(site) }
        }).collect();
        faces.sort_by_key(|f| (f.face.site, f.face.species.index()));
        CoverFaces { faces, width: self.width, height: self.height, depth: self.depth, wrap_z: self.wrap_z, tick: 0 }
    }
}

/// Where two builds differ, if they do: the bricks (key, faces, mean support, anchor, every
/// level of the model, then the whole model with its bounds and palette) and all the paint.
fn difference(got: &Built, want: &Built) -> Option<String> {
    let keys = |b: &Built| b.bricks.iter().map(|x| x.key).collect::<Vec<_>>();
    if keys(got) != keys(want) {
        return Some(format!("brick keys {:?}\n  afresh {:?}", keys(got), keys(want)));
    }
    for (g, w) in got.bricks.iter().zip(&want.bricks) {
        if (g.faces, g.y.to_bits(), g.pos.map(f32::to_bits)) != (w.faces, w.y.to_bits(), w.pos.map(f32::to_bits)) {
            return Some(format!("brick {:?}: faces, mean support or anchor", w.key));
        }
        if g.model.levels.len() != w.model.levels.len() {
            return Some(format!("brick {:?}: {} levels, afresh {}", w.key, g.model.levels.len(), w.model.levels.len()));
        }
        for (k, (a, b)) in g.model.levels.iter().zip(w.model.levels.iter()).enumerate() {
            if a != b {
                return Some(format!("brick {:?} level {k}: {} faces, afresh {}", w.key, a.faces.len(), b.faces.len()));
            }
        }
        if *g.model != *w.model {
            return Some(format!("brick {:?}: model bounds or palette", w.key));
        }
    }
    let flat = |b: &Built| b.flat.iter().map(|p| (p.site, p.rgba)).collect::<Vec<_>>();
    let quarters = |b: &Built| b.quarters.iter().map(|q| (q.site, q.rgba)).collect::<Vec<_>>();
    if flat(got) != flat(want) {
        let at = flat(got).iter().zip(flat(want).iter()).position(|(a, b)| a != b);
        return Some(format!("flat paint ({} vs {} entries, first difference at {at:?})", got.flat.len(), want.flat.len()));
    }
    if quarters(got) != quarters(want) {
        let at = quarters(got).iter().zip(quarters(want).iter()).position(|(a, b)| a != b);
        return Some(format!("quarter paint ({} vs {} entries, first difference at {at:?})", got.quarters.len(), want.quarters.len()));
    }
    None
}

/// A small pool for the builds (they run on rayon), so the suite does not take every core.
fn pool() -> rayon::ThreadPool {
    rayon::ThreadPoolBuilder::new().num_threads(2).build().expect("a test pool")
}

/// The fixture's world for a seed: 24 x 16 columns (three bricks by two; `x` always wraps, `z`
/// wraps on even seeds), ground 3 to 5 high, about two columns in five planted, some with two
/// species.
fn seeded_world(seed: u64, rng: &mut Rng) -> World {
    let mut w = World::flat(24, 16, 16, seed % 2 == 0, 3);
    for z in 0..w.depth {
        for x in 0..w.width {
            let c = w.col(x, z);
            w.ground[c] = 3 + (x / 4 + z / 3) % 2 + u32::from(rng.below(5) == 0);
            if rng.below(5) < 2 {
                let look = rng.below(3) as usize;
                w.plants.insert((x, z, look), Plant::random(rng));
                if rng.below(4) == 0 {
                    w.plants.insert((x, z, (look + 1) % 3), Plant::random(rng));
                }
            }
        }
    }
    w
}

/// One random world change, aimed where a skipped brick would hide; returns what it did.
fn edit(w: &mut World, rng: &mut Rng, stash: &mut Vec<((u32, u32, usize), Plant)>) -> String {
    let keys: Vec<(u32, u32, usize)> = w.plants.keys().copied().collect();
    let any = |rng: &mut Rng| (!keys.is_empty()).then(|| keys[rng.below(keys.len() as u64) as usize]);
    let free_in = |w: &World, rng: &mut Rng, bx: u32, bz: u32, look: usize| {
        (0..20).map(|_| (bx * BRICK + rng.below(8) as u32, bz * BRICK + rng.below(8) as u32))
            .find(|&(x, z)| !w.plants.contains_key(&(x, z, look)))
    };
    match rng.below(13) {
        // A field a look reads, on one face.
        0 | 1 => {
            let Some(k) = any(rng) else { return "none".into() };
            let p = w.plants.get_mut(&k).expect("a plant");
            match rng.below(5) {
                0 => p.cover = rng.pick(&COVERS),
                1 => p.fill = rng.pick(&FILLS),
                2 => p.size = rng.pick(&SIZES),
                3 => p.cured = !p.cured,
                _ => p.tint = (p.tint + 1 + rng.below(3) as u32) % 4,
            }
            format!("visible field at {k:?}")
        }
        // A plant step: the fields no look reads move everywhere.
        2 => {
            for p in w.plants.values_mut() {
                p.moisture = rng.below(101) as f32 / 100.0;
                p.defence = rng.below(101) as f32 / 100.0;
                p.stripped = rng.below(4) == 0;
                p.parcel = rng.below(101) as f32 / 50.0;
            }
            "unread fields everywhere".into()
        }
        3 => {
            let (x, z, look) = (rng.below(u64::from(w.width)) as u32, rng.below(u64::from(w.depth)) as u32, rng.below(3) as usize);
            w.plants.insert((x, z, look), Plant::random(rng));
            format!("plant at {:?}", (x, z, look))
        }
        4 => {
            let Some(k) = any(rng) else { return "none".into() };
            w.plants.remove(&k);
            format!("removed {k:?}")
        }
        // A face goes and another comes in the same brick: the count stays, the places change.
        5 => {
            let Some(k) = any(rng) else { return "none".into() };
            let Some((x, z)) = free_in(w, rng, k.0 / BRICK, k.1 / BRICK, k.2) else { return "none".into() };
            let p = w.plants.remove(&k).expect("a plant");
            w.plants.insert((x, z, k.2), p);
            format!("moved {k:?} to {:?} in its brick", (x, z))
        }
        // A face moves to another brick.
        6 => {
            let Some(k) = any(rng) else { return "none".into() };
            let (bx, bz) = ((k.0 / BRICK + 1 + rng.below(2) as u32) % (w.width / BRICK), (k.1 / BRICK + 1) % (w.depth / BRICK));
            let Some((x, z)) = free_in(w, rng, bx, bz, k.2) else { return "none".into() };
            let p = w.plants.remove(&k).expect("a plant");
            w.plants.insert((x, z, k.2), p);
            format!("moved {k:?} to {:?} in another brick", (x, z))
        }
        // Dig or fill a voxel a face's mask sees, the plants unchanged; a third of the time the
        // support itself (its moss contact faces unburied, or buried again).
        7 | 8 => {
            let Some(k) = any(rng) else { return "none".into() };
            let s = w.site(k.0, k.1);
            let (dx, dy, dz) = if rng.below(3) == 0 { (0, 0, 0) } else {
                (rng.below(3) as i64 - 1, rng.below(4) as i64, rng.below(3) as i64 - 1)
            };
            let z = i64::from(s.z) + dz;
            let z = if w.wrap_z { z.rem_euclid(i64::from(w.depth)) } else { z };
            if z < 0 || z >= i64::from(w.depth) {
                return "none".into();
            }
            let v = [(i64::from(s.x) + dx).rem_euclid(i64::from(w.width)) as u32, s.y + dy as u32, z as u32];
            if !w.flipped.remove(&v) {
                w.flipped.insert(v);
            }
            format!("flipped voxel {v:?}")
        }
        // The ground under a face rises or falls: the face moves up or down, its neighbours' rise
        // changes.
        9 => {
            let Some(k) = any(rng) else { return "none".into() };
            let c = w.col(k.0, k.1);
            let up = rng.below(2) == 0;
            w.ground[c] = if up { (w.ground[c] + 1).min(w.height - 6) } else { w.ground[c].saturating_sub(1).max(1) };
            format!("ground at {:?} {}", (k.0, k.1), if up { "up" } else { "down" })
        }
        // Two faces of one brick swap what they hold: the same values in other places.
        10 => {
            let Some(a) = any(rng) else { return "none".into() };
            let mates: Vec<_> = keys.iter().copied()
                .filter(|b| *b != a && b.2 == a.2 && b.0 / BRICK == a.0 / BRICK && b.1 / BRICK == a.1 / BRICK).collect();
            if mates.is_empty() {
                return "none".into();
            }
            let b = mates[rng.below(mates.len() as u64) as usize];
            let (pa, pb) = (w.plants[&a], w.plants[&b]);
            w.plants.insert(a, pb);
            w.plants.insert(b, pa);
            format!("swapped {a:?} and {b:?}")
        }
        // A column on a brick edge or the world's seam changes: the brick beside it reads it.
        11 => {
            let x = rng.pick(&[0, 7, 8, 15, 16, 23]);
            let any_z = rng.below(16) as u32;
            let z = rng.pick(&[0, 7, 8, 15, any_z]);
            let look = rng.below(3) as usize;
            match w.plants.get_mut(&(x, z, look)) {
                Some(p) if rng.below(3) > 0 => p.cover = rng.pick(&COVERS),
                Some(_) => { w.plants.remove(&(x, z, look)); }
                None => { w.plants.insert((x, z, look), Plant::random(rng)); }
            }
            format!("edge column {:?}", (x, z, look))
        }
        // A brick dies out (kept aside), or the one that died comes back.
        _ => {
            if !stash.is_empty() && rng.below(2) == 0 {
                let back = std::mem::take(stash);
                let n = back.len();
                for (k, p) in back {
                    w.plants.entry(k).or_insert(p);
                }
                return format!("a dead brick's {n} plants back");
            }
            let Some(k) = any(rng) else { return "none".into() };
            let gone: Vec<_> = keys.iter().copied()
                .filter(|b| b.2 == k.2 && b.0 / BRICK == k.0 / BRICK && b.1 / BRICK == k.1 / BRICK).collect();
            for b in &gone {
                stash.push((*b, w.plants.remove(b).expect("a plant")));
            }
            format!("brick of {k:?} died ({} plants)", gone.len())
        }
    }
}

/// **The law, over random edit sequences**: through one cache, after every step of one to three
/// random world changes, the incremental build equals the build afresh of that step's world,
/// every brick's every level and all paint. Seeds `0..64` (more with
/// `CUBARIUM_CHURN_SEEDS=n`); a failure names its seed, step and the edits that led there.
#[test]
fn any_sequence_of_world_changes_builds_what_a_fresh_build_of_the_final_world_draws() {
    let seeds: u64 = std::env::var("CUBARIUM_CHURN_SEEDS").ok().and_then(|v| v.parse().ok()).unwrap_or(64);
    let (mut reused, mut redrawn_with_kept_noise, mut looks_seen) = (0usize, 0usize, [false; 3]);
    pool().install(|| {
        for seed in 0..seeds {
            let mut rng = Rng(seed.wrapping_mul(0x2545_f491_4f6c_dd1d) ^ 0x00c0_7e2c_4a11_0000);
            let mut world = seeded_world(seed, &mut rng);
            let mut cache = BrickCache::default();
            let mut stash = Vec::new();
            let mut log: Vec<String> = Vec::new();
            for step in 0..10 {
                if step > 0 {
                    let n = 1 + rng.below(3);
                    let did: Vec<String> = (0..n).map(|_| edit(&mut world, &mut rng, &mut stash)).collect();
                    log.push(format!("step {step}: {}", did.join("; ")));
                }
                let faces = world.faces();
                let got = build(&faces, &mut cache).expect("built");
                let want = build_reference(&faces).expect("built afresh");
                if let Some(d) = difference(&got, &want) {
                    panic!("seed {seed} step {step}: the incremental build differs from the build afresh: {d}\n  edits:\n    {}",
                        log.join("\n    "));
                }
                for b in &want.bricks {
                    looks_seen[usize::from(b.key.look)] = true;
                }
                if step > 0 {
                    reused += got.reused;
                    redrawn_with_kept_noise += got.counts.cells_made.iter().sum::<usize>() - got.counts.noise_made;
                }
            }
        }
    });
    // The fixture exercises the caches it is meant to test, not only fresh builds.
    assert_eq!(looks_seen, [true; 3], "fixture: every look drawn");
    assert!(reused > 0, "fixture: some brick kept from the last build");
    assert!(redrawn_with_kept_noise > 0, "fixture: some brick redrawn with its kept noise");
}

/// Build `world` through `cache` and afresh, require them equal, and hand back the fresh one.
fn build_both(world: &World, cache: &mut BrickCache, what: &str) -> Built {
    let faces = world.faces();
    let got = build(&faces, cache).expect("built");
    let want = build_reference(&faces).expect("built afresh");
    if let Some(d) = difference(&got, &want) {
        panic!("{what}: the incremental build differs from the build afresh: {d}");
    }
    want
}

/// The brick's model as drawn (`None`: the brick draws nothing).
fn drawn(b: &Built, key: BrickKey) -> Option<Model> {
    b.bricks.iter().find(|x| x.key == key).map(|x| (*x.model).clone())
}

fn model_of(b: &Built, key: BrickKey) -> Arc<Model> {
    b.bricks.iter().find(|x| x.key == key).unwrap_or_else(|| panic!("brick {key:?} drawn")).model.clone()
}

/// **A velvetpad brick follows a change in the column beside it**, across a brick edge, across
/// the world's `x` seam and across a wrapped `z` seam, its own faces untouched. Each watched face
/// has one edge neighbour, the column across the edge; that neighbour's cover going to 0 leaves
/// the face with no covered edge neighbour (its bed takes its lone centre), so the afresh drawing
/// of the watched brick must change (checked, so the test is not empty) and the incremental
/// build must equal it.
#[test]
fn a_moss_brick_follows_a_neighbour_column_across_its_edge_and_the_seams() {
    pool().install(|| {
        let mut w = World::flat(24, 16, 16, true, 3);
        for (x, z) in [(7, 4), (8, 4), (23, 4), (0, 4), (12, 15), (12, 0)] {
            w.plants.insert((x, z, 1), Plant::full());
        }
        // A 2 x 2 patch in each watched brick, away from the watched faces, so the brick draws.
        for (x0, z0) in [(3, 1), (19, 1), (9, 10)] {
            for (dx, dz) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                w.plants.insert((x0 + dx, z0 + dz, 1), Plant::full());
            }
        }
        let mut cache = BrickCache::default();
        let key = |x: u32, z: u32| BrickKey::of(1, Site { x, y: 3, z });
        let mut last = build_both(&w, &mut cache, "first");
        let cases: [(&str, (u32, u32), BrickKey); 3] = [
            ("x = 8 bare; brick x 0 holds x = 7", (8, 4), key(7, 4)),
            ("x = 0 bare; brick x 16 holds x = 23 across the seam", (0, 4), key(23, 4)),
            ("z = 0 bare; brick z 8 holds z = 15 across the wrapped seam", (12, 0), key(12, 15)),
        ];
        for (what, (x, z), watched) in cases {
            w.plants.get_mut(&(x, z, 1)).expect("a plant").cover = 0.0;
            let now = build_both(&w, &mut cache, what);
            assert_ne!(drawn(&now, watched), drawn(&last, watched), "{what}: the watched brick's drawing changes (fixture)");
            last = now;
        }
        // The neighbour full again, then gone, then back one voxel higher (its rise not 0).
        w.plants.insert((8, 4, 1), Plant::full());
        let full = build_both(&w, &mut cache, "x = 8 full again");
        assert_ne!(drawn(&full, key(7, 4)), drawn(&last, key(7, 4)), "x = 8 full again: brick x 0 changes (fixture)");
        w.plants.remove(&(8, 4, 1));
        build_both(&w, &mut cache, "x = 8 gone");
        w.plants.insert((8, 4, 1), Plant::full());
        build_both(&w, &mut cache, "x = 8 back");
        let c = w.col(8, 4);
        w.ground[c] += 1;
        build_both(&w, &mut cache, "x = 8 one voxel higher");
    });
}

/// **Values swapped between places are another brick**: two faces of one brick (meadow, then
/// velvetpad) swap their stocks, then every face of the look swaps its cover and fill. Each build equals the build afresh, and
/// (so the check is not empty) each swap changes the afresh drawing.
#[test]
fn the_same_values_in_other_places_are_not_taken_for_the_same_brick() {
    pool().install(|| {
        let mut w = World::flat(24, 16, 16, false, 3);
        let a = Plant { cover: 0.3, fill: 1.0, size: 0.4, ..Plant::full() };
        let b = Plant { cover: 1.0, fill: 0.3, size: 1.0, ..Plant::full() };
        // A row of meadow at z 2 and a patch of velvetpad at z 3..7, all full but for the two
        // faces at x 2 and 3 of each.
        let rest = Plant { cover: 0.8, ..Plant::full() };
        for x in 0..5 {
            w.plants.insert((x, 2, 0), rest);
            for z in 3..7 {
                w.plants.insert((x, z, 1), rest);
            }
        }
        for look in [0, 1] {
            w.plants.insert((2, 2 + look as u32, look), a);
            w.plants.insert((3, 2 + look as u32, look), b);
        }
        let mut cache = BrickCache::default();
        let mut last = build_both(&w, &mut cache, "first");
        for look in [0, 1] {
            let (k1, k2) = ((2, 2 + look as u32, look), (3, 2 + look as u32, look));
            let (p1, p2) = (w.plants[&k1], w.plants[&k2]);
            w.plants.insert(k1, p2);
            w.plants.insert(k2, p1);
            let now = build_both(&w, &mut cache, "two faces swapped");
            let key = BrickKey::of(look, Site { x: 2, y: 3, z: 2 });
            assert_ne!(drawn(&now, key), drawn(&last, key), "look {look}: the swap changes the drawing (fixture)");
            last = now;
            // Every face of the look holds its cover as fill and its fill as cover.
            for (_, p) in w.plants.iter_mut().filter(|(k, _)| k.2 == look) {
                (p.cover, p.fill) = (p.fill, p.cover);
            }
            let now = build_both(&w, &mut cache, "cover and fill swapped");
            assert_ne!(drawn(&now, key), drawn(&last, key), "look {look}: cover for fill changes the drawing (fixture)");
            last = now;
        }
    });
}

/// The finest level a moss brick should have, by an oracle of its own: the brick's cells made
/// into a model with every face (`Model::build_with_last_grid`, no filter), then the contact
/// faces dropped that sit on a solid voxel of `world` (a cell's `-y` face on a voxel boundary
/// with the voxel below it solid), judged from the world, not the faces' masks. Also the counts
/// of faces dropped at the box's bottom wall and above it.
fn finest_with_buried_dropped(world: &World, faces: &CoverFaces, look: usize, key: BrickKey) -> (FineLevel, usize, usize) {
    let looks = Looks::for_world(faces.width, faces.depth, faces.wrap_z);
    let columns = Columns::of(faces);
    let list: Vec<(CoverFace, Neighbours)> = faces.faces.iter()
        .filter(|f| f.face.species == SPECIES[look] && BrickKey::of(look, f.face.site) == key)
        .map(|f| (*f, columns.neighbours(look, &f.face)))
        .collect();
    let env = Env { seconds: 0.0, wind: 0.0, today: None };
    let shape = (faces.width, faces.depth, faces.wrap_z);
    let levels = moss_cells(looks.moss(look), &list, None, &env, key, shape, &Solid::of(&list));
    let (mut palette, mut index) = (Vec::new(), FxHashMap::default());
    let grid = grid_of(&levels[0].1, &mut palette, &mut index);
    let min = grid.min;
    let spec = ModelSpec { name: looks.look(look).name().into(), finest: 1.0 / 8.0, anchor: [0.0; 3], levels: 3,
        fill: Fill::Cover(cushions::coarse_occupancy(looks.look(look).name()).expect("an occupancy")), rigged: false };
    let (model, _) = Model::build_with_last_grid(&spec, grid, palette_colours(&palette)).expect("a model");
    let mut level = model.levels[0].clone();
    let (mut at_wall, mut above) = (0, 0);
    level.faces.retain(|w| {
        let v = word_voxel(w[0]);
        let y = min[1] + v[1] as i32;
        if word_face(w[0]) != 2 || y % 8 != 0 {
            return true;
        }
        let x = i64::from(key.x) + i64::from((min[0] + v[0] as i32).div_euclid(8));
        let z = i64::from(key.z) + i64::from((min[2] + v[2] as i32).div_euclid(8));
        let buried = world.solid(x, i64::from(y / 8 - 1), z);
        if buried {
            if v[1] == 0 { at_wall += 1 } else { above += 1 }
        }
        !buried
    });
    (level, at_wall, above)
}

/// **A moss brick's buried contact faces are left out, and only those**, judged from the world:
/// on stepped ground with mosses on the brick's edge columns (faces at the level box's bottom
/// wall and above it), then with the support under two faces dug out (their contact faces
/// shown), then filled again (hidden). Each build also equals the build afresh.
#[test]
fn moss_contact_faces_on_solid_ground_are_left_out_and_shown_when_the_ground_is_dug() {
    pool().install(|| {
        let mut w = World::flat(24, 16, 16, false, 3);
        for z in 8..16 {
            for x in 8..16 {
                let c = w.col(x, z);
                w.ground[c] = 3 + (x + z) % 3;
                if (x + 2 * z) % 3 != 0 || x == 8 || x == 15 || z == 8 || z == 15 {
                    w.plants.insert((x, z, 1), Plant::full());
                    w.plants.insert((x, z, 2), Plant::full());
                }
            }
        }
        let mut cache = BrickCache::default();
        let dug = [(8u32, 8u32), (11, 13)];
        let check = |w: &World, built: &Built, what: &str| {
            let faces = w.faces();
            for look in [1, 2] {
                let key = BrickKey::of(look, Site { x: 8, y: 3, z: 8 });
                let (want, at_wall, above) = finest_with_buried_dropped(w, &faces, look, key);
                let got = model_of(built, key);
                assert_eq!(got.levels[0], want, "{what}: look {look}: the finest level is every face less the buried ones");
                assert!(at_wall > 0 && above > 0, "{what}: look {look}: buried faces at the box's bottom wall ({at_wall}) and above it ({above})");
            }
        };
        let first = build_both(&w, &mut cache, "first");
        check(&w, &first, "first");
        let down = |level: &FineLevel| level.faces.iter().filter(|f| word_face(f[0]) == 2).count();
        let before = [1, 2].map(|look| down(&model_of(&first, BrickKey::of(look, Site { x: 8, y: 3, z: 8 })).levels[0]));
        for &(x, z) in &dug {
            let s = w.site(x, z);
            w.flipped.insert([s.x, s.y, s.z]);
        }
        let open = build_both(&w, &mut cache, "supports dug");
        check(&w, &open, "supports dug");
        for (look, before) in [1, 2].into_iter().zip(before) {
            let after = down(&model_of(&open, BrickKey::of(look, Site { x: 8, y: 3, z: 8 })).levels[0]);
            assert!(after > before, "look {look}: a dug support shows its moss's contact faces ({before} -> {after})");
        }
        w.flipped.clear();
        let closed = build_both(&w, &mut cache, "supports filled again");
        check(&w, &closed, "supports filled again");
        for look in [1, 2] {
            let key = BrickKey::of(look, Site { x: 8, y: 3, z: 8 });
            assert_eq!(model_of(&closed, key).levels, model_of(&first, key).levels, "look {look}: filled again draws as at first");
        }
    });
}

/// **Each cell's palette entry is its own colour**, a palette shared by two grids (as a meadow
/// brick's levels share one) growing only by colours it lacks: runs of one colour, a colour
/// coming back after another, and a second grid with old and new colours.
#[test]
fn every_cell_keeps_its_own_colour_in_a_growing_palette() {
    let (a, b, c, d) = (0x10_20_30, 0x40_50_60, 0x70_80_90, 0xa0_b0_c0);
    let first: Vec<([i32; 3], u32, u8)> = [a, a, b, a, c, c, b, b, a].iter().enumerate()
        .map(|(i, &rgb)| ([i as i32, 0, 0], rgb, 0)).collect();
    let second: Vec<([i32; 3], u32, u8)> = [c, d, d, a, d].iter().enumerate()
        .map(|(i, &rgb)| ([0, i as i32, 0], rgb, 1)).collect();
    let (mut palette, mut index) = (Vec::new(), FxHashMap::default());
    for cells in [&first, &second] {
        let grid = grid_of(cells, &mut palette, &mut index);
        for &(p, rgb, _) in cells {
            let i = grid.index(p).expect("in its box");
            assert_eq!(palette[usize::from(grid.colour[i])], rgb, "the cell at {p:?}");
        }
    }
    let distinct: BTreeSet<u32> = palette.iter().copied().collect();
    assert_eq!((palette.len(), distinct), (4, BTreeSet::from([a, b, c, d])), "each colour once: {palette:x?}");
}

//! RF-ENCODE checkpoint 1: the field producer's shadows and records against a fresh
//! quantisation of the live world, on small hand-built worlds. No device is opened.
#![forbid(unsafe_code)]

use super::*;
use cubarium_voxel::config::Topology;
use cubarium_voxel::{CellEdit, Command, Config, World, water};

fn config(topology: Topology, rain: f64) -> Config {
    Config {
        width: 24,
        height: 20,
        depth: 16,
        voxel_m: 0.125,
        seed: 0x4645,
        initial_aquifer_head_m: 0.0,
        rain_m_per_s: rain,
        evaporation_m_per_s: 0.0,
        closed_water_budget: false,
        topology,
        ..Config::default()
    }
}

/// Bedrock, soil to row 9, air above.
fn bed(c: &Config) -> World {
    let mut mat = vec![Material::Air; c.cells()];
    for z in 0..c.depth {
        for x in 0..c.width {
            mat[c.index(i64::from(x), 0, z)] = Material::Bedrock;
            for y in 1..=9 {
                mat[c.index(i64::from(x), y, z)] = Material::Soil;
            }
        }
    }
    let mut w = World::from_terrain(c.clone(), mat).unwrap();
    water::begin(&mut w);
    w
}

fn put(w: &mut World, x: i64, y: u32, z: u32, material: Material) {
    w.apply_batch(&[CellEdit { x, y, z, material }]);
}

fn pour(w: &mut World, x: i64, y: u32, z: u32, cells: f64) {
    let volume_m3 = cells * w.config().voxel_volume();
    w.apply(Command::AddWater { x, y, z, volume_m3 });
}

fn soak(w: &mut World, x: i64, z: u32) {
    pour(w, x, 10, z, 0.4);
    water::infiltrate(w, 1.0, 1);
}

/// The live world quantised afresh, texture order: water, pore and material bytes.
fn fresh(w: &World) -> [Vec<u8>; 3] {
    let v = w.view();
    let c = v.config;
    let mut out: [Vec<u8>; 3] = Default::default();
    for z in 0..c.depth {
        for y in 0..c.height {
            for x in 0..c.width {
                let src = c.index(i64::from(x), y, z);
                out[0].push(super::super::water_byte(v.free[src]));
                out[1].push(super::super::pore_byte(v.pore(src)));
                out[2].push(v.material[src] as u8);
            }
        }
    }
    out
}

fn first_diff(a: &[u8], b: &[u8]) -> Option<(usize, u8, u8)> {
    if a.len() != b.len() {
        return Some((usize::MAX, 0, 0));
    }
    a.iter().zip(b).position(|(x, y)| x != y).map(|i| (i, a[i], b[i]))
}

/// The producers and a copy that takes only what they send.
struct Tap {
    feed: FieldFeed,
    mats: MaterialFeed,
    delta: FieldDelta,
    mat: Lane,
    /// The receiver's lanes: water, pore, material.
    image: [Vec<u8>; 3],
    posts: usize,
}

impl Tap {
    fn new() -> Tap {
        let pool = Arc::new(rayon::ThreadPoolBuilder::new().num_threads(3).build().unwrap());
        Tap {
            feed: FieldFeed::new(pool),
            mats: MaterialFeed::new(),
            delta: FieldDelta::default(),
            mat: Lane::default(),
            image: Default::default(),
            posts: 0,
        }
    }

    /// One post: fill, check each list's form, apply, and hold the copy and the shadows
    /// to a fresh quantisation of `w`.
    fn post(&mut self, w: &World, what: &str) {
        let view = w.view();
        self.feed.fill(&view, &mut self.delta);
        self.mats.fill(&view, &mut self.mat);
        let n = w.config().cells();
        let lanes = [&self.delta.water, &self.delta.pore, &self.mat];
        for (k, (lane, image)) in lanes.into_iter().zip(self.image.iter_mut()).enumerate() {
            if lane.whole {
                assert!(lane.cells.is_empty() && lane.vals.len() == n, "{what}: lane {k}: a whole lane holds every cell");
            } else {
                assert_eq!(lane.cells.len(), lane.vals.len(), "{what}: lane {k}");
                assert!(lane.cells.windows(2).all(|p| p[0] < p[1]), "{what}: lane {k}: cells unique and ascending");
                for (&c, &v) in lane.cells.iter().zip(&lane.vals) {
                    assert!((c as usize) < n, "{what}: lane {k}: cell {c} past the world");
                    assert_ne!(image[c as usize], v, "{what}: lane {k}: cell {c} sent a byte the receiver holds");
                }
            }
            lane.apply(image);
        }
        let now = fresh(w);
        for (k, name) in ["water", "pore", "material"].iter().enumerate() {
            assert_eq!(first_diff(&self.image[k], &now[k]), None, "{what}: the {name} lane applied to a copy is the live world's");
        }
        assert_eq!(first_diff(self.feed.water_shadow(), &now[0]), None, "{what}: the water shadow");
        let mut pore = Vec::new();
        self.feed.pore_shadow(&mut pore);
        assert_eq!(first_diff(&pore, &now[1]), None, "{what}: the pore shadow");
        self.posts += 1;
    }
}

/// SplitMix64, for a fixed event sequence.
struct Mix(u64);

impl Mix {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

/// One event of the sequence: a pour, a shower over every column, a soak, a withdrawal,
/// a dig, a build, ticks of water, or an aquifer move that shifts the saturated zone.
fn event(w: &mut World, r: &mut Mix) {
    let c = w.config().clone();
    let x = r.below(u64::from(c.width)) as i64;
    let z = r.below(u64::from(c.depth)) as u32;
    match r.below(8) {
        0 => pour(w, x, 10 + r.below(5) as u32, z, 0.2 + 0.1 * r.below(6) as f64),
        1 => {
            for z in 0..c.depth {
                for x in 0..c.width {
                    pour(w, i64::from(x), 11, z, 0.05);
                }
            }
        }
        2 => soak(w, x, z),
        3 => {
            w.apply(Command::WithdrawPore { x, y: 9, z, volume_m3: 0.5 * c.voxel_volume() });
        }
        4 => put(w, x, 1 + r.below(10) as u32, z, Material::Air),
        5 => put(w, x, 1 + r.below(12) as u32, z, if r.below(2) == 0 { Material::Rock } else { Material::Soil }),
        6 => {
            for _ in 0..1 + r.below(3) {
                water::step(w, 1);
            }
        }
        _ => {
            let up = r.below(2) == 0;
            w.apply(Command::ChargeAquifer { volume_m3: if up { 50.0 } else { -500.0 } });
            water::water_table(w, 1);
        }
    }
}

/// **The shadows and the copy equal a fresh quantisation after any tick sequence**: a dry
/// ring and a rainy torus, one event a post and several (a 10× period), with water and digs
/// on both seams.
#[test]
fn shadows_and_records_follow_the_live_world_through_ticks_digs_builds_and_seams() {
    for (topology, rain, seed) in [(Topology::Ring, 0.0, 1u64), (Topology::Torus, 0.02, 2)] {
        let c = config(topology, rain);
        let mut w = bed(&c);
        let mut tap = Tap::new();
        tap.post(&w, "first post");
        assert!(tap.delta.water.whole && tap.delta.pore.whole && tap.mat.whole, "the first post sends whole");
        // The seams: water and a dig at the corner where x and z wrap.
        for &(x, z) in &[(0i64, 0u32), (23, 0), (0, 15), (23, 15)] {
            pour(&mut w, x, 12, z, 0.6);
            put(&mut w, x, 9, z, Material::Air);
        }
        water::step(&mut w, 1);
        tap.post(&w, "seams");
        assert!(!tap.delta.water.whole && !tap.delta.pore.whole && !tap.mat.whole, "a journalled change is a list");
        assert!(!tap.mat.cells.is_empty(), "fixture: the seam digs are material records");
        let mut r = Mix(seed);
        for i in 0..40 {
            let per_post = if i % 4 == 3 { 10 } else { 1 };
            for _ in 0..per_post {
                event(&mut w, &mut r);
            }
            tap.post(&w, &format!("{topology:?} post {i} ({per_post} events)"));
        }
        // Nothing moved: nothing is sent.
        tap.post(&w, "still");
        assert!(tap.delta.is_empty() && tap.mat.is_empty(), "an unmoved world sends nothing");
    }
}

/// **A sparse pour in a wet world compares only its bricks**, a dense shower the wet set,
/// and both give the same copy.
#[test]
fn sparse_and_dense_journals_both_reach_the_copy() {
    let c = config(Topology::Ring, 0.0);
    let mut w = bed(&c);
    for z in 0..c.depth {
        for x in 0..c.width {
            for y in 11..14 {
                pour(&mut w, i64::from(x), y, z, 0.4);
            }
        }
    }
    let mut tap = Tap::new();
    tap.post(&w, "wet");
    let key = w.free_water_key();
    pour(&mut w, 4, 12, 3, 0.3);
    let ch = w.free_water_changes_since(key).unwrap();
    assert!(!ch.is_dense() && ch.len() == 1, "fixture: one brick");
    tap.post(&w, "sparse");
    assert!(!tap.delta.water.whole && tap.delta.water.cells.len() <= 1, "a one-cell pour sends at most its cell");
    for z in 0..c.depth {
        for x in 0..c.width {
            pour(&mut w, i64::from(x), 12, z, 0.1);
        }
    }
    tap.post(&w, "dense shower");
    assert!(!tap.delta.water.whole, "a dense journal is still a diff");
}

/// APP-POST: **the wet-set compare read from the set's column masks sends exactly the changed
/// cells**: a rainy world (every wet brick rewritten each tick: the journal is past the held
/// cells, so the wet-set path runs) whose columns run in whole words (24 × 16 = 6 · 64) takes
/// the column path on most posts, and one whose columns do not (22 × 16) takes the word list;
/// on both, every post's records are the cells the receiver does not hold, ascending, and the
/// copy is the live world's ([`Tap::post`]). Water drains through a dig as well, so cells the
/// shadow held go dry.
#[test]
fn the_wet_set_compare_from_column_masks_sends_exactly_the_changed_cells() {
    for (width, columns) in [(24u32, true), (22, false)] {
        let c = Config { width, ..config(Topology::Torus, 0.05) };
        let mut w = bed(&c);
        let mut tap = Tap::new();
        tap.post(&w, "first");
        for i in 0..60u32 {
            if i == 20 {
                for x in 0..6 {
                    put(&mut w, x, 9, 5, Material::Air);
                    put(&mut w, x, 8, 5, Material::Air);
                }
            }
            water::step(&mut w, 1);
            tap.post(&w, &format!("width {width} post {i}"));
        }
        let fills = tap.feed.water.wet_column_fills;
        if columns {
            assert!(fills > 30, "fixture: the column path ran on most posts ({fills})");
        } else {
            assert_eq!(fills, 0, "columns not in whole words take the word list");
        }
    }
}

/// **An expired journal is a full compare against the shadow**: it sends only the changed
/// cells (each one the receiver does not hold, so the list is exactly a fresh quantisation's
/// diff). Another world and a reset send whole channels; the copy always equals the world.
#[test]
fn an_expired_journal_compares_in_full_and_another_world_or_a_reset_sends_whole() {
    let c = config(Topology::Ring, 0.0);
    let mut w = bed(&c);
    soak(&mut w, 3, 3);
    let mut tap = Tap::new();
    tap.post(&w, "first");
    let (free, soil) = (w.free_water_key(), w.soil_water_key());
    for i in 0..cubarium_voxel::water_journal::JOURNAL_VERSIONS as i64 + 3 {
        pour(&mut w, i % 24, 15, 7, 0.01);
        let _ = w.free_water_key();
        soak(&mut w, 3, 3);
        w.apply(Command::WithdrawPore { x: 3, y: 9, z: 3, volume_m3: 1e-7 });
        let _ = w.soil_water_key();
    }
    assert!(w.free_water_changes_since(free).is_none(), "fixture: the free journal's history expired");
    assert!(w.soil_water_changes_since(soil).is_none(), "fixture: the soil journal's history expired");
    let before = tap.image.clone();
    tap.post(&w, "expired");
    assert!(!tap.delta.water.whole && !tap.delta.pore.whole, "an expired journal with a valid shadow sends a list");
    let now = fresh(&w);
    for (k, lane) in [&tap.delta.water, &tap.delta.pore].into_iter().enumerate() {
        let diff: Vec<u32> = (0..now[k].len()).filter(|&i| before[k][i] != now[k][i]).map(|i| i as u32).collect();
        assert_eq!(lane.cells, diff, "lane {k}: the list is the fresh quantisation's diff");
        assert!(!diff.is_empty(), "fixture: lane {k} moved while its journal expired");
    }
    assert!(!tap.mat.whole, "the edit log still reaches back");

    tap.post(&w, "after expiry");
    assert!(tap.delta.is_empty(), "the full compare took the new keys");

    let mut other = World::load(&w.save()).unwrap();
    water::begin(&mut other);
    pour(&mut other, 9, 12, 9, 0.5);
    tap.post(&other, "a loaded world");
    assert!(tap.delta.water.whole && tap.delta.pore.whole && tap.mat.whole, "another world sends whole");

    tap.feed.reset();
    tap.mats.reset();
    tap.post(&other, "reset");
    assert!(tap.delta.water.whole && tap.delta.pore.whole && tap.mat.whole, "a reset sends whole");
}

/// **A dig and its refill between posts send no material record**; a dig that stays sends
/// one, as the sim's code.
#[test]
fn material_records_name_only_cells_whose_material_moved() {
    let c = config(Topology::Torus, 0.0);
    let mut w = bed(&c);
    let mut tap = Tap::new();
    tap.post(&w, "first");
    put(&mut w, 5, 9, 5, Material::Air);
    put(&mut w, 5, 9, 5, Material::Soil);
    put(&mut w, 23, 4, 15, Material::Air);
    tap.post(&w, "dig, refill, dig");
    let t = ((15 * 20 + 4) * 24 + 23) as u32;
    assert_eq!((tap.mat.cells.as_slice(), tap.mat.vals.as_slice()), (&[t][..], &[Material::Air as u8][..]));
}

#[path = "feed_independent.rs"]
mod independent;

/// APP-POST-TESTS: the column compare on a world taller than one mask word.
#[path = "feed_app_post_independent.rs"]
mod app_post_independent;

#[test]
fn flood_packets_are_the_fresh_byte_diff_across_plane_and_word_boundaries() {
    let c = Config { width: 128, depth: 4, ..config(Topology::Torus, 0.0) };
    for threads in [1, 2, 8] {
        let mut w = bed(&c);
        let mut tap = Tap::new();
        tap.feed = FieldFeed::new(Arc::new(rayon::ThreadPoolBuilder::new().num_threads(threads).build().unwrap()));
        tap.post(&w, "dry");
        for z in 0..c.depth {
            for (x, y, fill) in [(63, 14, 0.25), (64, 11, 0.75), (127, 15, 0.5)] {
                pour(&mut w, x, y, z, fill);
            }
        }
        water::step(&mut w, threads);
        tap.post(&w, "flooded");
        for _ in 0..3 {
            water::step(&mut w, threads);
            tap.post(&w, "draining");
        }
        assert!(tap.feed.water.wet_column_fills > 0);
    }
}

/// FLOOD-TICK-TESTS: the records emitted from ordered planes on every plane grouping.
#[path = "feed_flood_tick_independent.rs"]
mod flood_tick_independent;

#[test]
fn sparse_upper_word_pour_then_drying_reaches_the_wet_compare() {
    let c = Config { width: 16, height: 256, ..config(Topology::Torus, 0.0) };
    let mut w = bed(&c);
    // 768 held cells put one changed brick below the sparse cutoff and two above.
    for z in 0..c.depth {
        for x in 0..c.width {
            for y in 123..126 { pour(&mut w, i64::from(x), y, z, 0.25); }
        }
    }
    let mut tap = Tap::new();
    tap.post(&w, "whole");
    pour(&mut w, 3, 131, 3, 0.5);
    tap.post(&w, "one brick in the upper word");
    assert_eq!(tap.feed.laps[2], 1.0);
    w.apply(Command::RemoveWater { x: 3, y: 131, z: 3, volume_m3: c.voxel_volume() });
    pour(&mut w, 11, 127, 11, 0.5);
    pour(&mut w, 11, 128, 11, 0.5);
    tap.post(&w, "dried in the upper word, wet on both sides of the boundary");
    assert_eq!(tap.feed.laps[2..], [2.0, 771.0]);
    assert_eq!(tap.delta.water.vals.len(), 3);
    assert_eq!(tap.feed.water.held_count, 770);
    tap.feed.reset();
    tap.post(&w, "whole again");
    assert!(tap.delta.water.whole);
    assert_eq!(tap.feed.water.held_count, 770);
}

#[test]
fn sparse_pore_columns_cross_the_64th_brick_and_clip_the_last_one() {
    let c = Config { width: 521, depth: 9, ..config(Topology::Torus, 0.0) };
    let mut w = bed(&c);
    let mut tap = Tap::new();
    tap.post(&w, "dry");
    let key = w.soil_water_key();
    for x in [511, 512, 520] { soak(&mut w, x, 8); }
    let changes = w.soil_water_changes_since(key).unwrap();
    assert!(!changes.is_dense() && !changes.is_empty());
    tap.post(&w, "wet on both sides and in the partial corner brick");
    assert!(!tap.delta.pore.is_empty());
    put(&mut w, 512, 6, 8, Material::Air);
    put(&mut w, 520, 9, 8, Material::Air);
    tap.post(&w, "split a layer and remove a wet top row");
    assert!(!tap.delta.pore.is_empty());
}

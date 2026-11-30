//! Independent RF-ENCODE producer checks; expectations are fresh world quantization.
#![forbid(unsafe_code)]

use super::super::super::{pore_byte, water_byte};
use super::super::*;
use cubarium_voxel::config::Topology;
use cubarium_voxel::water_journal::JOURNAL_VERSIONS;
use cubarium_voxel::{Command, Config, World, water};

fn bed() -> World {
    let c = Config {
        width: 24,
        height: 18,
        depth: 16,
        voxel_m: 0.125,
        seed: 0x7266,
        topology: Topology::Torus,
        rain_m_per_s: 0.0,
        evaporation_m_per_s: 0.0,
        initial_aquifer_head_m: 0.0,
        closed_water_budget: false,
        ..Config::default()
    };
    let mut m = vec![Material::Air; c.cells()];
    for z in 0..c.depth {
        for x in 0..c.width {
            m[c.index(i64::from(x), 0, z)] = Material::Bedrock;
            for y in 1..=5 {
                m[c.index(i64::from(x), y, z)] = Material::Soil;
            }
        }
    }
    let mut w = World::from_terrain(c, m).unwrap();
    w.set_wall_clock(Some(123456.0));
    water::begin(&mut w);
    w
}

fn quantized(v: &VoxelView<'_>) -> [Vec<u8>; 2] {
    let c = v.config;
    let mut a: [Vec<u8>; 2] = Default::default();
    for z in 0..c.depth {
        for y in 0..c.height {
            for x in 0..c.width {
                let i = c.index(i64::from(x), y, z);
                a[0].push(water_byte(v.free[i]));
                a[1].push(pore_byte(v.pore(i)));
            }
        }
    }
    a
}

fn pour(w: &mut World, x: i64, y: u32, z: u32, amount: f64) {
    let volume_m3 = amount * w.config().voxel_volume();
    assert!(w.apply(Command::AddWater { x, y, z, volume_m3 }) > 0.0);
}

struct Probe {
    feed: FieldFeed,
    image: [Vec<u8>; 2],
}
impl Probe {
    fn new() -> Self {
        Self {
            feed: FieldFeed::new(Arc::new(
                rayon::ThreadPoolBuilder::new()
                    .num_threads(2)
                    .build()
                    .unwrap(),
            )),
            image: Default::default(),
        }
    }
    fn post(&mut self, v: &VoxelView<'_>, whole: bool) -> FieldDelta {
        let fresh = quantized(v);
        let mut out = FieldDelta::default();
        self.feed.fill(v, &mut out);
        for (k, lane) in [&out.water, &out.pore].into_iter().enumerate() {
            assert_eq!(lane.whole, whole, "channel {k}: whole boundary");
            if !whole {
                // Exact diff also rules out duplicate, unordered and unchanged records.
                let changed: Vec<u32> = self.image[k]
                    .iter()
                    .zip(&fresh[k])
                    .enumerate()
                    .filter_map(|(i, (a, b))| (a != b).then_some(i as u32))
                    .collect();
                assert_eq!(lane.cells, changed, "channel {k}: exact changed cells");
                let vals: Vec<u8> = changed.iter().map(|&i| fresh[k][i as usize]).collect();
                assert_eq!(lane.vals, vals);
            }
            lane.apply(&mut self.image[k]);
            assert_eq!(self.image[k], fresh[k], "channel {k}: receiver");
        }
        assert_eq!(self.feed.water_shadow(), fresh[0]);
        let mut pore = Vec::new();
        self.feed.pore_shadow(&mut pore);
        assert_eq!(pore, fresh[1]);
        out
    }
}

#[test]
fn rf_independent_unfitted_withdrawal_and_untrusted_water() {
    let mut w = bed();
    pour(&mut w, 23, 6, 15, 1.0);
    water::infiltrate(&mut w, 1.0, 1);
    let mut copy = w.clone();
    assert!(
        !copy.soil_water_journal().fits(copy.config()),
        "fixture: unfitted clone"
    );
    let mut p = Probe::new();
    p.post(&copy.view(), true);
    let volume_m3 = copy.config().voxel_volume();
    assert!(
        copy.apply(Command::WithdrawPore {
            x: 23,
            y: 5,
            z: 15,
            volume_m3
        }) < 0.0
    );
    assert!(!copy.soil_water_journal().fits(copy.config()));
    assert!(
        !p.post(&copy.view(), false).pore.is_empty(),
        "withdrawal crosses a byte"
    );
    assert!(p.post(&copy.view(), false).is_empty());

    // Decode without the loader's cache rebuild, forcing a view with no trusted wet set.
    // (`World` has no serde form since WORLD-SAVE; the cold copy is the decode without the
    // rebuild.) Give this view the fixture's config.
    let loaded: World = cubarium_voxel::snapshot::cold_copy(&w);
    let mut v = loaded.view();
    v.config = w.config();
    assert!(!v.wet_cells(&mut Vec::new()), "fixture: no trusted wet set");
    let mut p = Probe::new();
    p.post(&v, true);
    let mut free = v.free.to_vec();
    free[v.config.index(0, 17, 0)] = 0.75;
    free[v.config.index(23, 6, 15)] = 0.0;
    v.free = &free;
    assert!(!p.post(&v, false).water.is_empty());
}

#[test]
fn rf_independent_lend_restore_preserves_both_readers() {
    let mut live = bed();
    let mut copy = live.clone_for_read();
    let mut lend = cubarium_voxel::WaterLend::default();
    let (mut a, mut b) = (Probe::new(), Probe::new());
    a.post(&live.view(), true);
    b.post(&copy.view(), true);
    for tick in 0..6 {
        pour(
            &mut live,
            if tick % 2 == 0 { 0 } else { 23 },
            6,
            tick % 16,
            0.8,
        );
        water::infiltrate(&mut live, 0.5, 1);
        if tick == 3 {
            live.apply(Command::SetMaterial {
                x: 23,
                y: 5,
                z: 0,
                material: Material::Air,
            });
        }
        water::begin(&mut live);
        let want = quantized(&live.view());
        copy.take_readable_from(&mut live, &mut lend);
        b.post(&copy.view(), false);
        assert_eq!(b.image, want, "lent tick {tick}");
        live.restore_water_from(&copy, &mut lend, 1);
        a.post(&live.view(), false);
        assert_eq!(a.image, want, "restored tick {tick}");
        assert!(a.post(&live.view(), false).is_empty());
        live.advance_tick();
    }
}

#[test]
fn rf_independent_expiration_is_diff_and_identity_is_whole() {
    let mut w = bed();
    let mut p = Probe::new();
    p.post(&w.view(), true);
    // A sparse wet set includes cells which held water but are dry now.
    assert!(p.post(&w.view(), false).water.is_empty());
    assert_eq!(p.feed.water.compared_words, 0);
    pour(&mut w, 0, 17, 0, 0.75);
    p.post(&w.view(), false);
    assert_eq!(p.feed.water.compared_words, 1, "one occupied source word in the dry fixture");
    let volume_m3 = w.config().voxel_volume();
    w.apply(Command::RemoveWater {
        x: 0,
        y: 17,
        z: 0,
        volume_m3,
    });
    p.post(&w.view(), false);
    // Force the brick route: more held cells than one marked brick's volume.
    for z in 0..16 {
        for y in 6..10 {
            for x in 0..16 {
                pour(&mut w, x, y, z, 0.5);
            }
        }
    }
    p.post(&w.view(), false);
    let key = w.free_water_key();
    pour(&mut w, 3, 7, 3, 0.25);
    let ch = w.free_water_changes_since(key).unwrap();
    assert!(!ch.is_dense());
    assert!(ch.len() * 8usize.pow(3) <= p.feed.water_shadow().iter().filter(|&&v| v != 0).count());
    p.post(&w.view(), false);
    let (wk, pk) = (w.free_water_key(), w.soil_water_key());
    // Expire journal history without simulating a long ecology run.
    for _ in 0..=JOURNAL_VERSIONS {
        w.free_water_journal().mark_all();
        w.free_water_key();
        w.soil_water_journal().mark_all();
        w.soil_water_key();
    }
    assert!(w.free_water_changes_since(wk).is_none());
    assert!(w.soil_water_changes_since(pk).is_none());
    pour(&mut w, 23, 17, 15, 0.75);
    water::infiltrate(&mut w, 0.25, 1);
    let out = p.post(&w.view(), false);
    assert!(!out.water.is_empty());
    assert!(p.post(&w.view(), false).is_empty());
    let other = w.clone();
    p.post(&other.view(), true);
    p.feed.reset();
    p.post(&other.view(), true);
    assert!(p.post(&other.view(), false).is_empty());
}

/// SIM2RENDER-TESTS: random edits against the same probe.
#[path = "feed_sim2render_independent.rs"]
mod sim2render;

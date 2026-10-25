//! The overlapped tick's water lend: after `take_readable_from` and `restore_water_from`
//! the live world holds exactly the water the read copy does — the copy-back skips only
//! cells that cannot differ — through rain, a pulse, a withdrawal, an addition and a
//! skipped lend.

use cubarium_voxel::{Command, Config, Material, WaterLend, World};

fn same_water(live: &World, copy: &World, what: &str) {
    let (a, b) = (live.view(), copy.view());
    let free = a.free.iter().zip(b.free).filter(|(x, y)| x != y).count();
    // Pore water is the soil buckets: the same buckets or not.
    let pore = usize::from(a.soil() != b.soil());
    assert_eq!(
        (free, pore),
        (0, 0),
        "{what}: cells that differ (free, pore)"
    );
}

#[test]
fn the_restored_water_is_the_lent_water() {
    for threads in [1usize, 4] {
        let mut live = World::new(Config {
            seed: 3,
            rain_m_per_s: 0.0005,
            ..Config::default()
        });
        live.apply(Command::SetOutlet { open: true });
        let mut copy = live.clone();
        let mut lend = WaterLend::default();
        for t in 0..60u64 {
            if t == 30 {
                // A lend skipped: the chained tick in between.
                live.step_with(threads);
            }
            copy.take_readable_from(&mut live, &mut lend);
            live.restore_water_from(&copy, &mut lend, threads);
            same_water(&live, &copy, &format!("{threads} threads, tick {t}"));
            // What a tick does to the live world between lends: water, a drink, and
            // between ticks a host's commands. The lend is partial from the second tick.
            live.step_with(threads);
            if t % 7 == 0 {
                live.apply(Command::RainPulse { volume_m3: 1.0 });
            }
            let (x, y, z) = (40, 10, 12);
            live.apply(Command::WithdrawPore {
                x,
                y,
                z,
                volume_m3: 1e-4,
            });
            live.apply(Command::AddWater {
                x: 70,
                y: 30,
                z: 5,
                volume_m3: 1e-3,
            });
            // (`step_with` moves the clock, as the overlapped tick's `Advance` does.)
        }
    }
}

#[test]
fn partial_lends_restore_water_in_every_column_word() {
    for height in [129, 138, 168, 256, 259] {
        for threads in [1, 4] {
            let mut live = World::empty(Config {
                width: 3,
                depth: 1,
                height,
                voxel_m: 1.0,
                rain_m_per_s: 0.0,
                evaporation_m_per_s: 0.0,
                initial_aquifer_head_m: 0.0,
                ..Config::default()
            });
            let mut copy = live.clone();
            let mut lend = WaterLend::default();
            for tick in 0..3 {
                for y in [127, 128, 255, 256, height - 1] {
                    if y < height {
                        live.apply(Command::AddWater {
                            x: tick % 3,
                            y,
                            z: 0,
                            volume_m3: 0.3,
                        });
                    }
                }
                live.step_with(threads);
                copy.take_readable_from(&mut live, &mut lend);
                live.restore_water_from(&copy, &mut lend, threads);
                same_water(
                    &live,
                    &copy,
                    &format!("height {height}, tick {tick}, {threads} threads"),
                );
            }
        }
    }
}

#[test]
fn wet_views_return_cell_indices_from_every_mask_word() {
    for height in [128, 129, 138, 168, 256, 259] {
        let mut world = World::empty(Config {
            width: 3,
            depth: 2,
            height,
            voxel_m: 1.0,
            ..Config::default()
        });
        for y in [63, 127, 128, 255, 256, height - 1] {
            if y >= height {
                continue;
            }
            for (x, z) in [(0, 0), (2, 1)] {
                world.apply(Command::AddWater {
                    x,
                    y,
                    z,
                    volume_m3: 0.3,
                });
            }
        }
        cubarium_voxel::water::begin(&mut world);
        let view = world.view();
        let expected: Vec<_> = view
            .free
            .iter()
            .enumerate()
            .filter_map(|(i, &free)| (free > 0.0).then_some(i))
            .collect();
        let mut found = Vec::new();
        assert!(view.wet_cells(&mut found));
        found.sort_unstable();
        assert_eq!(found, expected, "height {height}");
    }
}

/// PATH-S1: the read copy's wet set is the water it was lent, at every lend — not the water
/// of the tick the copy was cloned on. Water poured high falls a row a tick, so the wet set
/// moves every tick; after each `take_readable_from` the copy's `wet_cells` is exactly the
/// cells the live world held free water in before the lend (the hand-computed truth: nonzero
/// `free`), and the copy's own nonzero `free`. One mask word (a short world) and several (a
/// world taller than 128 rows, with water crossing the word boundary). Catches the copy's wet
/// set left frozen at the clone, or copied from the live world's buffers after the swap.
#[test]
fn the_read_copy_carries_the_wet_set_it_was_lent() {
    for (height, pour_y) in [(12u32, 10u32), (140, 131)] {
        let mut live = World::empty(Config {
            width: 4,
            depth: 3,
            height,
            voxel_m: 1.0,
            rain_m_per_s: 0.0,
            evaporation_m_per_s: 0.0,
            initial_aquifer_head_m: 0.0,
            ..Config::default()
        });
        live.apply(Command::AddWater {
            x: 1,
            y: pour_y,
            z: 1,
            volume_m3: 0.4,
        });
        cubarium_voxel::water::begin(&mut live);
        let mut copy = live.clone();
        let mut lend = WaterLend::default();
        let nonzero = |free: &[f64]| -> Vec<usize> {
            free.iter()
                .enumerate()
                .filter_map(|(i, &f)| (f > 0.0).then_some(i))
                .collect()
        };
        let at_clone = nonzero(live.view().free);
        let mut moved = 0;
        for tick in 0..6u32 {
            let at = format!("height {height}, tick {tick}");
            let truth = nonzero(live.view().free);
            assert!(!truth.is_empty(), "{at}: fixture holds water");
            moved += usize::from(truth != at_clone);
            copy.take_readable_from(&mut live, &mut lend);
            let view = copy.view();
            let mut wet = Vec::new();
            assert!(
                view.wet_cells(&mut wet),
                "{at}: the copy's wet set is trusted"
            );
            wet.sort_unstable();
            assert_eq!(
                wet, truth,
                "{at}: the copy's wet cells are the water it was lent"
            );
            assert_eq!(
                nonzero(view.free),
                truth,
                "{at}: the copy holds the lent water"
            );
            live.restore_water_from(&copy, &mut lend, 1);
            // A new pour each tick in another column, then the tick: everything falls a row.
            live.apply(Command::AddWater {
                x: i64::from(tick % 4),
                y: pour_y,
                z: tick % 3,
                volume_m3: 0.3,
            });
            live.step_with(1);
            cubarium_voxel::water::begin(&mut live);
        }
        assert!(
            moved >= 4,
            "fixture: height {height}: the wet set moved after the clone ({moved} ticks)"
        );
    }
}

/// PATH-S1: the read copy is what the plants and animals read in an overlapped tick, so its
/// solid version and edit log follow the live world's at every lend — through a flip, a
/// soil ↔ rock change (terrain moves, solidity does not) and a lend with nothing changed —
/// and its solid key moves exactly when the live world's solidity does. Catches a copy whose
/// log is copied only on a terrain change it does not see, or never: its route graph would
/// then never rebuild after a dig.
#[test]
fn the_read_copy_follows_the_solid_version() {
    let mut live = World::empty(Config {
        width: 4,
        depth: 3,
        height: 8,
        voxel_m: 1.0,
        rain_m_per_s: 0.0,
        evaporation_m_per_s: 0.0,
        initial_aquifer_head_m: 0.0,
        ..Config::default()
    });
    cubarium_voxel::water::begin(&mut live);
    let mut copy = live.clone();
    let mut lend = WaterLend::default();
    // (edits in row 2, z 1 before the lend, whether they flip solidity)
    let script: [(&[(i64, Material)], bool); 5] = [
        (&[(1, Material::Soil)], true),
        (&[], false),
        (&[(1, Material::Rock)], false),
        (&[(2, Material::Soil), (3, Material::Soil)], true),
        (&[(2, Material::Air)], true),
    ];
    let mut key = None;
    for (k, (edits, flips)) in script.iter().enumerate() {
        for &(x, material) in edits.iter() {
            live.apply(Command::SetMaterial {
                x,
                y: 2,
                z: 1,
                material,
            });
        }
        live.step_with(1);
        cubarium_voxel::water::begin(&mut live);
        copy.take_readable_from(&mut live, &mut lend);
        let at = format!("lend {k}");
        assert_eq!(
            copy.solid_version(),
            live.solid_version(),
            "{at}: solid version"
        );
        let (a, b): (Option<Vec<usize>>, Option<Vec<usize>>) = (
            copy.solid_log().since(0).map(Iterator::collect),
            live.solid_log().since(0).map(Iterator::collect),
        );
        assert_eq!(a, b, "{at}: the copy's log is the live log");
        let now = copy.view().solid_cache_key().expect("key");
        if let Some(before) = key {
            assert_eq!(
                now != before,
                *flips,
                "{at}: the copy's solid key moves exactly on a flip"
            );
        }
        key = Some(now);
        live.restore_water_from(&copy, &mut lend, 1);
    }
}

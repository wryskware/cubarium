//! PLANT-SPREAD (`FloraConfig::plant_slices`): the plant step spread over its clock, one slice
//! of the world's columns per tick. Every stand still steps once every `step_every` ticks,
//! with the whole step's `dt`, on its own slice's tick; births, removals and a save in the
//! middle of a cycle keep that. Hand-built plots; no tuned number is pinned.

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, Materials, World};
use cubarium_voxel_flora::{Command, Flora, FloraConfig, Site, Species, snapshot};

const EVERY: u32 = 4;
const WIDTH: u32 = 40;

/// A strip of soil two voxels deep, `pore` of its capacity wet, no rain.
fn plot(pore: f64) -> World {
    let config = VoxelConfig {
        width: WIDTH,
        height: 8,
        depth: 2,
        voxel_m: 1.0,
        seed: 7,
        rain_m_per_s: 0.0,
        soil_hold_deg: 0.0, ..VoxelConfig::default()
    };
    let mut world = World::empty(config.clone());
    let cap = Materials::DEFAULT.pore_capacity(Material::Soil) * world.config().voxel_volume();
    for z in 0..config.depth {
        for x in 0..config.width as i64 {
            for y in 1..=2 {
                if pore > 0.0 {
                    world.apply(WorldCommand::AddWater { x, y, z, volume_m3: pore * cap });
                }
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    world
}

/// The clock of `EVERY` ticks spread over `slices` bands of `x` (`WIDTH / slices` columns).
fn config(slices: u32) -> FloraConfig {
    FloraConfig { step_every: EVERY, plant_slices: slices, plant_slice_tile: 0, ..FloraConfig::default() }
}

/// One stand per band, far apart: `x = 10 k + 2`.
fn seeded(world: &World, config: FloraConfig) -> Flora {
    let mut flora = Flora::new(config);
    for k in 0..EVERY as i64 {
        assert!(flora.apply(world, Command::Seed { x: 10 * k + 2, z: 0, species: Species::Bloomcrown, wood: 0.4 }));
    }
    flora
}

/// Every stand's state, by site: what a plant step moves.
fn states(flora: &Flora) -> Vec<(Site, [u64; 4])> {
    flora
        .view()
        .stands
        .iter()
        .map(|s| (s.site, [s.wood.to_bits(), s.foliage.to_bits(), s.reserve.to_bits(), s.mineral.to_bits()]))
        .collect()
}

/// Steps `ticks` ticks and returns, per tick, the world tick and the sites whose state moved.
fn changes(flora: &mut Flora, world: &mut World, ticks: u64) -> Vec<(u64, Vec<Site>)> {
    let mut out = Vec::new();
    for _ in 0..ticks {
        let before = states(flora);
        world.step();
        flora.step_clocked(world, 1);
        let after = states(flora);
        let moved = after.iter().filter(|a| !before.contains(a)).map(|a| a.0).collect();
        out.push((world.tick(), moved));
    }
    out
}

/// The band a site's column falls in.
fn band(site: Site) -> u64 {
    u64::from(site.x / (WIDTH / EVERY))
}

fn assert_closed(flora: &Flora, when: &str) {
    let v = flora.view();
    let o = v.organic() - v.ledger.expected_organic();
    let n = v.mineral() - v.ledger.expected_mineral();
    assert!(o.abs() <= 1e-9 * v.organic().abs().max(1.0), "{when}: organic residual {o}");
    assert!(n.abs() <= 1e-9 * v.mineral().abs().max(1.0), "{when}: mineral residual {n}");
}

#[test]
fn every_stand_steps_once_a_clock_on_its_own_slices_tick() {
    let mut world = plot(0.5);
    let mut flora = seeded(&world, config(EVERY));
    let log = changes(&mut flora, &mut world, 3 * u64::from(EVERY));
    for (tick, moved) in &log {
        for site in moved {
            assert_eq!(tick % u64::from(EVERY), band(*site), "the stand at {site:?} moved on tick {tick}");
        }
    }
    for k in 0..u64::from(EVERY) {
        let steps = log.iter().filter(|(t, m)| t % u64::from(EVERY) == k && m.iter().any(|s| band(*s) == k)).count();
        assert_eq!(steps, 3, "band {k} stepped {steps} times in three clocks");
    }
    assert_closed(&flora, "after three clocks");
}

/// A dry plot earns nothing, so a step's change is its upkeep over its `dt`: the spread
/// step's must be the whole step's, not one tick's.
#[test]
fn a_spread_step_covers_the_whole_clock() {
    let (mut wa, mut wb) = (plot(0.0), plot(0.0));
    let mut whole = seeded(&wa, config(1));
    let mut spread = seeded(&wb, config(EVERY));
    let held = |f: &Flora| f.view().stands.iter().map(|s| s.wood + s.foliage + s.reserve + s.parcel).collect::<Vec<f64>>();
    let start = held(&whole);
    for _ in 0..2 * EVERY {
        wa.step();
        whole.step_clocked(&mut wa, 1);
        wb.step();
        spread.step_clocked(&mut wb, 1);
    }
    // Band k last stepped on the last tick ≡ k (mod EVERY): its steps have covered every
    // tick up to it, the whole layer's every tick up to 2·EVERY.
    let ticks = u64::from(2 * EVERY);
    assert_eq!(held(&whole).len(), start.len());
    for (k, ((a, b), h)) in held(&whole).iter().zip(held(&spread)).zip(start).enumerate() {
        let covered = (1..=ticks).filter(|t| t % u64::from(EVERY) == k as u64).max().expect("a step");
        let (da, db) = ((h - a) / ticks as f64, (h - b) / covered as f64);
        assert!(da > 0.0, "the dry plot's stands spend what they hold: {h} to {a}");
        assert!((da - db).abs() <= 0.02 * da, "band {k}'s spend per tick: whole {da}, spread {db}");
    }
    assert_closed(&spread, "spread");
}

#[test]
fn a_save_in_the_middle_of_a_clock_resumes_it() {
    let mut world = plot(0.5);
    let mut flora = seeded(&world, config(EVERY));
    changes(&mut flora, &mut world, u64::from(EVERY) + 2);
    let mut loaded = snapshot::decode_in_world(&snapshot::encode(&flora), &world).expect("decode");
    let mut copy = world.clone();
    changes(&mut flora, &mut world, 2 * u64::from(EVERY));
    changes(&mut loaded, &mut copy, 2 * u64::from(EVERY));
    assert_eq!(snapshot::encode(&flora), snapshot::encode(&loaded), "the loaded layer continues as the kept one");
}

/// A layer that stepped whole (an older save) spreads from where its last whole step left
/// every stand: each steps once in the next clock.
#[test]
fn a_whole_layer_switched_to_the_spread_steps_every_stand_once_in_the_next_clock() {
    let mut world = plot(0.5);
    let mut flora = seeded(&world, config(1));
    changes(&mut flora, &mut world, u64::from(EVERY) + 1);
    flora.replace_config(config(EVERY)).expect("config");
    let log = changes(&mut flora, &mut world, u64::from(EVERY));
    for k in 0..u64::from(EVERY) {
        let steps = log.iter().filter(|(_, m)| m.iter().any(|s| band(*s) == k)).count();
        assert_eq!(steps, 1, "band {k}");
    }
    assert_closed(&flora, "after the switch");
}

/// A stand born or removed in the middle of a clock: the rest keep their ticks, and the new
/// one steps with its slice.
#[test]
fn births_and_removals_mid_clock_keep_every_slice_on_its_tick() {
    let mut world = plot(0.5);
    let mut flora = seeded(&world, config(EVERY));
    changes(&mut flora, &mut world, u64::from(EVERY) + 2);
    assert!(flora.apply(&world, Command::Clear { x: 2, z: 0 }));
    assert!(flora.apply(&world, Command::Seed { x: 15, z: 0, species: Species::Bloomcrown, wood: 0.4 }));
    let log = changes(&mut flora, &mut world, 2 * u64::from(EVERY));
    for (tick, moved) in &log {
        for site in moved {
            assert_eq!(tick % u64::from(EVERY), band(*site), "the stand at {site:?} moved on tick {tick}");
        }
    }
    let newborn = log.iter().filter(|(_, m)| m.iter().any(|s| s.x == 15)).count();
    assert_eq!(newborn, 2, "the new stand steps with band 1, once a clock");
    assert!(!flora.view().stands.iter().any(|s| s.site.x == 2), "the cleared stand stays gone");
    assert_closed(&flora, "after the births");
}

/// [`plot`] with a rock wall six voxels tall at `x = 10 k + 5` in every band, and a
/// latticevine rooted at each wall's west foot (`x = 10 k + 4`, its root in band `k`)
/// covering the wall's lowest west faces up to `y = 5`.
fn vine_plot(slices: u32, pore: f64) -> (World, Flora) {
    let mut world = plot(pore);
    for k in 0..EVERY as i64 {
        for z in 0..2 {
            for y in 1..=6 {
                world.apply(WorldCommand::SetMaterial { x: 10 * k + 5, y, z, material: Material::Rock });
            }
        }
    }
    let mut flora = Flora::new(config(slices));
    for k in 0..EVERY {
        let wall = 10 * k + 5;
        let first = cubarium_voxel_flora::Face::new(wall, 3, 0, cubarium_voxel_flora::FaceDir::NegX);
        let seed = cubarium_voxel_flora::VineSeed { root: Site { x: wall - 1, y: 2, z: 0 }, first, reserve: 0.5, lineage: None };
        let id = flora.seed_vine(&world, seed).expect("a founder roots at the wall's foot");
        for y in 4..=5 {
            assert!(flora.cover_face(&world, id, cubarium_voxel_flora::Face::new(wall, y, 0, cubarium_voxel_flora::FaceDir::NegX), 1.0));
        }
    }
    (world, flora)
}

/// Every vine's record and its faces', by root: what a plant step moves of the vines.
fn vine_states(flora: &Flora) -> Vec<(Site, Vec<u64>)> {
    let cover = &flora.view().cover;
    cover
        .vines()
        .iter()
        .map(|v| {
            let mut bits = vec![v.reserve.to_bits(), v.water.to_bits(), v.dry_s.to_bits(), v.wet_s.to_bits(), v.drank_m3.to_bits()];
            for f in cover.faces_of(v.id) {
                bits.extend([f.leafiness.to_bits(), f.spur_timer_s.to_bits(), f.nectar.to_bits(), f.fruit.to_bits()]);
            }
            (v.root, bits)
        })
        .collect()
}

/// PLANT-SPREAD F: a vine steps with the slice its root falls in, once a clock, its faces with
/// it; slice 0 no longer steps every vine.
#[test]
fn every_vine_steps_once_a_clock_on_its_roots_slices_tick() {
    let (mut world, mut flora) = vine_plot(EVERY, 0.5);
    assert_eq!(flora.view().cover.vines().len(), EVERY as usize);
    let mut steps = vec![0u32; EVERY as usize];
    for _ in 0..3 * EVERY {
        let before = vine_states(&flora);
        world.step();
        flora.step_clocked(&mut world, 1);
        let tick = world.tick();
        for (root, bits) in vine_states(&flora) {
            let was = before.iter().find(|b| b.0 == root).map(|b| &b.1);
            if was != Some(&bits) {
                assert_eq!(tick % u64::from(EVERY), band(root), "the vine rooted at {root:?} moved on tick {tick}");
                steps[band(root) as usize] += 1;
            }
        }
    }
    assert_eq!(steps, vec![3; EVERY as usize], "each band's vine stepped once a clock");
    assert_closed(&flora, "after three clocks");
}

/// A dry plot's vines earn nothing (no water, no income): a step's change of what a vine
/// holds is its upkeep over its `dt`, and a spread step's must be the whole step's over the
/// same ticks, as for the stands.
#[test]
fn a_spread_vine_step_covers_the_whole_clock() {
    let (mut wa, mut whole) = vine_plot(1, 0.0);
    let (mut wb, mut spread) = vine_plot(EVERY, 0.0);
    let held = |f: &Flora| {
        let cover = &f.view().cover;
        cover.vines().iter().map(|v| v.reserve + cover.faces_of(v.id).iter().map(|c| c.leafiness).sum::<f64>()).collect::<Vec<f64>>()
    };
    let start = held(&whole);
    for _ in 0..2 * EVERY {
        wa.step();
        whole.step_clocked(&mut wa, 1);
        wb.step();
        spread.step_clocked(&mut wb, 1);
    }
    let ticks = u64::from(2 * EVERY);
    assert_eq!(held(&spread).len(), start.len(), "the same vines live");
    for (k, ((a, b), h)) in held(&whole).iter().zip(held(&spread)).zip(start).enumerate() {
        let covered = (1..=ticks).filter(|t| t % u64::from(EVERY) == k as u64).max().expect("a step");
        let (da, db) = ((h - a) / ticks as f64, (h - b) / covered as f64);
        assert!(da > 0.0, "the dry plot's vines spend what they hold: {h} to {a}");
        assert!((da - db).abs() <= 0.02 * da, "band {k}'s vine spend per tick: whole {da}, spread {db}");
    }
    assert_closed(&whole, "whole");
    assert_closed(&spread, "spread");
}

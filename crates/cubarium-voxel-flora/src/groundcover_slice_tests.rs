//! **GC-SLICE: the ground-cover field steps in slices on the plant clock** — the
//! implementer's tests (an independent pass follows).
//!
//! Expectations come from the requirement and hand counts, never from a run's output:
//! every cell steps once per clock with the whole clock's ticks; a slice's step reads
//! nothing of the field outside its slice; root access is read again only where it was
//! never read or the soil inside its window changed (the stocks counted by brute force over
//! [`crate::groundcover::root_access_into`]); a new cell moves its own column's lists,
//! bounded by hand; a save taken mid-clock steps on exactly as the unsaved world; the
//! books close every sliced tick; and the field's storage order never shows.

use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, Materials, World};

use crate::groundcover::{FieldCell, GroundCover};
use crate::spread::{Active, SliceMap, take_spread_work};
use crate::{Command, DeathCause, Flora, FloraConfig, Site, Species};

const TURF: Species = Species::Springturf;
const PAD: Species = Species::Velvetpad;
const COVERS: [Species; 3] = [Species::Springturf, Species::Velvetpad, Species::Stonecushion];
/// The plant clock: every cell steps once in this many ticks.
const E: u32 = 8;
const W: u32 = 16;
const D: u32 = 12;

fn plain() -> World {
    let mut w = World::empty(VoxelConfig {
        width: W,
        height: 6,
        depth: D,
        voxel_m: 1.0,
        seed: 23,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        ..VoxelConfig::default()
    });
    let wp = Materials::DEFAULT.wilting_point(Material::Soil);
    let pore = wp + 0.7 * (Materials::DEFAULT.field_capacity(Material::Soil) - wp);
    let want = pore * Materials::DEFAULT.pore_capacity(Material::Soil) * w.config().voxel_volume();
    for z in 0..D {
        for x in 0..i64::from(W) {
            for y in 1..=2 {
                w.apply(WorldCommand::AddWater { x, y, z, volume_m3: want });
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    w
}

/// The field on, `slices` slices of `tile` (0: bands) on a clock of [`E`]; with `spread`
/// the covers fund packages, send runners and seed, else they only grow.
fn config(slices: u32, tile: u32, spread: bool) -> FloraConfig {
    let mut c = FloraConfig {
        groundcover_field: true,
        groundcover_cover_min: 0.05,
        groundcover_founder_cover: 1.0,
        step_every: E,
        plant_slices: slices,
        plant_slice_tile: tile,
        ..FloraConfig::default()
    };
    for s in COVERS {
        let sc = c.species_mut(s);
        sc.cure_after_s = 0.0;
        sc.cure_max_s = 0.0;
        sc.burr_pickup = 0.0;
        sc.propagule_rate = if spread { 0.5 } else { 0.0 };
        sc.clonal_share = 0.5;
        sc.runner_reach = 2;
        sc.seed_attrition_per_s = 0.05;
        sc.seed_max_age_s = 20.0;
    }
    c.seed_check_s = cubarium_voxel::DT;
    c
}

fn face(x: u32, z: u32) -> Site {
    Site { x, y: 2, z }
}

/// Turf and pad founded on two faces in three, the rest bare for spread to fill.
fn founded(c: FloraConfig, world: &World) -> Flora {
    let mut flora = Flora::new(c);
    for z in 0..D {
        for x in 0..W {
            if (x + 2 * z) % 3 == 0 {
                continue;
            }
            let species = if (x + z) % 2 == 0 { TURF } else { PAD };
            let wood = flora.config.species(species).wood_max;
            assert!(flora.apply(world, Command::SeedOnFace { site: face(x, z), species, wood }), "fixture: {species:?} on ({x}, {z})");
        }
    }
    flora
}

fn tick(flora: &mut Flora, world: &mut World) {
    world.step();
    flora.step_clocked(world, 1);
}

/// The cells of each slice of `map`.
fn per_slice(field: &GroundCover, map: &SliceMap) -> Vec<u64> {
    let mut n = vec![0u64; map.count() as usize];
    for c in field.cells() {
        n[map.slice_of(c.site.x, c.site.z) as usize] += 1;
    }
    n
}

/// The flora's held organic, mineral and energy close against its ledger.
fn assert_closes(flora: &Flora, when: &str) {
    let v = flora.view();
    for ((held, expected), what) in [
        (v.organic(), v.ledger.expected_organic()),
        (v.mineral(), v.ledger.expected_mineral()),
        (v.energy(), v.ledger.expected_energy()),
    ]
    .into_iter()
    .zip(["organic", "mineral", "energy"])
    {
        assert!((held - expected).abs() <= 1e-9 * held.abs().max(1e-6), "{when}: {what} holds {held}, the ledger expects {expected}");
    }
}

/// Every cell steps exactly once in a clock, each with the whole clock's ticks, one slice's
/// cells a tick; after the first clock no step files or scans the whole field.
#[test]
fn every_cell_steps_once_a_clock_with_the_whole_clocks_ticks() {
    for tile in [0u32, 3] {
        let mut world = plain();
        let mut flora = founded(config(4, tile, false), &world);
        let n = flora.field.len() as u64;
        // The first clock settles the slices' own counts (a fresh layer's first steps are short).
        for _ in 0..E {
            tick(&mut flora, &mut world);
        }
        assert_eq!(flora.field.len() as u64, n, "fixture: tile {tile}: cells came or went");
        let map = SliceMap::new(4, tile, world.config().wrap());
        let mut want = per_slice(&flora.field, &map);
        assert!(want.iter().filter(|&&k| k > 0).count() >= 2, "fixture: tile {tile}: one slice holds every cell {want:?}");
        take_spread_work();
        let mut got = Vec::new();
        let mut ticks = 0;
        for _ in 0..E {
            tick(&mut flora, &mut world);
            let w = take_spread_work();
            assert_eq!(w.field_filed, 0, "tile {tile}: a step filed the whole field again");
            assert_eq!(w.field_scanned, 0, "tile {tile}: a step scanned the whole field");
            if w.field_cells_stepped > 0 {
                got.push(w.field_cells_stepped);
            }
            ticks += w.field_cell_ticks;
        }
        assert_eq!(flora.field.len() as u64, n, "fixture: tile {tile}: cells came or went");
        want.retain(|&k| k > 0);
        want.sort_unstable();
        got.sort_unstable();
        assert_eq!(got, want, "tile {tile}: the cells stepped per tick are not one slice's each");
        assert_eq!(ticks, n * u64::from(E), "tile {tile}: the cells' steps did not cover the clock once");
    }
}

/// Root access is read once per stock; a clock with no terrain change reads none again; a
/// soil cell turned to rock is read again by exactly the stocks whose window holds it, and
/// the field then steps as one whose every entry was read fresh.
#[test]
fn root_access_is_read_again_only_where_the_soil_changed() {
    let mut world = plain();
    let mut flora = founded(config(4, 3, false), &world);
    for _ in 0..2 * E {
        tick(&mut flora, &mut world);
    }
    take_spread_work();
    for _ in 0..E {
        tick(&mut flora, &mut world);
    }
    let w = take_spread_work();
    assert_eq!(w.field_access_rebuilt, 0, "a clock with no terrain change read root access again");
    let (x, y, z) = (5u32, 1u32, 4u32);
    let edited = world.config().index(i64::from(x), y, z) as u32;
    let side = flora.config.groundcover_root_side_weight.max(0.0);
    let holds: u64 = {
        let view = world.view();
        flora
            .field
            .cells()
            .iter()
            .flat_map(|c| c.stocks.iter().map(move |s| (c.site, s.species)))
            .filter(|&(site, sp)| {
                let sc = flora.config.species(sp);
                let mut out = Vec::new();
                crate::groundcover::root_access_into(&view, site, sc.rooting_depth, sc.rooting_radius, side, &mut out);
                out.iter().any(|&(v, _)| v == edited)
            })
            .count() as u64
    };
    assert!(holds > 0, "fixture: no stock reaches the edited cell");
    world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Rock });
    // The twin forgets every cached entry before each step (a clone keeps none). Its world is
    // a copy with an identity of its own, which the flora's other world-bound caches also
    // read afresh: the field, the ground and the books are compared, not the whole save.
    let mut fresh = (flora.clone(), world.clone());
    let state = |f: &Flora| {
        let cells: Vec<FieldCell> = f.field.sorted().cloned().collect();
        let seeds: Vec<crate::groundcover::SeedDensity> = f.field.seeds_sorted().copied().collect();
        (cells, seeds, format!("{:?}", f.ground), format!("{:?}", f.ledger))
    };
    let mut rebuilt = 0;
    for t in 0..E {
        take_spread_work();
        tick(&mut flora, &mut world);
        rebuilt += take_spread_work().field_access_rebuilt;
        fresh.0 = fresh.0.clone();
        tick(&mut fresh.0, &mut fresh.1);
        assert!(state(&flora) == state(&fresh.0), "the cached field stepped apart from a fresh one at tick {t}");
    }
    assert_eq!(rebuilt, holds, "stocks read again after the edit");
}

/// A new cell at the front of the field moves its own column's index lists (bounded by hand:
/// its `x` run twice and its slice's list), not the field, and a cell taken out leaves every
/// other cell findable and every slice's list whole.
#[test]
fn a_new_cell_moves_its_columns_lists_not_the_field() {
    let n = 64u32;
    let mut field = GroundCover::default();
    field.cells = (0..n).flat_map(|x| (0..n).map(move |z| FieldCell { site: Site { x, y: 2, z }, faces: 1, stocks: Vec::new() })).collect();
    field.reindex();
    let map = SliceMap::new(40, 16, cubarium_voxel::Wrap { width: n, depth: n, wrap_z: true });
    let act = Active::slice(map.clone(), 0);
    field.prepare(&act);
    take_spread_work();
    field.entry(Site { x: 0, y: 3, z: 0 });
    let moved = take_spread_work().field_index_bytes_moved;
    let entry = std::mem::size_of::<(Site, u32)>() as u64;
    let biggest_slice = per_slice(&field, &map).into_iter().max().unwrap();
    let bound = 2 * u64::from(n) * entry + biggest_slice * std::mem::size_of::<Site>() as u64;
    let sorted_insert = u64::from(n * n) * std::mem::size_of::<FieldCell>() as u64;
    assert!(moved <= bound, "an insert moved {moved} bytes, more than its column's lists ({bound})");
    assert!(20 * moved < sorted_insert, "an insert moved {moved} bytes against a sorted list's {sorted_insert}");
    for gone in [Site { x: 0, y: 2, z: 0 }, Site { x: 0, y: 3, z: 0 }, Site { x: 63, y: 2, z: 63 }] {
        assert!(field.take(gone).is_some());
        assert!(field.cell_at(gone).is_none());
    }
    for (i, c) in field.cells().iter().enumerate() {
        assert_eq!(field.slot(c.site), Some(i), "{:?} lost its slot", c.site);
    }
    let mut members: Vec<u32> = (0..map.count()).flat_map(|k| field.members(&Active::slice(map.clone(), k))).collect();
    members.sort_unstable();
    assert_eq!(members, (0..field.len() as u32).collect::<Vec<_>>(), "the slices' lists are not the field");
}

/// A save taken mid-clock, with runners and seed crossing slice edges, loads and steps on
/// exactly as the unsaved world, tick for tick; and every sliced tick's books close.
#[test]
fn a_save_mid_clock_steps_on_exactly_and_the_books_close() {
    for tile in [0u32, 3] {
        let mut world = plain();
        let mut flora = founded(config(4, tile, true), &world);
        for t in 0..E + 3 {
            tick(&mut flora, &mut world);
            assert_closes(&flora, &format!("tile {tile}, tick {t}"));
        }
        let mut loaded_world = cubarium_voxel::snapshot::decode(&cubarium_voxel::snapshot::encode(&world)).expect("the world loads");
        let mut loaded = crate::snapshot::decode_in_world(&crate::snapshot::encode(&flora), &loaded_world).expect("the flora loads");
        for t in 0..3 * E {
            tick(&mut flora, &mut world);
            tick(&mut loaded, &mut loaded_world);
            assert_closes(&flora, &format!("tile {tile}, after the save, tick {t}"));
            assert!(crate::snapshot::encode(&flora) == crate::snapshot::encode(&loaded), "tile {tile}: the loaded world stepped apart at tick {t}");
        }
        let l = &flora.ledger;
        let lost: f64 = (0..DeathCause::COUNT).map(|c| l.cover_lost[c][TURF.index()]).sum::<f64>();
        assert!(l.cover_runner[TURF.index()] + l.cover_runner[PAD.index()] > 0.0, "fixture: tile {tile}: no runner rooted (lost {lost})");
        assert!(l.seeds_landed[TURF.index()] + l.seeds_landed[PAD.index()] > 0, "fixture: tile {tile}: no seed landed");
    }
}

/// The field's storage order never shows: the same field with its slots reversed steps to
/// the same bytes, whole and sliced.
#[test]
fn the_storage_order_never_shows() {
    for slices in [1u32, 4] {
        let mut world = plain();
        let mut flora = founded(config(slices, 3, true), &world);
        for _ in 0..E {
            tick(&mut flora, &mut world);
        }
        let mut other = (flora.clone(), world.clone());
        other.0.field.cells.reverse();
        other.0.field.seeds.reverse();
        other.0.field.reindex();
        assert!(other.0.field.cells()[0] != flora.field.cells()[0], "fixture: the order did not change");
        for t in 0..2 * E {
            tick(&mut flora, &mut world);
            tick(&mut other.0, &mut other.1);
            assert!(crate::snapshot::encode(&flora) == crate::snapshot::encode(&other.0), "{slices} slices: apart at tick {t}");
        }
    }
}


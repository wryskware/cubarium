//! **PATCH-FOLLOW, the independent pass on the grid**: the occupancy grid patched slab by slab
//! and column by column must equal a grid built from nothing from the same plants.
//!
//! 1. The pool index brought up from listed sites, round after round with no rebuild between,
//!    on columns holding several entries whose pools overlap the next entry up (runs that
//!    reach into their neighbour), with arrivals in the first, last and every slab, the same
//!    column edited many times in one round, and pools coming and going in one column: after
//!    each round the keys and every column's runs are [`PoolIndex::build`]'s of the new layer,
//!    and every column whose pool cells moved is returned. A listed departure is refused and
//!    leaves the index as it was.
//! 2. The law over a long run (180 ticks, the prefix sums never rebuilt between events) on an
//!    odd width with stands in the wrap columns x = 0 and x = W-1: after every read the cells,
//!    the stand records in order with their discs, the ground keys and the pools are a fresh
//!    grid's, through bites, arrivals, births and deaths, a rock, a dig, a roof, an editor seed,
//!    a save and load and a clone, at 1, 2 and 8 threads, read every tick and every third.
//!
//! Every expectation is a build from nothing; the patched grid is never its own oracle.
//! Fields are compared directly, not through the test-only packed view.

use super::*;
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, Materials, Topology, World, fixture};
use cubarium_voxel_flora::{Command as FloraCommand, Deposit, DepositKind, Flora, FloraConfig};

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

fn site(x: u32, y: u32, z: u32) -> Site {
    Site { x, y, z }
}

/// The index's keys and runs, read from its own fields.
fn index_of(p: &PoolIndex) -> (Vec<(Site, u64)>, Vec<Vec<(u32, u32, u64)>>) {
    (
        p.keys.iter().copied().collect(),
        p.columns.iter().map(|runs| runs.iter().map(|r| (r.0, r.1, r.2.to_bits())).collect()).collect(),
    )
}

// ------------------------------------------------------------- 1. the pool index by list

const PW: u32 = 7;
const PH: u32 = 14;
const PD: u32 = 4;
const DENSITY: f64 = 40.0;
/// The entries' heights in every column: a deep pool on one reaches past the next.
const YS: [u32; 5] = [1, 3, 5, 8, 10];

/// Litter worth `cells` cells of pool on this world (0: no pool).
fn litter_for(c: &cubarium_voxel::Config, cells: f64) -> f64 {
    cells * c.voxel_m * c.voxel_m * c.voxel_m * DENSITY
}

fn ground_at(s: Site, litter: f64) -> Ground {
    let mut g = Ground::new(s, 0.0);
    g.litter = litter;
    g
}

/// Per column, the pool cells `(from, to)` the layer lays, in ground order.
fn pool_cells(c: &cubarium_voxel::Config, layer: &[Ground]) -> Vec<Vec<(u32, u32)>> {
    let mut cols = vec![Vec::new(); (c.width * c.depth) as usize];
    for g in layer {
        if let Some(r) = pool_run(c, g, DENSITY) {
            cols[(g.site.z * c.width + g.site.x) as usize].push((r.0, r.1));
        }
    }
    cols
}

/// **The pool index from listed sites equals a build, round after round.**
#[test]
fn the_pool_index_by_list_equals_a_build_round_after_round() {
    let c = fixture::config(PW, PH, PD, Topology::Torus);
    let world = World::empty(c.clone());
    let view = world.view();
    let flora = Flora::new(FloraConfig::default());
    let litters = [0.0, litter_for(&c, 0.5), litter_for(&c, 2.5), litter_for(&c, 4.5)];
    let all: Vec<Site> = (0..PD).flat_map(|z| (0..PW).flat_map(move |x| YS.map(|y| site(x, y, z)))).collect();
    let mut rng = Rng(41);
    let mut layer: Vec<Ground> = Vec::new();
    for &s in &all {
        if rng.below(2) == 0 {
            layer.push(ground_at(s, litters[rng.below(4) as usize]));
        }
    }
    layer.sort_by_key(|g| g.site);
    let mut grid = LiveGrid::default();
    grid.pools = PoolIndex::build(&view, &layer, DENSITY);
    let (mut overlaps, mut two_runs, mut arrivals_seen, mut refusals) = (0, 0, 0, 0);
    for round in 0..80u32 {
        let what = format!("round {round}");
        let mut new = layer.clone();
        let mut listed: Vec<Site> = Vec::new();
        // Which entries change this round: a random few, or one slab's or column's all.
        let chosen = |s: Site, rng: &mut Rng| match round % 8 {
            1 => s.x == 0,
            2 => s.x == PW - 1,
            3 => s.x == 0 && s.z == 0,
            4 => s.y == YS[0] || s.y == YS[2],
            _ => rng.below(6) == 0,
        };
        for g in &mut new {
            if chosen(g.site, &mut rng) {
                g.litter = litters[rng.below(4) as usize];
                listed.push(g.site);
            }
        }
        // Arrivals on free sites (the same slabs as above on those rounds); never unlisted.
        for &s in &all {
            if layer.iter().all(|g| g.site != s) && chosen(s, &mut rng) && rng.below(2) == 0 {
                new.push(ground_at(s, litters[rng.below(4) as usize]));
                listed.push(s);
                arrivals_seen += 1;
            }
        }
        new.sort_by_key(|g| g.site);
        // Unchanged sites listed too, and a repeat; the list out of order.
        for _ in 0..3 {
            listed.push(layer[rng.below(layer.len() as u64) as usize].site);
        }
        if let Some(&s) = listed.first() {
            listed.push(s);
        }
        listed.reverse();
        // Every fifth round also names a departure: refused, nothing touched.
        if round % 5 == 4 {
            let gone = layer[rng.below(layer.len() as u64) as usize].site;
            let without: Vec<Ground> = new.iter().filter(|g| g.site != gone).cloned().collect();
            let before = index_of(&grid.pools);
            let fv = FloraView { ground: &without, ..flora.view() };
            let mut with_gone = listed.clone();
            with_gone.push(gone);
            assert!(grid.ground_touched(&view, &fv, DENSITY, &with_gone).is_none(), "{what}: a listed departure accepted");
            assert!(index_of(&grid.pools) == before, "{what}: a refused list changed the index");
            refusals += 1;
        }
        let fv = FloraView { ground: &new, ..flora.view() };
        let cols = grid.ground_touched(&view, &fv, DENSITY, &listed).unwrap_or_else(|| panic!("{what}: a complete list refused"));
        let built = PoolIndex::build(&view, &new, DENSITY);
        let (got, want) = (index_of(&grid.pools), index_of(&built));
        assert_eq!(got.0, want.0, "{what}: the ground keys");
        for (col, (a, b)) in got.1.iter().zip(&want.1).enumerate() {
            assert_eq!(a, b, "{what}: column {col}'s runs (x {}, z {})", col as u32 % PW, col as u32 / PW);
        }
        assert_eq!(got.1.len(), want.1.len(), "{what}: the columns");
        let (was, now) = (pool_cells(&c, &layer), pool_cells(&c, &new));
        for col in 0..was.len() {
            if was[col] != now[col] {
                assert!(cols.contains(&col), "{what}: column {col}, whose pool cells moved, not returned ({cols:?})");
            }
        }
        for runs in &now {
            two_runs += usize::from(runs.len() >= 2);
            overlaps += runs.windows(2).filter(|w| w[0].1 > w[1].0 - 1).count();
        }
        layer = new;
    }
    assert!(overlaps > 0 && two_runs > 0, "fixture: columns with two runs ({two_runs}) and a pool reaching past the next entry ({overlaps})");
    assert!(arrivals_seen > 20 && refusals > 0, "fixture: arrivals ({arrivals_seen}) and refusals ({refusals})");
}

// ------------------------------------------------------------- 2. the law, a long run

const V: f64 = 0.25;
const W: u32 = 13;
const H: u32 = 16;
const D: u32 = 6;
const SY: u32 = 2;

fn scene(seed: u64, slices: u32, step_every: u32) -> (World, Flora) {
    let mut world = World::empty(VoxelConfig { width: W, height: H, depth: D, voxel_m: V, topology: Topology::Torus, seed, rain_m_per_s: 0.0, ..VoxelConfig::default() });
    let cap = Materials::DEFAULT.pore_capacity(Material::Soil) * world.config().voxel_volume();
    for z in 0..D {
        for x in 0..i64::from(W) {
            for y in 1..=SY {
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
                world.apply(WorldCommand::AddWater { x, y, z, volume_m3: 0.7 * cap });
            }
        }
    }
    let mut fc = FloraConfig::for_voxel_size(V).drop_seeds_checked_each_tick();
    (fc.step_every, fc.plant_slices, fc.plant_slice_tile) = (step_every, slices, 2);
    for s in Species::ALL {
        fc.species_mut(s).propagule_rate = 4.0;
    }
    let mut flora = Flora::new(fc);
    let mut rng = Rng(seed);
    for z in 0..D {
        for x in 0..W {
            // The wrap columns always hold stands; the rest about two in three.
            if x != 0 && x != W - 1 && rng.below(3) == 0 {
                continue;
            }
            let species = Species::ALL[rng.below(Species::ALL.len() as u64) as usize];
            let sc = flora.config().species(species).clone();
            let wood = sc.alive_min + rng.unit() * (sc.wood_max - sc.alive_min);
            flora.apply(&world, FloraCommand::Seed { x: i64::from(x), z, species, wood });
        }
    }
    let fv = flora.view();
    assert!(fv.stands.iter().any(|s| s.site.x == 0) && fv.stands.iter().any(|s| s.site.x == W - 1), "fixture: stands in both wrap columns");
    (world, flora)
}

/// Bites and litter taken at random stands, deposits on bare faces (arrivals, some pooled).
fn disturb(rng: &mut Rng, flora: &mut Flora) {
    let sites: Vec<Site> = flora.view().stands.iter().map(|s| s.site).collect();
    for _ in 0..4 {
        if let Some(&s) = sites.get(rng.below(sites.len() as u64) as usize) {
            let lo = i64::from(SY) + rng.below(5) as i64;
            let _ = flora.take_foliage_in_layers(s, 2e-3 * rng.unit(), &(lo..=lo + 2));
            let _ = flora.take_litter(s, 1e-3 * rng.unit());
        }
    }
    if rng.below(3) == 0 {
        let x = [0, W - 1, rng.below(u64::from(W)) as u32][rng.below(3) as usize];
        for z in 0..D {
            let s = site(x, SY, z);
            if rng.below(2) == 0 && flora.view().ground_at(s).is_none() {
                let organic = if rng.below(2) == 0 { 50.0 } else { 1e-3 * rng.unit() };
                let kind = [DepositKind::Litter, DepositKind::Carrion, DepositKind::DeadWood][rng.below(3) as usize];
                let _ = flora.deposit(s, Deposit { kind, organic, mineral: 0.01 * organic, energy: 2.0 * organic });
            }
        }
    }
}

/// The grid against a fresh one, field by field.
pub(super) fn same_as_fresh(what: &str, grid: &LiveGrid, fresh: &LiveGrid) {
    let differ = grid.cells.iter().zip(&fresh.cells).filter(|(a, b)| a != b).count();
    assert!(grid.cells.len() == fresh.cells.len() && differ == 0, "{what}: the cells ({differ} differ)");
    let records = |g: &LiveGrid| -> Vec<_> {
        g.stands
            .iter()
            .map(|l| {
                let discs: Vec<_> = g.discs[l.discs.start as usize..l.discs.end as usize]
                    .iter()
                    .map(|d| (d.x, d.z, d.rows, d.span, d.r2.to_bits(), d.code, d.layer))
                    .collect();
                (l.key, l.species, l.wood, l.stock, l.span, discs)
            })
            .collect()
    };
    let (a, b) = (records(grid), records(fresh));
    if a != b {
        let k = a.iter().zip(&b).position(|(x, y)| x != y).unwrap_or(a.len().min(b.len()));
        panic!("{what}: the stand records, {} against {}, first difference at {k}:\n{:?}\n{:?}", a.len(), b.len(), a.get(k), b.get(k));
    }
    let (ia, ib) = (index_of(&grid.pools), index_of(&fresh.pools));
    assert_eq!(ia.0, ib.0, "{what}: the ground keys");
    assert!(ia.1 == ib.1, "{what}: the pool runs");
}

/// One run of the law; returns (splice-bearing patched reads, the longest stretch of them with
/// no rebuild).
fn long_law(seed: u64, slices: u32, step_every: u32, threads: usize, every: u32) -> (u32, u32) {
    let (mut world, mut flora) = scene(seed, slices, step_every);
    let fauna = crate::Fauna::new(crate::FaunaConfig::default());
    let mut grid = LiveGrid::default();
    let mut rng = Rng(seed ^ 0x9e37);
    let mut held: Option<cubarium_voxel_flora::TouchCursor> = None;
    let (mut spliced_reads, mut stretch, mut longest) = (0u32, 0u32, 0u32);
    for tick in 0..180u32 {
        disturb(&mut rng, &mut flora);
        match tick {
            // A rock over a stand in the last column.
            40 => {
                if let Some(s) = flora.view().stands.iter().find(|s| s.site.x == W - 1) {
                    world.apply(WorldCommand::SetMaterial { x: i64::from(s.site.x), y: s.site.y + 3, z: s.site.z, material: Material::Rock });
                }
            }
            // A dig under the first column's stands.
            55 => {
                for z in 0..D {
                    world.apply(WorldCommand::SetMaterial { x: 0, y: SY, z, material: Material::Air });
                }
            }
            // A roof over everything.
            70 => {
                for z in 0..D {
                    for x in 0..i64::from(W) {
                        world.apply(WorldCommand::SetMaterial { x, y: H - 3, z, material: Material::Rock });
                    }
                }
            }
            // An editor seed in the last column.
            85 => {
                let wood = flora.config().species(Species::ALL[0]).wood_max * 0.5;
                let _ = flora.apply(&world, FloraCommand::Seed { x: i64::from(W - 1), z: 3, species: Species::ALL[0], wood });
            }
            // A save and load of the plants.
            100 => {
                let bytes = cubarium_voxel_flora::snapshot::encode(&flora);
                flora = cubarium_voxel_flora::snapshot::decode_in_world(&bytes, &world).expect("the plants load");
            }
            // A clone of the world and the plants.
            115 => {
                world = world.clone();
                flora = flora.clone();
            }
            _ => {}
        }
        world.step();
        flora.step_clocked(&mut world, threads);
        if tick % every != every - 1 {
            continue;
        }
        let (view, fv) = (world.view(), flora.view());
        let spliced = held.and_then(|c| fv.touched_since(c)).is_some_and(|t| t.splices.is_some());
        let rebuilds = grid.rebuilds;
        grid.refresh(&view, &fv, &fauna.view(), threads, (false, false));
        let mut fresh = LiveGrid::default();
        fresh.refresh(&view, &fv, &fauna.view(), threads, (false, false));
        same_as_fresh(&format!("seed {seed} slices {slices} threads {threads} every {every} tick {tick}"), &grid, &fresh);
        if grid.rebuilds != rebuilds {
            stretch = 0;
        } else if spliced {
            spliced_reads += 1;
            stretch += 1;
            longest = longest.max(stretch);
        }
        held = Some(fv.touch_cursor());
    }
    (spliced_reads, longest)
}

/// **The grid equals a rebuild over a long run**, at 1, 2 and 8 threads, read every tick and
/// every third, with a slice a tick (20 slices) and with slices and gaps (2 over 4 ticks).
#[test]
fn the_grid_equals_a_rebuild_over_a_long_run_with_wrap_columns_and_every_event() {
    for (seed, slices, step_every, threads, every) in [(5u64, 20u32, 20u32, 1usize, 1u32), (7, 20, 20, 2, 3), (9, 2, 4, 8, 1), (13, 20, 20, 8, 1)] {
        let (spliced, longest) = long_law(seed, slices, step_every, threads, every);
        assert!(spliced > 10 && longest > 8, "fixture: patched reads after splices with no rebuild (seed {seed}: {spliced} in all, {longest} in a row)");
    }
}

/// Count the colony's edit paths on a play-size footprint, with a shallow world to
/// keep this manual CPU probe small. Read on successive flora ticks without growth.
#[test]
#[ignore = "study: run by name"]
fn colony_edit_work_counts() {
    let mut world = World::empty(fixture::config(512, 16, 512, Topology::Torus));
    let mut fc = FloraConfig::for_voxel_size(world.config().voxel_m);
    fc.step_every = 20;
    fc.plant_slices = 20;
    let mut flora = Flora::new(fc);
    let sites: Vec<_> = (0..512).flat_map(|x| (0..8).map(move |z| site(x, 1, z * 64))).collect();
    flora.expose(&sites);
    for x in (0..512).step_by(16) {
        world.apply(WorldCommand::SetMaterial { x, y: 1, z: 0, material: Material::Soil });
        let wood = flora.config().species(Species::Glowcap).wood_max * 0.5;
        flora.apply(&world, FloraCommand::Seed { x, z: 0, species: Species::Glowcap, wood });
    }
    let fauna = crate::Fauna::new(crate::FaunaConfig::default());
    let mut grid = LiveGrid::default();
    let mut beacons = crate::light::Beacons::default();
    let mut tick = 0;
    let mut read = |world: &World, flora: &Flora, label: &str| {
        tick += 1;
        let fv = FloraView { tick, ..flora.view() };
        let before = (beacons.full, grid.rebuilds, grid.touched, grid.relaid, beacons.sky_reads, beacons.sky_candidates, beacons.patched_cells);
        beacons.refresh(&world.view(), &fv, 1.0);
        grid.refresh(&world.view(), &fv, &fauna.view(), 1, (false, false));
        eprintln!("{label}: stands={} ground={} beacons={} full_beacons={} full_grid={} listed_stands={} listed_ground={} relaid_cols={} sky_reads={} sky_candidates={} patched_beacon_cells={}",
            fv.stands.len(), fv.ground.len(), beacons.list().len(), beacons.full-before.0, grid.rebuilds-before.1,
            grid.touched-before.2, grid.ground_by_list, grid.relaid-before.3, beacons.sky_reads-before.4, beacons.sky_candidates-before.5, beacons.patched_cells-before.6);
    };
    read(&world, &flora, "initial");
    world.apply(WorldCommand::SetMaterial { x: 0, y: 10, z: 0, material: Material::Rock });
    read(&world, &flora, "roof only");
    let id = flora.view().stands[0].id;
    flora.fell_stand(id).unwrap();
    read(&world, &flora, "fell");
    let s = site(16, 1, 0);
    flora.excavate(s);
    world.apply(WorldCommand::SetMaterial { x: 16, y: 1, z: 0, material: Material::Air });
    flora.expose(&[site(16, 0, 0)]);
    read(&world, &flora, "dig");
    flora.excavate(site(16, 0, 0));
    world.apply(WorldCommand::SetMaterial { x: 16, y: 1, z: 0, material: Material::Rock });
    flora.expose(&[s]);
    read(&world, &flora, "build");
    read(&world, &flora, "idle");
}

#[test]
fn colony_batches_match_every_grid_cell_and_pool() {
    let (mut world, mut flora) = scene(23, 4, 20);
    let fauna = crate::Fauna::new(crate::FaunaConfig::default());
    let mut grid = LiveGrid::default();
    let mut rng = Rng(33);
    grid.refresh(&world.view(), &flora.view(), &fauna.view(), 1, (false, false));
    for round in 0..24 {
        let count = if round == 12 { 40 } else { 1 + rng.below(6) };
        for _ in 0..count {
            let x = rng.below(W.into()) as u32;
            let z = rng.below(D.into()) as u32;
            if rng.below(4) == 0 && !flora.view().stands.is_empty() {
                let at = rng.below(flora.view().stands.len() as u64) as usize;
                let id = flora.view().stands[at].id;
                flora.fell_stand(id).unwrap();
            } else {
                let solid = world.view().is_solid(i64::from(x), SY, z);
                let (old, new, material) = if solid {
                    (SY, SY - 1, Material::Air)
                } else {
                    (SY - 1, SY, Material::Rock)
                };
                let parcel = flora.excavate(site(x, old, z));
                world.apply(WorldCommand::SetMaterial { x: x.into(), y: SY, z, material });
                flora.expose(&[site(x, new, z)]);
                flora.return_from_colony(site(x, new, z), parcel).unwrap();
            }
        }
        grid.refresh(&world.view(), &flora.view(), &fauna.view(), 1, (false, false));
        let mut fresh = LiveGrid::default();
        fresh.refresh(&world.view(), &flora.view(), &fauna.view(), 1, (false, false));
        same_as_fresh(&format!("colony batch {round}"), &grid, &fresh);
        assert_eq!(flora.crowns_rebuild_diff(&world), None);
    }
    assert!(grid.touched > 0 && grid.rebuilds > 0);
}

/// SIM3X-EDITS (independent pass): colony edits on seams, stacks and column ends.
#[path = "colony_edit_grid_indep_tests.rs"]
mod colony_edit_indep;

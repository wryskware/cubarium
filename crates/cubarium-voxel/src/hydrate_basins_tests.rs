//! [`basins`] at scale (TERRAIN-STACK-4-MEM, 2026-10-24): round 4 seed 2 of the stacked map
//! had 770 basin floors, hundreds of them tied at the lake's bottom row, and the cell-by-cell
//! growth copied the whole open air above once per tied floor (22 M cells each, 54 GB).
//! The sheet-wise growth must give the same basins and do work bounded by the world, not by
//! floors times the world.
use super::*;
use crate::{Config, Material, Topology};
use std::cell::Cell;
use std::sync::Arc;

thread_local! {
    // Count cell scans for up-neighbours and copies into basin output. Sheet-id work
    // and the initial sheet discovery are excluded. Separate tests cannot interfere.
    static GROWTH_CELLS: Cell<usize> = const { Cell::new(0) };
}

pub(super) fn record_growth_cells(count: usize) {
    GROWTH_CELLS.with(|work| work.set(work.get() + count));
}

/// A world of `width × height × depth`, every cell `solid(x, y, z)` decides rock, the rest air.
fn world_of(width: u32, height: u32, depth: u32, topology: Topology, solid: impl Fn(u32, u32, u32) -> bool) -> World {
    let mut world = World::empty(Config { width, height, depth, topology, ..Config::default() });
    let c = world.config().clone();
    let m = Arc::make_mut(&mut world.material);
    for y in 0..height {
        for z in 0..depth {
            for x in 0..width {
                m[c.index(x as i64, y, z)] = if solid(x, y, z) { Material::Rock } else { Material::Air };
            }
        }
    }
    world
}

/// A small deterministic hash: rough terrain without a random-number dependency.
fn hash(seed: u64, x: u32, y: u32, z: u32) -> u64 {
    let mut h = seed ^ 0x9e37_79b9_7f4a_7c15;
    for v in [x, y, z] {
        h = (h ^ v as u64).wrapping_mul(0x1000_0000_01b3).rotate_left(29);
    }
    h ^ (h >> 31)
}

/// Rough ground with overhangs, caves and many small pits: a column height plus noise in
/// the rock, so floors tie, sheets merge above them and bowls spill into one another.
fn rough(seed: u64, topology: Topology) -> World {
    let (w, h, d) = (12, 10, 7);
    world_of(w, h, d, topology, |x, y, z| {
        if y == 0 {
            return true;
        }
        let ground = 1 + (hash(seed, x, 0, z) % 6) as u32;
        let noise = hash(seed, x, y, z) % 100;
        if y < ground { noise >= 18 } else { noise < 12 }
    })
}

#[test]
fn sheet_growth_gives_the_cellwise_basins() {
    let mut tied = 0;
    for topology in [Topology::Ring, Topology::Torus] {
        for seed in 0..200 {
            let world = rough(seed, topology);
            let list = basins(&world);
            assert_eq!(list, cellwise(&world), "seed {seed} {topology:?}");
            tied += list.windows(2).filter(|p| p[0].floor_y == p[1].floor_y).count();
        }
    }
    // The fixture is only a check if floors tie in it, which is where the claims decide.
    assert!(tied > 100, "only {tied} tied floors");
}

#[test]
fn every_void_cell_is_in_at_most_one_basin_with_many_tied_floors() {
    // One open lake bed at y = 2 pitted with a single-cell hole in every other column of
    // every other row: 32² / 4 = 256 floors, all at y = 1 under the same open air.
    let (w, h, d) = (32, 24, 32);
    let world = world_of(w, h, d, Topology::Torus, |x, y, z| y == 0 || (y == 1 && !(x % 2 == 0 && z % 2 == 0)));
    let list = basins(&world);
    let c = world.config();
    let mut seen = vec![false; c.cells()];
    for b in &list {
        for &i in &b.cells {
            assert!(!std::mem::replace(&mut seen[i], true), "cell {i} in two basins");
        }
    }
    assert_eq!(list.iter().filter(|b| b.floor_y == 1).count(), 256);
    // The first tied floor holds the open air; the others keep their own pit.
    let air = (w * d * (h - 2)) as usize;
    assert_eq!(list[0].cells.len(), 1 + air);
    assert!(list[1..].iter().all(|b| b.cells.len() == 1 && b.spill_y == h));
}

#[test]
fn tied_floors_under_open_air_cost_the_world_not_floors_times_the_world() {
    // 576 single-cell pits at the lowest row under 48² × 38 of open air. Growth may
    // scan each open cell for up-neighbours and copy it into output once, regardless
    // of how many floors tie. Count those operations, independent of machine speed.
    let (w, h, d) = (48, 40, 48);
    let world = world_of(w, h, d, Topology::Torus, |x, y, z| y == 0 || (y == 1 && !(x % 2 == 0 && z % 2 == 0)));
    GROWTH_CELLS.with(|work| work.set(0));
    let list = basins(&world);
    let growth_cells = GROWTH_CELLS.with(Cell::get);
    let pits = (w / 2 * (d / 2)) as usize;
    assert_eq!(list.iter().filter(|b| b.floor_y == 1).count(), pits);
    let plane = (w * d) as usize;
    let air = plane * (h - 2) as usize;
    let open = world.material.iter().filter(|m| !m.is_solid()).count();
    assert_eq!(open, pits + air);
    assert_eq!(list.iter().map(|b| b.cells.len()).sum::<usize>(), open);
    let bound = 2 * open;
    // Old growth, per pit: clone the floor twice, scan every level except the top,
    // then copy each level above the floor into both `level` and `cells`. Derive its
    // exact work without allocating hundreds of MB to run the pathological oracle.
    let old_growth_cells = pits * (2 + (1 + air - plane) + 2 * air);
    let message = format!(
        "growth visited/copied {growth_cells} cells; old cellwise growth {old_growth_cells}; \
         bound {bound} (2 × {open} open cells, {pits} tied pits)"
    );
    // Also ensure the fixture and instrumentation exercise substantial work.
    assert!(growth_cells >= open, "{message}");
    assert!(old_growth_cells > 100 * bound, "{message}");
    assert!(growth_cells <= bound, "{message}");
    eprintln!("{message}");
}

/// The cell-by-cell growth [`basins`] used before 2026-10-24, kept as the oracle.
fn cellwise(world: &World) -> Vec<Basin> {
    let c = world.config();
    let (w, h, d) = (c.width as usize, c.height as usize, c.depth as usize);
    let plane = w * d;
    let wrap = c.wrap();
    let material = &world.material;
    let void = |i: usize| !material[i].is_solid();

    // One pass upward. At each level the void is cut into **sheets** — connected in
    // `(x, z)`, `x` wrapping (and `z` on a torus) — and each sheet learns the lowest `y` anything on it can
    // reach by going down or sideways, which is the floor of the basin it drains into.
    let mut sheet_of = vec![u32::MAX; plane * h];
    let mut sheet_cells: Vec<Vec<usize>> = Vec::new();
    let mut sheet_low: Vec<u32> = Vec::new();
    let mut sheet_basin: Vec<u32> = Vec::new();
    let mut floors: Vec<u32> = Vec::new();
    let mut comp = vec![u32::MAX; plane];
    for y in 0..h {
        comp.fill(u32::MAX);
        let first = sheet_cells.len();
        for col in 0..plane {
            if !void(y * plane + col) || comp[col] != u32::MAX {
                continue;
            }
            let sid = sheet_cells.len();
            comp[col] = sid as u32;
            let mut cells = vec![col];
            let mut k = 0;
            while k < cells.len() {
                let cur = cells[k];
                k += 1;
                let (x, z) = (cur % w, cur / w);
                let around = [
                    Some(((x + 1) % w, z)),
                    Some(((x + w - 1) % w, z)),
                    wrap.z(z as i64 + 1).map(|nz| (x, nz as usize)),
                    wrap.z(z as i64 - 1).map(|nz| (x, nz as usize)),
                ];
                for (nx, nz) in around.into_iter().flatten() {
                    let nc = nz * w + nx;
                    if comp[nc] == u32::MAX && void(y * plane + nc) {
                        comp[nc] = sid as u32;
                        cells.push(nc);
                    }
                }
            }
            sheet_cells.push(cells.into_iter().map(|col| y * plane + col).collect());
            sheet_low.push(y as u32);
            sheet_basin.push(u32::MAX);
        }
        for sid in first..sheet_cells.len() {
            // What lies under this sheet? The lowest thing it drains to, and whose basin.
            let mut best: Option<(u32, u32)> = None;
            if y > 0 {
                for &i in &sheet_cells[sid] {
                    let b = i - plane;
                    if void(b) {
                        let bs = sheet_of[b] as usize;
                        let key = (sheet_low[bs], sheet_basin[bs]);
                        if best.is_none_or(|cur| key < cur) {
                            best = Some(key);
                        }
                    }
                }
            }
            let (l, basin) = best.unwrap_or_else(|| {
                // Nothing under any of it: water here cannot get lower. A basin floor.
                floors.push(sid as u32);
                (y as u32, floors.len() as u32 - 1)
            });
            sheet_low[sid] = l;
            sheet_basin[sid] = basin;
            for &i in &sheet_cells[sid] {
                sheet_of[i] = sid as u32;
            }
        }
    }

    // The ground each basin catches: void resting directly on solid, by where it drains.
    // The share of it the sky reaches is counted beside it: per column, the lowest row with
    // nothing solid above it (`h` for a column whose top row is solid).
    let mut sky_from = vec![0usize; plane];
    for (col, from) in sky_from.iter_mut().enumerate() {
        *from = (0..h).rev().find(|&y| !void(y * plane + col)).map_or(0, |y| y + 1);
    }
    let mut catchment = vec![0usize; floors.len()];
    let mut sky_catchment = vec![0usize; floors.len()];
    for i in 0..plane * h {
        if void(i) && (i < plane || material[i - plane].is_solid()) {
            let b = sheet_basin[sheet_of[i] as usize];
            if (b as usize) < catchment.len() {
                catchment[b as usize] += 1;
                if i / plane >= sky_from[i % plane] {
                    sky_catchment[b as usize] += 1;
                }
            }
        }
    }

    // Grow each pool upward while the void above it still drains nowhere lower. The
    // first level that can reach lower ground is the spill. The ring's **lowest** basin
    // has nothing lower anywhere, so it has no rim: it is the ring's own lake, and only
    // the inventory stops it.
    let mut out: Vec<Basin> = Vec::with_capacity(floors.len());
    let mut above_seen = vec![false; sheet_cells.len()];
    for (b, &sid0) in floors.iter().enumerate() {
        let floor_y = sheet_low[sid0 as usize];
        let mut cells = sheet_cells[sid0 as usize].clone();
        let mut level = cells.clone();
        let mut y = floor_y as usize;
        let spill_y = loop {
            if y + 1 >= h {
                break h as u32;
            }
            let mut above: Vec<u32> = Vec::new();
            for &i in &level {
                let up = i + plane;
                if void(up) {
                    let sid = sheet_of[up];
                    if !std::mem::replace(&mut above_seen[sid as usize], true) {
                        above.push(sid);
                    }
                }
            }
            for &sid in &above {
                above_seen[sid as usize] = false;
            }
            if above.is_empty() || above.iter().any(|&s| sheet_low[s as usize] < floor_y) {
                break (y + 1) as u32;
            }
            level = above
                .iter()
                .flat_map(|&s| sheet_cells[s as usize].iter().copied())
                .collect();
            cells.extend_from_slice(&level);
            y += 1;
        };
        out.push(Basin {
            cells,
            floor_y,
            spill_y,
            catchment: catchment[b].max(1),
            sky_catchment: sky_catchment[b],
        });
    }
    out.sort_by_key(|b| (b.floor_y, b.cells.first().copied().unwrap_or(0)));
    // Two pools that overlap are one pool as far as the water is concerned; give each
    // cell to the lowest basin that claims it, so no volume is counted twice.
    let mut claimed = vec![false; plane * h];
    for b in &mut out {
        b.cells
            .retain(|&i| !std::mem::replace(&mut claimed[i], true));
    }
    out.retain(|b| !b.cells.is_empty());
    out
}

//! **Raised lakes** (RAISED-LAKES, Wrysk 2026-10-23: "raised lakes as a separate water package
//! alongside?" "yah go with A"): lakes standing above the water table, each at its own level,
//! that a terrain generator declares and the world founds full and keeps.
//!
//! The findings behind it are `design/7_Research/raised-lakes-2026-10-23.md`. The water itself
//! needs nothing new to hold a perched lake (a bowl holds what stands below its spill, and the
//! virtual pipes carry what tops it over the lip to the next bowl down); what was missing:
//!
//! - **Founding it full.** `hydrate` filled the lake its generator names by datum and gave
//!   every other basin a catchment share (the planned maps none), so a perched bowl founded as
//!   full as its share happened to be. A declared lake is filled to its level out of the
//!   world's inventory, straight after the principal lake ([`fill`]), under both pre-rolls.
//! - **A bed that holds.** Water on rock infiltrates at rock's conductivity (5 µm/s: 1.8 cm an
//!   hour) and on soil faster, which is a third of what a bowl lost to evaporation in the
//!   probe. A **sealed** lake's bed passes no water: free water standing in its cells is never
//!   offered to the ground under them (the clay or silt seal a real perched lake stands on).
//!   The ground round it is ordinary: rain on the shore soaks in as anywhere.
//! - **Its own feed.** A lake loses water to the air; rain on its catchment and the spill of a
//!   lake above it are the feeds the geometry already gives. [`RaisedLake::feed_m3_per_s`]
//!   adds a spring of its own, drawn from the aquifer above the stream's floor
//!   ([`crate::Config::reentry_floor_head_m`]) as the head-driven spring is, so the books
//!   close as they did: the water runs out over the lake's lip, down to the lakes below and
//!   back to the aquifer through the principal lake's floor.
//!
//! **The declaration** ([`crate::World::declare_raised_lake`], or `[[world.raised_lakes]]` in a
//! world's TOML): a void cell inside the bowl, the row the water stands below, whether the bed
//! is sealed, and the lake's own feed. The lake is the void connected to that cell below its
//! level, never past the bowl's spill ([`extent`]); nothing about it is stored but the
//! declaration, so a dig that lowers the rim lowers the lake.

use rustc_hash::FxHashSet;
use serde::{Deserialize, Serialize};

use crate::World;

/// **A raised lake**, as its generator declares it (`[[world.raised_lakes]]`).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RaisedLake {
    /// A void cell inside the bowl, `[x, y, z]` (it may stand above the floor: the lake is
    /// found from the lowest connected floor beneath that column).
    pub at: [u32; 3],
    /// The water stands in the rows below this one, never past the bowl's spill. A generator
    /// filling its bowl to the lip names the world's height (or the spill's row).
    pub level_y: u32,
    /// Whether the bed holds: water standing in the lake never infiltrates the ground under it.
    pub sealed: bool,
    /// The lake's own spring, m³/s out of the aquifer while it stands over the stream's floor:
    /// what tops the lake runs out over its lip (0: rain and the lakes above feed it). With
    /// the Core's drawdown (`Core::drawdown`) it runs with the Core's pump (paused in a dry
    /// season) and down to the drawdown's low-water floor.
    pub feed_m3_per_s: f64,
}

impl Default for RaisedLake {
    fn default() -> RaisedLake {
        RaisedLake {
            at: [0, 0, 0],
            level_y: 0,
            sealed: true,
            feed_m3_per_s: 0.0,
        }
    }
}

impl RaisedLake {
    /// The declared cell.
    pub fn cell(&self) -> (u32, u32, u32) {
        (self.at[0], self.at[1], self.at[2])
    }
}

/// Where a raised lake stands, from the geometry now ([`extent`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Extent {
    /// Its cells, every void cell connected to its floor below `level_y`, in the order the
    /// fill reached them (row by row from the floor).
    pub cells: Vec<usize>,
    /// The floor's row: the lowest cell.
    pub floor_y: u32,
    /// The row the water stands below: the declared level, or the spill if that is lower.
    pub level_y: u32,
    /// The bowl's spill (it holds the rows below it), when it is at or under the declared
    /// level; `None` when the bowl holds water higher than the lake is declared.
    pub spill_y: Option<u32>,
}

/// Cells a lake may grow to before it counts as no lake at all (a bowl with no spill under its
/// level is the world's lowest ground, not a raised lake): four whole layers of the world. A
/// structural bound, not a knob.
const MAX_LAYERS: usize = 4;

/// **The lake's extent**: from its declared column, find the lowest floor connected at or
/// below its own floor (a shelf may lead down into the same bowl). Grow that void a row at a time,
/// every void cell joined to it face by face below
/// the row reached — until it reaches the declared level or a row at which it would reach
/// ground lower than its floor (the spill: it holds the rows below that one). `None` if the
/// cell is solid or outside the world, or the lake would outgrow [`MAX_LAYERS`].
pub fn extent(world: &World, lake: &RaisedLake) -> Option<Extent> {
    let c = world.config();
    let (x, y, z) = lake.cell();
    if x >= c.width || y >= c.height || z >= c.depth {
        return None;
    }
    let plane = c.width as usize * c.depth as usize;
    let solid = |i: usize| world.material[i].is_solid();
    let mut floor = c.index_at(i64::from(x), y, i64::from(z))?;
    if solid(floor) {
        return None;
    }
    while floor >= plane && !solid(floor - plane) {
        floor -= plane;
    }
    let top = lake.level_y.min(c.height);
    let mut cells: Vec<usize> = Vec::new();
    let mut seen: FxHashSet<usize> = FxHashSet::default();
    // Cells over the lake, by row, waiting for the level to reach them.
    let mut above: Vec<Vec<usize>> = vec![Vec::new(); c.height as usize];
    let mut queue: Vec<usize> = Vec::new();
    let cap = plane * MAX_LAYERS;
    let neighbours = |i: usize| {
        let (x, y, z) = c.coords(i);
        let (x, zi) = (i64::from(x), i64::from(z));
        [
            Some(c.index(x + 1, y, z)),
            Some(c.index(x - 1, y, z)),
            c.index_at(x, y, zi + 1),
            c.index_at(x, y, zi - 1),
            (y > 0).then(|| i - plane),
            (y + 1 < c.height).then(|| i + plane),
        ]
    };
    // Discover the whole space under the column's floor before calling a descent a spill.
    // Starting on a shelf must find the deep end, while raising an established lake to a
    // lower basin still counts as spilling. Pick a stable lowest cell regardless of seed.
    let column_floor = floor;
    let ceiling = floor / plane;
    seen.insert(floor);
    queue.push(floor);
    while let Some(i) = queue.pop() {
        floor = floor.min(i);
        for j in neighbours(i).into_iter().flatten() {
            if j / plane <= ceiling && !solid(j) && seen.insert(j) {
                if seen.len() > cap {
                    return None;
                }
                queue.push(j);
            }
        }
    }
    let floor_y = (floor / plane) as u32;
    seen.clear();
    above[floor_y as usize].push(floor);
    let mut level = floor_y;
    while level < top {
        // Raise the lake to hold row `level`: the cells of that row it touches, and all that
        // joins them below the new level.
        let kept = cells.len();
        let mut spilled = false;
        queue.clear();
        for i in std::mem::take(&mut above[level as usize]) {
            if !solid(i) && seen.insert(i) {
                cells.push(i);
                queue.push(i);
            }
        }
        while let Some(i) = queue.pop() {
            for j in neighbours(i).into_iter().flatten() {
                if solid(j) || seen.contains(&j) {
                    continue;
                }
                let jy = (j / plane) as u32;
                if jy > level {
                    above[jy as usize].push(j);
                    continue;
                }
                if jy < floor_y {
                    spilled = true;
                    break;
                }
                seen.insert(j);
                cells.push(j);
                queue.push(j);
            }
            if spilled || cells.len() > cap {
                break;
            }
        }
        if spilled {
            cells.truncate(kept);
            // A seed over a rim or slope must not declare the lake it drains into.
            if !cells.contains(&column_floor) {
                return None;
            }
            return Some(Extent {
                cells,
                floor_y,
                level_y: level,
                spill_y: Some(level),
            });
        }
        if cells.len() > cap {
            return None;
        }
        level += 1;
    }
    Some(Extent {
        cells,
        floor_y,
        level_y: level,
        spill_y: None,
    })
}

/// The same refusal checks for a generator's declaration and a config's declaration.
pub(crate) fn checked_extent(world: &World, lake: &RaisedLake) -> anyhow::Result<Extent> {
    anyhow::ensure!(
        lake.feed_m3_per_s.is_finite() && lake.feed_m3_per_s >= 0.0,
        "a raised lake's feed is {} m3/s",
        lake.feed_m3_per_s
    );
    let e = extent(world, lake).ok_or_else(|| {
        anyhow::anyhow!(
            "no raised lake at {:?}: solid, outside the world, or no bowl under its level",
            lake.at
        )
    })?;
    anyhow::ensure!(
        !e.cells.is_empty(),
        "a raised lake at {:?} with its level {} at or under its floor {}",
        lake.at,
        lake.level_y,
        e.floor_y
    );
    let c = world.config();
    // Generators declare before the initial aquifer is installed; live callers use its
    // current head. A recipe may request a higher founding table than the base config.
    let table_m = world
        .aquifer_head_m()
        .max(c.initial_aquifer_head_m)
        .max(c.landform.water().map_or(0.0, |w| w.aquifer_head_m));
    let floor_m = f64::from(e.floor_y) * c.voxel_m;
    anyhow::ensure!(
        floor_m >= table_m,
        "raised lake at {:?} has floor {floor_m} m below the shared water table {table_m} m",
        lake.at
    );
    Ok(e)
}

/// Check declarations once their terrain exists, before founding can silently skip one.
pub(crate) fn validate_declarations(world: &mut World) -> anyhow::Result<()> {
    for k in 0..world.config.raised_lakes.len() {
        let lake = world.config.raised_lakes[k];
        let e = checked_extent(world, &lake)
            .map_err(|err| anyhow::anyhow!("world.raised_lakes[{k}] at {:?}: {err}", lake.at))?;
        world.config.raised_lakes[k].level_y = e.level_y;
    }
    Ok(())
}

/// Every declared lake's extent now, in declaration order (`None` where [`extent`] found none).
pub fn extents(world: &World) -> Vec<Option<Extent>> {
    world
        .config()
        .raised_lakes
        .iter()
        .map(|l| extent(world, l))
        .collect()
}

/// **Founding it full**: each declared lake raised to its level out of `budget`, lake by lake
/// in declaration order and row by row from each floor, the last row reached part filled
/// evenly; a cell is raised to full and never lowered. The volume placed (the caller books it).
pub(crate) fn fill(world: &mut World, budget: f64) -> f64 {
    let vol = world.config().voxel_volume();
    let mut rest = budget.max(0.0);
    let mut placed = 0.0;
    for e in extents(world).into_iter().flatten() {
        let mut cells = e.cells;
        cells.sort_by_key(|&i| (world.config().coords(i).1, i));
        let mut k = 0;
        while k < cells.len() && rest > 0.0 {
            let y = world.config().coords(cells[k]).1;
            let end = cells[k..]
                .iter()
                .position(|&i| world.config().coords(i).1 != y)
                .map_or(cells.len(), |n| k + n);
            let room: f64 = cells[k..end]
                .iter()
                .map(|&i| (1.0 - world.free[i]).max(0.0))
                .sum::<f64>()
                * vol;
            if room > 0.0 {
                let share = (rest / room).min(1.0);
                for &i in &cells[k..end] {
                    let add = (1.0 - world.free[i]).max(0.0) * share;
                    world.free.set(i, world.free[i] + add);
                    placed += add * vol;
                }
                rest -= room * share;
                if share < 1.0 {
                    break;
                }
            }
            k = end;
        }
    }
    placed
}

/// The cells of every **sealed** declared lake now.
pub fn sealed_cells(world: &World) -> FxHashSet<usize> {
    world
        .config()
        .raised_lakes
        .iter()
        .filter(|l| l.sealed)
        .filter_map(|l| extent(world, l))
        .flat_map(|e| e.cells)
        .collect()
}

/// **A cache, not state:** per column, the rows `lo..=hi` a sealed lake's water stands in
/// (`(1, 0)`, an empty range, elsewhere), for the terrain version and the declarations it was
/// read at. Empty when no lake is sealed, which every world without one costs nothing for.
#[derive(Clone, Default)]
pub(crate) struct Seal {
    version: Option<u64>,
    lakes: Vec<RaisedLake>,
    pub(crate) cols: Vec<(u16, u16)>,
}

impl Seal {
    /// This cache, rebuilt first if the terrain or the declarations moved since it was read.
    pub(crate) fn ensure(mut self, w: &World) -> Seal {
        if self.version == Some(w.terrain_version) && self.lakes == w.config.raised_lakes {
            return self;
        }
        self.version = Some(w.terrain_version);
        self.lakes = w.config.raised_lakes.clone();
        self.cols.clear();
        let plane = w.config.width as usize * w.config.depth as usize;
        for lake in w.config.raised_lakes.iter().filter(|l| l.sealed) {
            let Some(e) = extent(w, lake) else { continue };
            if self.cols.is_empty() {
                self.cols = vec![(1, 0); plane];
            }
            for i in e.cells {
                let (col, y) = (i % plane, (i / plane) as u16);
                let r = &mut self.cols[col];
                *r = if r.0 > r.1 {
                    (y, y)
                } else {
                    (r.0.min(y), r.1.max(y))
                };
            }
        }
        self
    }

    /// Whether free water in row `y` of column `col` stands on a sealed bed.
    #[inline]
    pub(crate) fn holds(cols: &[(u16, u16)], col: usize, y: usize) -> bool {
        cols.get(col)
            .is_some_and(|&(lo, hi)| (usize::from(lo)..=usize::from(hi)).contains(&y))
    }
}

impl PartialEq for Seal {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl std::fmt::Debug for Seal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Seal")
    }
}

#[cfg(test)]
#[path = "raised_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "raised_indep_tests.rs"]
mod indep_tests;

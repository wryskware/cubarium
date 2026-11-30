//! Water already in place: one inventory, split four ways, poured into the geometry.
//!
//! `design/terrain-generation-plan-2026-09-21.md` §4. A fresh staged world is charged a
//! single total — [`Water::inventory_m`] metres over its footprint — and the atmosphere,
//! the aquifer, the pore water and the pools are **shares of that one number**, never
//! four independent targets. What the geometry cannot hold ends up in the aquifer, so
//! the four stores sum to the inventory exactly.
//!
//! Pools come from the geometry, not from a level: [`basins`] finds every place in the
//! **void** where water cannot get any lower, which is a surface depression, a valley
//! floor and the bowl floor of a grotto alike, and each one fills to one head. The
//! shares follow each basin's own catchment — the ground that drains into it — so a
//! ring does not put its whole inventory in its single lowest hollow and leave every
//! depression and every grotto dry.
//!
//! Nothing here is a claim of hydrological equilibrium. [`crate::World::settle`] runs
//! the world's own solver afterwards and measures what it did.

use serde::{Deserialize, Serialize};

use crate::World;
use crate::recipe::Water;

/// **The founding's rock moisture** (`[world.rock_founding]`, ROCK-FOUNDING 2026-10-19;
/// Wrysk's call on `design/groundcover-field-plan-2026-10-18.md` §6.3 V3: "found rock drier
/// first"). A fresh world's rock is not wetted to its field capacity everywhere: it holds
/// what the water table and the rain would leave in it, so wet cliffs and dry ones differ
/// from tick 0.
///
/// Every rock voxel above the water table is founded at the largest of
/// - **the dry residual**, [`RockFounding::residual_fill`];
/// - **the capillary fringe** over the table: `residual + (1 - residual) · e^(-h / fringe_m)`,
///   `h` the voxel centre's height above the table (saturated at the table, back to the
///   residual a few `fringe_m` up);
/// - **the rain's reach**: field capacity for a voxel within [`RockFounding::rain_depth_m`]
///   of its column's sky surface through porous ground only (the rows rain soaks into: a
///   roofed or overhung run is out of reach);
/// - **the spring's halo**: `residual + (fc - residual) · e^(-d / spring_reach_m)`, `d` the
///   distance to the spring cell, metres;
///
/// capped at saturation. Soil keeps its field capacity, and everything under the table is
/// saturated as before. The soil buckets ([`crate::soil`]) hold one fill per layer, so a
/// deep layer reads the mean of its rows' targets. Off, rock founds at field capacity like
/// soil (the rule before).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RockFounding {
    /// Switch: found rock by the rules above (true) or at its field capacity (false).
    pub enabled: bool,
    /// The fill (fraction of pore capacity) rock holds far from every water source. The
    /// default is rock's wilting point: dried as far as roots can dry it.
    pub residual_fill: f64,
    /// The capillary fringe's e-folding height over the water table, metres.
    pub fringe_m: f64,
    /// How deep the rain soaks rock to field capacity below its column's sky surface,
    /// metres.
    pub rain_depth_m: f64,
    /// The spring's wet halo's e-folding distance, metres (0: none).
    pub spring_reach_m: f64,
}

impl Default for RockFounding {
    fn default() -> RockFounding {
        RockFounding {
            enabled: true,
            residual_fill: 0.2,
            fringe_m: 0.5,
            rain_depth_m: 0.5,
            spring_reach_m: 1.5,
        }
    }
}

impl RockFounding {
    /// The founding fill of a rock voxel `h` metres above the table (centre), `depth_m`
    /// below its column's sky surface through porous ground (`None`: rain cannot reach it)
    /// and `spring_m` from the spring (`None`: no spring), with rock's field capacity `fc`.
    pub fn fill(&self, fc: f64, h: f64, depth_m: Option<f64>, spring_m: Option<f64>) -> f64 {
        let residual = self.residual_fill.min(1.0);
        let mut f = residual;
        if self.fringe_m > 0.0 {
            f = f.max(residual + (1.0 - residual) * (-h.max(0.0) / self.fringe_m).exp());
        }
        if depth_m.is_some_and(|d| d <= self.rain_depth_m) {
            f = f.max(fc);
        }
        if let (Some(d), true) = (spring_m, self.spring_reach_m > 0.0) {
            f = f.max(residual + (fc - residual).max(0.0) * (-d / self.spring_reach_m).exp());
        }
        f.clamp(0.0, 1.0)
    }
}

/// One place water collects: a connected void region with a floor it cannot leave, and
/// the level it fills to before it spills somewhere lower.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Basin {
    /// Void cells it can hold water in, ascending in `y`. At `spill_y` it overflows.
    pub cells: Vec<usize>,
    /// Lowest cell's `y`.
    pub floor_y: u32,
    /// The level it spills at: it holds cells with `y < spill_y`.
    pub spill_y: u32,
    /// Ground cells — void directly over a solid — whose runoff reaches this basin.
    pub catchment: usize,
    /// Of `catchment`, the cells the **sky** reaches (nothing solid anywhere above them in
    /// their column): the ground a shower falls on that drains here. Zero for a roofed
    /// bowl, which rain never reaches (FOUNDING-FAST-B's poured founding, [`crate::poured`]).
    pub sky_catchment: usize,
}

/// The water recipe the world was generated from, or the dry recipe's own numbers for a
/// world with none (`Ridge`, a hand-built fixture): where the pool-reading thresholds
/// ([`Water::lake_floor_band`], [`Water::pool_min_fill`], [`Water::min_pool_cells`]) live.
fn recipe_water(world: &World) -> Water {
    world.config().landform.water().copied().unwrap_or(Water::DRY)
}

/// The ring's **lake**: the lowest basin the sky reaches all of, and the water standing
/// in it. Derived geometry, like [`basins`] — read off the material and free arrays, so
/// it is true of any world at any time and nothing stores it.
///
/// A basin qualifies only when **every** one of its floor cells has open sky over it. A
/// gallery bowl cut below the lowest ground reaches the sky through its mouth and is the
/// ring's deepest basin, so it takes the catchment and hides every drop under rock; that
/// is what the deployed panel did (Wrysk, 2026-09-21). Its floor is roofed, so it is not
/// a lake.
#[derive(Clone, Debug, PartialEq)]
pub struct Pool {
    /// Its wet cells.
    pub cells: Vec<usize>,
    /// Its **open-water surface**: a wet cell with void, and no water, directly over it.
    pub surface_cells: Vec<usize>,
    /// The share of that surface the camera can read, square metres — and in cells, which
    /// is what a gate about *readability* wants: one cell is one cell at any voxel size.
    pub visible_m2: f64,
    pub visible_cells: usize,
    /// The level the surface stands at: one above the highest wet cell, or the floor of
    /// an empty lake.
    pub level_y: u32,
    /// The basin's floor.
    pub floor_y: u32,
    /// Water standing in it, cubic metres.
    pub volume_m3: f64,
    /// Whether it shows at least [`Water::min_pool_cells`] visible surface cells: enough
    /// to read as a water feature, which is what the host's tier-pool gate counts.
    pub legible: bool,
}

/// The ring's **lake**: the lowest pool, which is the one the outlet's datum is seated
/// on. Empty geometry when no basin has sky over the whole of its floor — a world with
/// nowhere for open water to be.
pub fn lake(world: &World) -> Pool {
    let visibility = crate::hollows::FloorVisibility::new(world);
    let all = pools_visible(world, &visibility);
    lake_from_pools_visible(world, &all, &visibility)
}

/// Measure standing bodies and their lake together on one immutable world.
pub fn lake_and_pools(world: &World) -> (Pool, Vec<Pool>) {
    let visibility = crate::hollows::FloorVisibility::new(world);
    let all = pools_visible(world, &visibility);
    let lake = lake_from_pools_visible(world, &all, &visibility);
    (lake, all)
}

/// Read the lake from pools already measured on this same, unchanged world.
/// Keeps the bodies' order, including the original floating-point reduction order.
pub fn lake_from_pools(world: &World, all: &[Pool]) -> Pool {
    let visibility = crate::hollows::FloorVisibility::new(world);
    lake_from_pools_visible(world, all, &visibility)
}

fn lake_from_pools_visible(world: &World, all: &[Pool], visibility: &crate::hollows::FloorVisibility) -> Pool {
    let Some(floor) = all.iter().map(|p| p.floor_y).min() else {
        return read_pool(world, Vec::new(), visibility);
    };
    let band = recipe_water(world).lake_floor_band;
    // **Every body at the cut, not one puddle of it.** A stepped beach holds its sheet in
    // several disconnected bodies once it has settled — thirty-six of them on `small`
    // seed 5, two of them the same size at the same floor — and taking the first by cell
    // index reported a third of the water that was actually there. The water had not gone
    // anywhere: the ring's pooled volume was unchanged. The lake is what the camera sees
    // down there, bar or no bar between its halves.
    let cells: Vec<usize> = all
        .iter()
        .filter(|p| p.floor_y <= floor + band)
        .flat_map(|p| p.cells.iter().copied())
        .collect();
    read_pool(world, cells, visibility)
}

/// Every body of **standing** water in the world that the sky can see, lowest floor
/// first. The lake is the first of them; the tiers' pools are the rest.
///
/// A pool is water **resting on the ground**: wet cells sitting on solid, and wet cells
/// sitting on those, taken as connected bodies. Two things fall out of that, and both had
/// to be learned the hard way on the terraced rings:
///
/// - A **falling** cell has void under it, so the cascade is not part of any pool. Count
///   it and `default`'s lake surface sits twenty voxels up its own waterfall.
/// - A terrace puddle and the lake are *hydraulically* one basin — the puddle drains into
///   the lake — so [`basins`] puts them in one bucket and calling that bucket "the lake"
///   makes every pool above it disappear. Standing water splits where the water does:
///   at the lip, where it stops resting and starts falling.
pub fn pools(world: &World) -> Vec<Pool> {
    let visibility = crate::hollows::FloorVisibility::new(world);
    pools_visible(world, &visibility)
}

fn pools_visible(world: &World, visibility: &crate::hollows::FloorVisibility) -> Vec<Pool> {
    let c = world.config();
    let plane = c.width as usize * c.depth as usize;
    let n = c.cells();
    let min_fill = recipe_water(world).pool_min_fill;
    let wet = |i: usize| world.free[i] >= min_fill && !world.material[i].is_solid();

    // Standing: resting on solid, or on standing water.
    let mut standing = vec![false; n];
    for i in 0..n {
        if wet(i) && (i < plane || world.material[i - plane].is_solid()) {
            standing[i] = true;
        }
    }
    for i in plane..n {
        if wet(i) && standing[i - plane] {
            standing[i] = true;
        }
    }

    let mut seen = vec![false; n];
    let mut out: Vec<Pool> = Vec::new();
    for start in 0..n {
        if !standing[start] || seen[start] {
            continue;
        }
        let mut body = vec![start];
        seen[start] = true;
        let mut k = 0;
        while k < body.len() {
            let i = body[k];
            k += 1;
            let (x, y, z) = c.coords(i);
            let around = [
                Some(c.index(i64::from(x) + 1, y, z)),
                Some(c.index(i64::from(x) - 1, y, z)),
                c.index_at(i64::from(x), y, i64::from(z) + 1),
                c.index_at(i64::from(x), y, i64::from(z) - 1),
                i.checked_sub(plane),
                (i + plane < n).then_some(i + plane),
            ];
            for j in around.into_iter().flatten() {
                if standing[j] && !seen[j] {
                    seen[j] = true;
                    body.push(j);
                }
            }
        }
        body.sort_unstable();
        let pool = read_pool(world, body, visibility);
        // A body with no open surface at all is under rock: drainage, not a pool.
        if !pool.surface_cells.is_empty() {
            out.push(pool);
        }
    }
    out.sort_by_key(|p| (p.floor_y, p.cells.first().copied().unwrap_or(0)));
    out
}

/// One body of standing water, read: its surface, what the camera makes of it, and how
/// much it holds.
fn read_pool(world: &World, cells: Vec<usize>, visibility: &crate::hollows::FloorVisibility) -> Pool {
    let c = world.config();
    let plane = c.width as usize * c.depth as usize;
    let volume_m3 = cells.iter().map(|&i| world.free[i]).sum::<f64>() * c.voxel_volume();

    // The **top of the water in each column**, which is what the camera reads: the
    // highest wet cell whose own roof is open. Not "the cell above is dry" — a pool with
    // a waterfall landing in it has water in the cell above every one of its own, and
    // that pool has a surface like any other. A cell under rock is not a surface at all.
    let mut top: std::collections::BTreeMap<usize, usize> = std::collections::BTreeMap::new();
    for &i in &cells {
        let col = i % plane;
        if top.get(&col).is_none_or(|&best| i > best) {
            top.insert(col, i);
        }
    }
    let mut surface_cells: Vec<usize> = top
        .into_values()
        .filter(|&i| {
            let up = i + plane;
            up >= c.cells() || !world.material[up].is_solid()
        })
        .collect();
    surface_cells.sort_unstable();
    let visible_cells = surface_cells
        .iter()
        .filter(|&&i| {
            let (x, y, z) = c.coords(i);
            visibility.visible(x, y, z)
        })
        .count();
    let floor_y = cells.iter().map(|&i| c.coords(i).1).min().unwrap_or(0);
    let level_y = cells
        .iter()
        .map(|&i| c.coords(i).1)
        .max()
        .map_or(floor_y, |y| y + 1);
    Pool {
        cells,
        surface_cells,
        visible_m2: visible_cells as f64 * c.cell_area(),
        visible_cells,
        level_y,
        floor_y,
        volume_m3,
        legible: visible_cells >= recipe_water(world).min_pool_cells as usize,
    }
}

/// How many of `pools` stand **above** `lake` and show enough of themselves to read: the
/// tier-pool half of the host's seed gate. Four surface cells is a quarter of a square
/// metre at 0.25 m — under that a pool is a glint, not a water feature.
pub fn tier_pools(pools: &[Pool], lake_level_y: u32) -> usize {
    pools
        .iter()
        .filter(|p| p.level_y > lake_level_y && p.legible)
        .count()
}

// The lake's floor band, the fill that counts as pool water (read at `free > 0` a trickle
// over a shelf welds the pool above a waterfall to the lake below it; 0.05 of a 0.25 m
// voxel is twelve millimetres, the depth at which there is something to see) and the
// visible cells a pool needs before the gate counts it are the recipe's `Water` fields
// (`lake_floor_band`, `pool_min_fill`, `min_pool_cells`); a body higher than the band is
// a tier's pool and is counted as one ([`tier_pools`]).

/// Whether the sky reaches **every** floor cell of this basin: nothing solid anywhere
/// above it in its own column. One roofed floor cell and the basin is a sump.
fn open_to_sky(world: &World, b: &Basin) -> bool {
    let c = world.config();
    let plane = c.width as usize * c.depth as usize;
    b.cells
        .iter()
        .filter(|&&i| c.coords(i).1 == b.floor_y)
        .all(|&i| {
            let mut up = i + plane;
            while up < c.cells() {
                if world.material[up].is_solid() {
                    return false;
                }
                up += plane;
            }
            true
        })
}

/// The founding sky of a closed world whose ground holds `ground_m3`:
/// [`crate::weather::Climate::founding_rh`] of
/// what the air holds at the temperature the world starts at (its clock's hour at
/// `tick`, no drift). The capacity is a share of the world's whole water, the sky
/// included, so this solves `s = RH · share · e^{0.07 ΔT} · (ground + s)`.
pub fn founding_sky_m3(c: &crate::Config, tick: u64, ground_m3: f64) -> f64 {
    let t0 = crate::weather::Weather::fresh(c, tick, None).temperature_c();
    // A sky that would hold most of the world is not a sky: cap the share at 0.9.
    let x = (c.climate.founding_rh * c.climate.capacity_m3(1.0, t0)).clamp(0.0, 0.9);
    ground_m3 * x / (1.0 - x)
}

/// What [`hydrate`] put where, in cubic metres.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Hydrated {
    /// Free water standing in the basins.
    pub pooled_m3: f64,
    /// Pore water wetted into the soil.
    pub pore_m3: f64,
    /// The aquifer store, the requested head plus whatever the geometry refused.
    pub aquifer_m3: f64,
    /// Water held aloft for the cycle.
    pub atmosphere_m3: f64,
    /// Basins found, and how many took water.
    pub basins: usize,
    pub basins_filled: usize,
    /// Of `aquifer_m3`, the part that is inventory the surface could not hold.
    pub spare_m3: f64,
    /// The lake: what went into it, how many cells it fills, and how much of its surface
    /// the camera can read.
    pub lake_m3: f64,
    /// What filled the declared raised lakes ([`crate::raised`]), in `pooled_m3`.
    pub raised_m3: f64,
    pub lake_cells: usize,
    pub lake_visible_m2: f64,
    /// The water table the pore rule was run against. Below the recipe's
    /// `aquifer_head_m` when the inventory could not pay for it.
    pub aquifer_head_m: f64,
}

impl Hydrated {
    /// Every store: the inventory for an open world; the ground poured plus the founding
    /// sky for a closed one, whose inventory is a ceiling.
    pub fn total_m3(&self) -> f64 {
        self.pooled_m3 + self.pore_m3 + self.aquifer_m3 + self.atmosphere_m3
    }
}

/// Charge a world with its recipe's water inventory.
///
/// `inventory_m = 0` does nothing whatever, which is what every `Ridge` world and every
/// fixture gets. [`crate::World::new`] calls it once the terrain is installed.
///
/// Everything it adds is **booked** — `Ledger::user_in` for the in-world stores,
/// `atmosphere_in` for the store aloft — so it is safe on a world that already holds
/// water: a store is raised *to* its target and never lowered, and the ledger explains
/// the difference. `World::new` clears that booking and records the result as the world's
/// initial stores instead, because for a fresh world the inventory **is** what it began
/// with.
pub fn hydrate(world: &mut World, w: &Water) -> Hydrated {
    let c = world.config().clone();
    let footprint = c.width as f64 * c.depth as f64 * c.cell_area();
    let total = w.inventory_m * footprint;
    if !(total > 0.0) {
        return Hydrated::default();
    }
    // The share aloft exists only where there is a sky to hold it: an **open**-budget
    // world has no atmosphere store at all (`Config::closed_water_budget`, and
    // `World::validate_loaded` refuses one that pretends otherwise), so its share stays in
    // the ground and the inventory still adds up.
    // Under the closed budget the sky itself is founded at a humidity (below), so this
    // share only sets how much of the inventory the ground may take.
    let kept_off = if c.closed_water_budget {
        total * w.atmosphere_fraction.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let available = total - kept_off;

    // **The lake first.** A ring with no water anybody can see is not a habitat, whatever
    // its ledger says, and the panel proved that the deepest basin is not the one to fill:
    // fill order was catchment share, and a roofed gallery bowl below the lowest ground
    // took it all (Wrysk, 2026-09-21). So the lowest basin the sky reaches all of is
    // filled first, to one flat head at the datum the outlet marks, and only then does the
    // rest of the inventory go where it used to.
    let list = basins(world);
    // No datum, no lake: a world whose generator never named an outlet — every hand-built
    // fixture — keeps the catchment-share fill it had, with its lowest basin an ordinary
    // basin like any other.
    //
    // A lake **joined to the aquifer** through a floor drain has no outlet: its generator
    // names the row it stands at instead, and the water table is raised to its surface,
    // so the lake is the table showing. Every open basin under that line floods with it —
    // a raised level spreads over more than the one hollow it was graded into.
    let connected = !world.lake_drain.is_empty();
    let level_y = world.lake_datum_y.or(world.outlet_cell.map(|(_, y, _)| y));
    // Graph maps name the principal basin by its drain, not by global altitude.
    // A perched bowl is neither attached to this drain nor filled to this head.
    let planned = matches!(c.landform, crate::Landform::Planned(_));
    let drain: rustc_hash::FxHashSet<usize> = if planned {
        world.lake_drain.iter().map(|&(x,y,z)| c.index(x as i64,y,z)).collect()
    } else { Default::default() };
    let lake_at = level_y.and_then(|_| list.iter().position(|b| open_to_sky(world, b)
        && (!planned || b.cells.iter().any(|i| drain.contains(i)))));
    let (mut lake_m3, lake_floor_y) = match (lake_at, level_y) {
        (Some(k), Some(level)) => (
            fill_to_level(world, &list[k], level, available),
            list[k].floor_y,
        ),
        _ => (0.0, 0),
    };
    let mut flooded: Vec<usize> = lake_at.into_iter().collect();
    if let (true, Some(level)) = (connected, level_y) {
        for (k, b) in list.iter().enumerate() {
            if flooded.contains(&k) || b.floor_y + 1 >= level || !open_to_sky(world, b)
                || (planned && !b.cells.iter().any(|i| drain.contains(i))) {
                continue;
            }
            lake_m3 += fill_to_level(world, b, level, (available - lake_m3).max(0.0));
            flooded.push(k);
        }
    }

    // **Raised lakes** (RAISED-LAKES, [`crate::raised`]): every lake its generator declares
    // above the table is filled to its level next, out of the same inventory, before the
    // table and the pore take theirs: visible water first, as the principal lake is. A world
    // that declares none is untouched.
    let raised_m3 = if world.config().raised_lakes.is_empty() {
        0.0
    } else {
        crate::raised::fill(world, (available - lake_m3).max(0.0))
    };
    let raised_cells: rustc_hash::FxHashSet<usize> = if raised_m3 > 0.0 || !world.config().raised_lakes.is_empty() {
        crate::raised::extents(world).into_iter().flatten().flat_map(|e| e.cells).collect()
    } else {
        Default::default()
    };

    // **The bed under the lake is saturated**, so the lake does not soak away into dry
    // soil the moment it is poured. Locally, under the lake's own columns — *not* by
    // raising the world's water table to the lake floor, which is what the plan's words
    // suggest and what the arithmetic refuses: a metre of head costs
    // `footprint x porosity` cubic metres over the **whole ring**, so a lake floor two
    // metres up would want more than the entire inventory and leave nothing for pore or
    // for any other pool (measured: `default` at 48 wide took every drop and came out
    // dry-locked). The lake's own bed is a few square metres and costs almost nothing.
    let after_lake = (available - lake_m3 - raised_m3).max(0.0);
    let bed = match lake_at {
        Some(k) if lake_m3 > 0.0 => seal_lake_bed(world, &list[k], after_lake),
        _ => 0.0,
    };

    // **The water table is raised to the lake floor**, because nothing else holds a lake
    // up. Saturating the bed is not enough on its own: soil between the table and the
    // lake drains downward whatever its own fill, so a lake standing five voxels over the
    // table empties into the aquifer through its own bed — measured on `default` seed 1,
    // where 2.33 m³ of visible lake was gone inside ten minutes and the pore stores never
    // moved.
    //
    // A metre of head costs `footprint x aquifer_porosity` over the **whole ring**, so
    // this is the expensive line in the budget and the reason the presets carry the
    // inventory they do. It is capped so it can never starve the pore and the other
    // pools: if the lake floor is out of reach, the recipe's own head stands and the lake
    // is reported as the shallow thing it will become.
    let table_ceiling = w.lake_table_share * (after_lake - bed);
    let lake_head_m = match (connected, level_y) {
        (true, Some(level)) => f64::from(level.saturating_sub(1)) * c.voxel_m,
        _ => f64::from(lake_floor_y) * c.voxel_m,
    };
    let want_head = if lake_m3 > 0.0 && c.aquifer_volume_for_head(lake_head_m) <= table_ceiling {
        w.aquifer_head_m.max(lake_head_m)
    } else {
        w.aquifer_head_m
    };
    let charged = c.aquifer_volume_for_head(want_head).min(after_lake - bed);
    let head_used = c.aquifer_head_m(charged);

    // **Pore, then the other pools.** Water wets the ground before it stands on it: soil
    // that has been rained on and has drained holds its field capacity, which is the
    // retention rule the solver itself uses, and soil under the water table is saturated.
    // Rock holds what the table, the rain and the spring leave in it ([`RockFounding`]):
    // the water a drier rock does not take is not poured anywhere else — a pool's share is
    // its geometry's, and under the closed budget a surplus is never created (below).
    let pore = wet_soil(world, head_used, after_lake - bed - charged);
    let others: Vec<Basin> = list
        .iter()
        .enumerate()
        .filter(|(k, _)| !flooded.contains(k))
        // A declared raised lake is already full; its basin takes no share.
        .filter(|(_, b)| raised_cells.is_empty() || !b.cells.iter().any(|i| raised_cells.contains(i)))
        .map(|(_, b)| b.clone())
        .collect();
    // Secondary graph bowls start dry and receive finite weather/runoff after founding.
    // Do not pour the unused principal inventory into unrelated bowls.
    let pooled = if planned { 0.0 } else {
        fill_basins(world, &others, after_lake - bed - charged - pore)
    };

    // **The surplus is not created** under the closed budget (WX1b): the inventory is a
    // ceiling, as it always was for a lake joined to the aquifer, and what the geometry
    // would not take is never poured. It used to go aloft, which founded `default`,
    // `small` and `wide` with 58–67 % of their water in a sky that holds 3 % (RH 15–22)
    // and forced downpours back to back. It must not go underground either: the
    // aquifer's head is what the lake stands on. An open-budget world has no sky and no
    // weather to answer to, so there it still sinks into the aquifer.
    let spare = if connected || c.closed_water_budget {
        0.0
    } else {
        (after_lake - bed - charged - pore - pooled).max(0.0)
    };
    let to_aquifer = spare;
    world.aquifer_m3 += charged + to_aquifer;
    // **A ring whose table cannot reach its lake** (WX1b). The terrariums raise the
    // water table to the lake, so the lake is the table showing and the drain carries
    // only the stream's return at a centimetre of head. A staged ring's lake stands 3–4 m
    // up, and a table there would cost more than the inventory holds (`default`: ~270 m³
    // against 265). So the table stays where the inventory put it, the stream keeps
    // 0.25 m of it (its floor), and the drain becomes seepage sized at the real head
    // difference: the lake leaks the stream's flow through its floor while the stream
    // brings it back up. The terrarium rule stands wherever the table does reach the lake.
    if connected && c.reentry_from_aquifer {
        let table_m = c.aquifer_head_m(world.aquifer_m3);
        if let Some(level) = level_y
            && table_m + 1e-9 < lake_head_m
        {
            let surface_m = f64::from(level) * c.voxel_m;
            world.config.reentry_floor_head_m = (table_m - w.ring_stream_floor_m).max(0.0);
            world.config.lake_drain_m2_per_s =
                c.reentry_m3_per_s / (surface_m - table_m).max(c.voxel_m);
        }
    }
    // **The founding sky holds RH 0.6 at the starting temperature** (WX1b), whatever the
    // recipe's `atmosphere_fraction` (which still sets how much of the inventory is kept
    // off the ground, so the ground a world founds with is unchanged). A store is raised
    // to its target and never lowered.
    let atmosphere = if c.closed_water_budget {
        (founding_sky_m3(&c, world.tick, world.view().stored_m3()) - world.atmosphere_m3).max(0.0)
    } else {
        0.0
    };
    world.atmosphere_m3 += atmosphere;
    world.ledger.user_in += lake_m3 + raised_m3 + bed + pore + pooled + charged + spare;
    world.ledger.atmosphere_in += atmosphere;
    world.ledger.user_atmosphere_in += atmosphere;
    world.rebuild_active_sets();
    let l = lake(world);
    Hydrated {
        pooled_m3: pooled + lake_m3 + raised_m3,
        pore_m3: pore + bed,
        aquifer_m3: charged + to_aquifer,
        atmosphere_m3: atmosphere,
        basins: list.len(),
        basins_filled: list
            .iter()
            .filter(|b| b.cells.iter().any(|&i| world.free[i] > 0.0))
            .count(),
        spare_m3: spare,
        lake_m3,
        raised_m3,
        lake_cells: l.cells.len(),
        lake_visible_m2: l.visible_m2,
        aquifer_head_m: c.aquifer_head_m(world.aquifer_m3),
    }
}

/// Saturate the porous ground directly under a lake, so the water it holds is not
/// immediately drawn down into dry soil. Returns the volume it took.
fn seal_lake_bed(world: &mut World, b: &Basin, budget: f64) -> f64 {
    let c = world.config().clone();
    let plane = c.width as usize * c.depth as usize;
    let unit = c.voxel_volume();
    let mut used = 0.0;
    let floor: Vec<usize> = b
        .cells
        .iter()
        .copied()
        .filter(|&i| c.coords(i).1 == b.floor_y)
        .collect();
    world.soil.ensure(&world.config, &world.material);
    for i in floor {
        let mut below = i;
        while below >= plane {
            below -= plane;
            let cap = world.config.materials.pore_capacity(world.material[below]);
            if cap <= 0.0 {
                continue;
            }
            let add = ((1.0 - world.view().pore(below)).max(0.0) * cap * unit).min(budget - used);
            if add <= 0.0 {
                return used;
            }
            used += world.add_pore_at(below, add);
        }
    }
    used
}

/// Fill one basin to a flat head at `level_y` — it holds the cells below that line — out
/// of `budget`. Returns the volume placed. Raised *to* the level, never lowered.
fn fill_to_level(world: &mut World, b: &Basin, level_y: u32, budget: f64) -> f64 {
    let vol = world.config().voxel_volume();
    let mut cells: Vec<usize> = b
        .cells
        .iter()
        .copied()
        // The sill now stands one row **above** the water it holds back, so the fill stops
        // two rows under it: `level_y` here is the outlet's own row and the datum the
        // generator filled to is `level_y - 1`. Taking the level off the outlet and
        // filling to it put the lake's surface in the sill's own floor, which is what
        // made every ripple a withdrawal.
        // The **sill's** row less one is the water's ceiling; the basin's own spill still
        // caps it as it always did. Shifting the spill too would take a row off every
        // basin that overflows before it reaches the sill.
        .filter(|&i| world.config().coords(i).1 < level_y.saturating_sub(1).min(b.spill_y))
        .collect();
    cells.sort_by_key(|&i| world.config().coords(i).1);
    let mut rest = budget;
    let mut placed = 0.0;
    let mut k = 0;
    while k < cells.len() && rest > 0.0 {
        let y = world.config().coords(cells[k]).1;
        let end = cells[k..]
            .iter()
            .position(|&i| world.config().coords(i).1 != y)
            .map_or(cells.len(), |n| k + n);
        let n = (end - k) as f64;
        let fill = (rest / (n * vol)).min(1.0);
        for &i in &cells[k..end] {
            let add = (fill - world.free[i]).max(0.0);
            world.free.set(i, world.free[i] + add);
            rest -= add * vol;
            placed += add * vol;
        }
        k = end;
    }
    placed
}

/// Every basin in the world, lowest floor first.
///
/// A basin's floor is a connected sheet of void cells with **no void directly under
/// any of them**: water there cannot get lower, whatever is beside it. The pool then
/// grows upward a level at a time while the void it would spread into still drains
/// nowhere but back into this basin; the first level that can reach lower ground is
/// the spill. A grotto's bowl is a basin like any other: its spill is its mouth.
pub fn basins(world: &World) -> Vec<Basin> {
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
    //
    // The growth runs on **sheets**, never on cells (TERRAIN-STACK-4-MEM, 2026-10-24): a
    // sheet is taken whole or not at all, so what lies over a level is the union of what
    // lies over each of its sheets, read once per sheet. Every floor that ties the world's
    // lowest grows through all the open air above it; walking and copying that air cell by
    // cell, once per tied floor, made a 512² map with 770 floors (hundreds of pits at the
    // lake's bottom row) build 22 M cells per floor and reach 54 GB. Cells are written out
    // once, at the end, each to one basin.
    //
    // The sheets directly over each sheet, in the order its cells first meet them.
    let mut over: Vec<Vec<u32>> = vec![Vec::new(); sheet_cells.len()];
    let mut seen = vec![false; sheet_cells.len()];
    for (sid, cells) in sheet_cells.iter().enumerate() {
        let Some(&first) = cells.first() else { continue };
        if first / plane + 1 >= h {
            continue;
        }
        let list = &mut over[sid];
        #[cfg(test)]
        basins_tests::record_growth_cells(cells.len());
        for &i in cells {
            let up = i + plane;
            if void(up) {
                let s = sheet_of[up];
                if !std::mem::replace(&mut seen[s as usize], true) {
                    list.push(s);
                }
            }
        }
        for &s in list.iter() {
            seen[s as usize] = false;
        }
    }
    // Each basin as its sheets, level by level, floor first.
    let mut grown: Vec<(Vec<u32>, u32, u32)> = Vec::with_capacity(floors.len());
    for &sid0 in &floors {
        let floor_y = sheet_low[sid0 as usize];
        let mut sheets = vec![sid0];
        let mut level = vec![sid0];
        let mut y = floor_y as usize;
        let spill_y = loop {
            if y + 1 >= h {
                break h as u32;
            }
            let mut above: Vec<u32> = Vec::new();
            for &s in &level {
                for &up in &over[s as usize] {
                    if !std::mem::replace(&mut seen[up as usize], true) {
                        above.push(up);
                    }
                }
            }
            for &s in &above {
                seen[s as usize] = false;
            }
            if above.is_empty() || above.iter().any(|&s| sheet_low[s as usize] < floor_y) {
                break (y + 1) as u32;
            }
            sheets.extend_from_slice(&above);
            level = above;
            y += 1;
        };
        grown.push((sheets, floor_y, spill_y));
    }
    // Lowest floor first (a floor sheet's first cell breaks ties). Two pools that overlap
    // are one pool as far as the water is concerned: each sheet goes to the first basin
    // that claims it, so no volume is counted twice.
    let mut order: Vec<usize> = (0..floors.len()).collect();
    order.sort_by_key(|&b| (grown[b].1, sheet_cells[floors[b] as usize][0]));
    let mut claimed = vec![false; sheet_cells.len()];
    let mut out: Vec<Basin> = Vec::with_capacity(floors.len());
    for b in order {
        let (sheets, floor_y, spill_y) = &grown[b];
        let cells: Vec<usize> = sheets
            .iter()
            .filter(|&&s| !std::mem::replace(&mut claimed[s as usize], true))
            .flat_map(|&s| {
                let cells = &sheet_cells[s as usize];
                #[cfg(test)]
                basins_tests::record_growth_cells(cells.len());
                cells.iter().copied()
            })
            .collect();
        if cells.is_empty() {
            continue;
        }
        out.push(Basin {
            cells,
            floor_y: *floor_y,
            spill_y: *spill_y,
            catchment: catchment[b].max(1),
            sky_catchment: sky_catchment[b],
        });
    }
    out
}

/// Share the pool budget between the basins by catchment, capped at what each one holds
/// below its spill, and write one flat head into each. Returns the volume placed.
fn fill_basins(world: &mut World, list: &[Basin], budget: f64) -> f64 {
    if !(budget > 0.0) || list.is_empty() {
        return 0.0;
    }
    let vol = world.config().voxel_volume();
    let cap: Vec<f64> = list.iter().map(|b| b.cells.len() as f64 * vol).collect();
    let mut share = vec![0.0f64; list.len()];
    let mut left = budget;
    // Water-filling: proportional to catchment, redistributing what a full basin refuses,
    // lowest basin first when the last drop has to go somewhere.
    for _ in 0..8 {
        let open: Vec<usize> = (0..list.len()).filter(|&i| share[i] < cap[i]).collect();
        let weight: f64 = open.iter().map(|&i| list[i].catchment as f64).sum();
        if left <= 1e-15 || open.is_empty() || weight <= 0.0 {
            break;
        }
        let mut used = 0.0;
        for &i in &open {
            let want = left * list[i].catchment as f64 / weight;
            let take = want.min(cap[i] - share[i]);
            share[i] += take;
            used += take;
        }
        left -= used;
        if used <= 1e-15 {
            break;
        }
    }
    let mut placed = 0.0;
    for (b, &want) in list.iter().zip(share.iter()) {
        if !(want > 0.0) {
            continue;
        }
        // One flat head: whole levels fill, and whatever is left spreads evenly over the
        // level it stops on rather than standing in a column at one end of the basin.
        let mut cells = b.cells.clone();
        cells.sort_by_key(|&i| world.config().coords(i).1);
        let mut rest = want;
        let mut k = 0;
        while k < cells.len() && rest > 0.0 {
            let y = world.config().coords(cells[k]).1;
            let end = cells[k..]
                .iter()
                .position(|&i| world.config().coords(i).1 != y)
                .map_or(cells.len(), |n| k + n);
            let n = (end - k) as f64;
            let fill = (rest / (n * vol)).min(1.0);
            for &i in &cells[k..end] {
                // Raised *to* the head, never lowered: a world that already holds water
                // keeps it, and only the difference is charged.
                let add = (fill - world.free[i]).max(0.0);
                world.free.set(i, world.free[i] + add);
                rest -= add * vol;
                placed += add * vol;
            }
            // A part-filled level is the head. What the subtraction leaves over it is
            // rounding, and pouring it onto the next level up would stand a film of
            // 1e-16 over a level that is not full.
            if fill < 1.0 {
                break;
            }
            k = end;
        }
    }
    placed
}

/// Wet the ground: the saturated zone under the water table first, then every porous
/// voxel above it to its founding fill. Returns the volume it took.
///
/// - **Under the table** the rows are raised into the soil buckets' saturated zone by rule
///   ([`crate::soil::Soil::raise_sat_row`], the water table's own step), out of this
///   budget: a layer straddling the table would otherwise average its saturated rows into
///   the rows above them, which then founded over field capacity and drained for hours.
/// - **Soil** above it to its material's **field capacity** ([`crate::Materials::field_capacity`],
///   the number the solver's drainage stops at): the state a soil that has been rained on
///   and has drained is already in.
/// - **Rock** above it to [`RockFounding::fill`] (or field capacity with
///   [`RockFounding::enabled`] off): wet by the table, the rain and the spring, dry
///   elsewhere.
///
/// When the inventory cannot pay for all of it the whole field above the table is scaled
/// down by one factor, so the ground comes out uniformly drier rather than half wet and
/// half bone dry in index order.
fn wet_soil(world: &mut World, head_m: f64, budget: f64) -> f64 {
    let c = world.config().clone();
    if !(budget > 0.0) {
        return 0.0;
    }
    world.soil.ensure(&world.config, &world.material);
    let mats = c.materials;
    let band = cubarium_rules::water::column::Table::new(head_m, c.voxel_m, c.height as usize).band as u32;
    let mut sat = 0.0;
    while world.soil.sat_rows < band {
        let (got, whole) = world.soil.raise_sat_row(&mats, budget - sat);
        sat += got;
        if !whole {
            return budget;
        }
    }
    let budget = budget - sat;
    let unit = c.voxel_volume();
    let plane = c.width as usize * c.depth as usize;
    let rf = c.rock_founding;
    // Per column, the sky surface (the first solid row from the top) and how far down the
    // porous ground runs unbroken from it: the rows rain soaks into.
    let mut surface: Vec<Option<(u32, u32)>> = vec![None; plane];
    if rf.enabled {
        for (col, s) in surface.iter_mut().enumerate() {
            let Some(top) = (0..c.height).rev().find(|&y| world.material[y as usize * plane + col].is_solid())
            else {
                continue;
            };
            let mut low = top;
            while low > 0 && mats.pore_capacity(world.material[(low - 1) as usize * plane + col]) > 0.0 {
                low -= 1;
            }
            if mats.pore_capacity(world.material[top as usize * plane + col]) > 0.0 {
                *s = Some((top, low));
            }
        }
    }
    let spring = world.spring_cell;
    let target = |world: &World, i: usize| -> f64 {
        let m = world.material[i];
        if mats.pore_capacity(m) <= 0.0 {
            return 0.0;
        }
        let (x, y, z) = c.coords(i);
        let top = f64::from(y + 1) * c.voxel_m;
        if top <= head_m {
            return 1.0;
        }
        let fc = mats.field_capacity(m);
        if m != crate::Material::Rock || !rf.enabled {
            return fc;
        }
        let h = (f64::from(y) + 0.5) * c.voxel_m - head_m;
        let depth = surface[i % plane]
            .filter(|&(t, low)| y <= t && y >= low)
            .map(|(t, _)| (f64::from(t - y) + 0.5) * c.voxel_m);
        let near = spring.map(|(sx, sy, sz)| {
            let d = (i64::from(x) - i64::from(sx)).rem_euclid(i64::from(c.width));
            let dx = d.min(i64::from(c.width) - d) as f64;
            let dy = f64::from(y) - f64::from(sy);
            // The shortest way in `z` on a torus; `z - sz` on a ring.
            let dz = c.wrap().dz(i64::from(sz), i64::from(z)) as f64;
            (dx * dx + dy * dy + dz * dz).sqrt() * c.voxel_m
        });
        rf.fill(fc, h, depth, near)
    };
    // Every cell's want, read before any is placed: the soil buckets share a layer between
    // rows, so a row placed first would change what the next one reads.
    let wants: Vec<(usize, f64)> = {
        let view = world.view();
        (0..c.cells())
            .filter_map(|i| {
                let want = (target(world, i) - view.pore(i)).max(0.0)
                    * mats.pore_capacity(world.material[i])
                    * unit;
                (want > 0.0).then_some((i, want))
            })
            .collect()
    };
    let demand: f64 = wants.iter().map(|w| w.1).sum();
    if demand <= 0.0 {
        return sat;
    }
    let scale = (budget / demand).min(1.0);
    let mut used = 0.0;
    for (i, want) in wants {
        used += world.add_pore_at(i, want * scale);
    }
    // A scaled-down field took the whole budget. The sum can come back a few 1e-15 short
    // of it, and that rounding is not water left over for a pond.
    sat + if scale < 1.0 { budget } else { used }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Config, Material, SETTLE_REST, SETTLE_WINDOW};

    /// A flat ring of rock `top` voxels deep, with air over it.
    fn flat(width: u32, depth: u32, top: u32) -> World {
        let config = Config {
            width,
            height: 12,
            depth,
            voxel_m: 0.25,
            ..Config::default()
        };
        let mut world = World::empty(config.clone());
        for z in 0..depth {
            for x in 0..width as i64 {
                for y in 1..=top {
                    std::sync::Arc::make_mut(&mut world.material)[config.index(x, y, z)] = Material::Soil;
                }
            }
        }
        world
    }

    fn dig(world: &mut World, xs: std::ops::Range<i64>, floor: u32) {
        let c = world.config().clone();
        for x in xs {
            for z in 0..c.depth {
                for y in floor..c.height {
                    if world.material[c.index(x, y, z)].is_solid() {
                        std::sync::Arc::make_mut(&mut world.material)[c.index(x, y, z)] = Material::Air;
                    }
                }
            }
        }
    }

    /// Two pits in a flat ring, one a voxel deeper than the other. The inventory is the
    /// whole of what the world has: pools, pore, aquifer and atmosphere sum to it, and
    /// each pit stands at one level.
    #[test]
    fn the_inventory_is_every_store_and_each_basin_holds_one_head() {
        let mut world = flat(24, 4, 6);
        dig(&mut world, 2..6, 3); // deep pit: floor at y = 3
        dig(&mut world, 14..18, 5); // shallow pit: floor at y = 5
        world.rebuild_active_sets();

        let list = basins(&world);
        assert_eq!(list.len(), 2, "two pits, two basins: {list:?}");
        assert_eq!(list[0].floor_y, 3, "the deeper pit is listed first");
        assert_eq!(list[1].floor_y, 5);
        assert_eq!(
            list[1].spill_y, 7,
            "the shallow pit spills over its rim into the deep one"
        );
        assert_eq!(
            list[0].spill_y,
            world.config().height,
            "the ring's lowest basin has no rim: only the inventory stops it"
        );

        // Enough to bring six rows of soil to field capacity — 0.34 m of the footprint
        // at 0.65 — and still pool.
        let w = Water {
            inventory_m: 0.5,
            atmosphere_fraction: 0.1,
            aquifer_head_m: 0.1,
            ..Water::DRY
        };
        let out = hydrate(&mut world, &w);
        let c = world.config().clone();
        let footprint = c.width as f64 * c.depth as f64 * c.cell_area();
        let total = w.inventory_m * footprint;
        assert!(
            (out.total_m3() - total).abs() <= 1e-9 * total,
            "the four stores are the inventory: {out:?} against {total}"
        );
        assert!(out.pooled_m3 > 0.0, "some of it is standing water");
        assert_eq!(out.basins_filled, 2, "both pits caught their own runoff");

        for i in 0..c.cells() {
            if world.free[i] > 0.0 {
                let (_, y, _) = c.coords(i);
                assert!(y < 7, "nothing stands above a rim at y = {y}");
            }
        }
        for b in &list {
            let mut levels: Vec<(u32, f64)> = b
                .cells
                .iter()
                .filter(|&&i| world.free[i] > 0.0)
                .map(|&i| (c.coords(i).1, world.free[i]))
                .collect();
            levels.sort_by_key(|&(y, _)| y);
            let top = levels.last().copied().expect("a filled basin").0;
            for &(y, f) in &levels {
                if y < top {
                    assert!((f - 1.0).abs() < 1e-9, "one flat head, not a staircase");
                }
            }
        }
    }

    /// Water wets the ground before it stands on it. An inventory too thin to bring the
    /// soil to field capacity has nothing left to pool, and says so rather than putting a
    /// pond on dry ground.
    #[test]
    fn a_thin_inventory_wets_the_ground_and_pools_nothing() {
        let mut world = flat(24, 4, 6);
        dig(&mut world, 2..6, 3);
        dig(&mut world, 14..18, 5);
        world.rebuild_active_sets();
        let out = hydrate(
            &mut world,
            &Water {
                inventory_m: 0.05,
                ..Water::DRY
            },
        );
        assert_eq!(out.pooled_m3, 0.0, "nothing to spare for a pond: {out:?}");
        assert!(out.pore_m3 > 0.0, "the ground took it: {out:?}");
        assert!(world.free.iter().all(|&f| f == 0.0));
        let total = 0.05 * 24.0 * 4.0 * world.config().cell_area();
        assert!((out.total_m3() - total).abs() <= 1e-9 * total, "{out:?}");
    }

    /// The roofed bowl of `hollows`' own fixture: `hydrate` finds it like any other
    /// basin, and the water is still in it after the solver has had its say.
    ///
    /// (Restored: this test and the settle one below were cut by an editing slip in
    /// `e260844` and are back with the behaviour they always asserted.)
    #[test]
    fn a_grotto_bowl_is_a_basin_and_keeps_what_hydrate_puts_in_it() {
        let config = Config {
            width: 12,
            height: 10,
            depth: 2,
            voxel_m: 0.25,
            ..Config::default()
        };
        let mut world = World::empty(config.clone());
        for z in 0..config.depth {
            for x in 0..config.width as i64 {
                for y in 1..=5 {
                    std::sync::Arc::make_mut(&mut world.material)[config.index(x, y, z)] = Material::Bedrock;
                }
            }
            // A bowl from x = 3 to 8, floor at y = 3, roofed at y = 7, mouth at x = 3.
            for x in 3..=8i64 {
                for y in 4..=6 {
                    std::sync::Arc::make_mut(&mut world.material)[config.index(x, y, z)] = Material::Air;
                }
            }
            for x in 4..=8i64 {
                std::sync::Arc::make_mut(&mut world.material)[config.index(x, 7, z)] = Material::Bedrock;
            }
        }
        world.rebuild_active_sets();

        let out = hydrate(
            &mut world,
            &Water {
                inventory_m: 0.05,
                ..Water::DRY
            },
        );
        assert!(out.pooled_m3 > 0.0, "the bowl took water: {out:?}");
        let roofed: Vec<usize> = (4..=8i64)
            .flat_map(|x| (0..config.depth).map(move |z| (x, z)))
            .map(|(x, z)| config.index(x, 4, z))
            .collect();
        assert!(
            roofed.iter().any(|&i| world.free[i] > 0.0),
            "the water went under the roof"
        );
        let settled = world.settle(300);
        let v = world.view();
        let held: f64 = (4..=8i64)
            .flat_map(|x| (0..config.depth).map(move |z| (x, z)))
            .map(|(x, z)| v.water_depth_m(x, 3, z))
            .sum();
        assert!(held > 0.0, "the bowl let the water out: {settled:?}");
    }

    /// Settling is measured. A world already at rest says so **before** the convergence
    /// window is even full; a world with a column of water standing over a pit finds its
    /// level and keeps the volume; a world with water aloft and no pool anywhere is
    /// stable *and* dry-locked, and one with a pool is not.
    #[test]
    fn settle_reports_rest_convergence_and_a_dry_lock() {
        let mut still = flat(8, 2, 4);
        still.rebuild_active_sets();
        let at_rest = still.settle(600);
        assert!(at_rest.converged, "a dry flat ring is already settled");
        assert!(
            at_rest.ticks < SETTLE_WINDOW,
            "rest is reported without stepping the whole window: {at_rest:?}"
        );
        assert!(at_rest.ticks <= SETTLE_REST + 1, "{at_rest:?}");

        let config = Config {
            width: 8,
            height: 10,
            depth: 2,
            voxel_m: 0.25,
            ..Config::default()
        };
        let mut world = World::empty(config.clone());
        for z in 0..config.depth {
            for x in 0..config.width as i64 {
                for y in 1..=4 {
                    std::sync::Arc::make_mut(&mut world.material)[config.index(x, y, z)] = Material::Bedrock;
                }
            }
            for x in 2..=4i64 {
                std::sync::Arc::make_mut(&mut world.material)[config.index(x, 4, z)] = Material::Air;
            }
        }
        world.rebuild_active_sets();
        let poured = 3.0 * config.voxel_volume();
        let taken = world.apply(crate::Command::AddWater {
            x: 3,
            y: 8,
            z: 0,
            volume_m3: poured,
        });
        assert!(taken > 0.0);
        let out = world.settle(600);
        assert!(out.converged && out.ticks < 600, "{out:?}");
        assert!(
            (out.pooled_m3 - taken).abs() <= 0.01 * taken,
            "the pit kept what fell into it: {out:?} against {taken}"
        );
        assert!(
            !out.dry_locked,
            "a world with a pool in it is not locked dry: {out:?}"
        );

        // Water aloft, nowhere for it to fall to that it can stay: stable and still not a
        // habitat. Rain is off, so the shower that starts delivers nothing.
        let mut dry = World::empty(Config {
            width: 8,
            height: 8,
            depth: 2,
            closed_water_budget: true,
            initial_atmosphere_m3: 1.0,
            ..Config::default()
        });
        dry.rebuild_active_sets();
        let locked = dry.settle(600);
        assert!(
            locked.converged && locked.dry_locked,
            "stable and dry is not a habitat: {locked:?}"
        );
    }

    /// A staged world runs the **closed** cycle its recipe asked for: the budget is on,
    /// the sky is founded at RH 0.6 at the starting temperature (WX1b) with no spare
    /// created beyond it, the snapshot survives the
    /// validator that refuses an open world holding water aloft, and the books balance
    /// after a minute of weather.
    #[test]
    fn a_staged_world_runs_the_closed_cycle_its_recipe_asked_for() {
        let recipe = crate::Recipe::DEFAULT;
        let mut world = World::new(Config {
            width: 24,
            height: 16,
            depth: 4,
            voxel_m: 0.25,
            seed: 1,
            landform: crate::Landform::Staged(recipe),
            ..Config::default()
        });
        let c = world.config().clone();
        assert!(c.closed_water_budget, "the recipe turned the cycle on");
        assert_eq!(c.rain_m_per_s, recipe.water.rain_m_per_s);
        assert_eq!(c.evaporation_m_per_s, recipe.water.evaporation_m_per_s);
        assert!(
            c.evaporation_m_per_s > 0.0 && c.evaporation_m_per_s < c.rain_m_per_s,
            "evaporation is on, and below the shower rate"
        );

        let footprint = c.width as f64 * c.depth as f64 * c.cell_area();
        // The sky: RH 0.6 at the temperature the world starts at, not the recipe's share
        // plus whatever the ground refused (which founded `default` at RH 15–22).
        assert!(
            (world.rh() - c.climate.founding_rh).abs() < 1e-9,
            "the founding sky stands at RH {}: {}",
            c.climate.founding_rh,
            world.rh()
        );
        // The ground takes what it did, and the inventory is a ceiling: the spare the
        // ground would not take is not created, aloft or in the aquifer.
        let total = recipe.water.inventory_m * footprint;
        let ground = world.view().stored_m3();
        assert!(
            ground <= total * (1.0 - recipe.water.atmosphere_fraction) + 1e-9,
            "the ground takes no more than its share: {ground} of {total}"
        );
        assert!(ground + world.atmosphere_m3 < total, "the spare was never poured");
        let mut again = World::empty(Config {
            landform: crate::Landform::Ridge,
            ..c.clone()
        });
        let out = hydrate(&mut again, &recipe.water);
        assert_eq!(out.spare_m3, 0.0, "nothing spare goes underground either");

        let bytes = world.save();
        World::load(&bytes).expect("a closed staged world is a valid snapshot");

        for _ in 0..60 {
            world.step();
        }
        let v = world.view();
        assert!(
            v.total_residual().abs() <= 1e-9 * v.total_water_m3().max(1.0),
            "residual {:e} after a minute of weather",
            v.total_residual()
        );
    }

    /// **Study, not a test.** What does the lake cost in grottos? The datum forbids any
    /// hollow floor under the waterline, so a deeper lake is a drier cave system. Sweep
    /// the depth on eight seeds of each preset and read both sides of the trade at once.
    #[test]
    #[ignore = "study: run by name"]
    fn the_lake_depth_sweep() {
        for p in crate::PRESETS {
            let want = p.recipe.water.min_lake_m2;
            for depth_m in [0.25, 0.375, 0.5, 0.625, 0.75] {
                let mut recipe = p.recipe;
                recipe.water.lake_depth_m = depth_m;
                let (mut pass, mut hollows, mut barren) = (0usize, 0usize, 0usize);
                let mut areas: Vec<f64> = Vec::new();
                for seed in 1..=8u64 {
                    let world = World::new(Config {
                        seed,
                        landform: crate::Landform::Staged(recipe),
                        ..p.config()
                    });
                    let l = lake(&world);
                    pass += usize::from(l.visible_m2 >= want);
                    areas.push(l.visible_m2);
                    let h = crate::hollows::find(&world).len();
                    hollows += h;
                    barren += usize::from(h == 0);
                }
                areas.sort_by(f64::total_cmp);
                let at = |bar: f64| areas.iter().filter(|&&a| a >= bar).count();
                println!(
                    "{:7} depth {depth_m:5.3} m ({:2} vx): visible {:?}; pass at 2/3/4.5/6 m² \
                     = {}/{}/{}/{}; {hollows} hollows, {barren} barren; (bar {want}: {pass})",
                    p.name,
                    (depth_m / p.voxel_m).round() as i32,
                    areas
                        .iter()
                        .map(|a| (a * 10.0).round() / 10.0)
                        .collect::<Vec<_>>(),
                    at(2.0),
                    at(3.0),
                    at(4.5),
                    at(6.0),
                );
            }
        }
    }

    /// **Study, not a test.** Is there a lake, can the camera see it, and does it stay?
    /// Eight seeds of each preset: hydrate and settle, read the lake, judge it against
    /// the recipe's own bar, then open the outlet and run ten simulated minutes with the
    /// cycle on to see whether the level holds.
    #[test]
    #[ignore = "study: run by name"]
    fn the_lake_on_eight_seeds_of_every_preset() {
        for p in crate::PRESETS {
            let want = p.recipe.water.min_lake_m2;
            let (mut passed, mut worst_drift, mut areas) = (0, 0i64, Vec::new());
            let mut carved = (0usize, 0usize, 0usize);
            for seed in 1..=8u64 {
                let mut world = World::new(Config { seed, ..p.config() });
                let settled = world.settle(600);
                let l = lake(&world);
                let datum = world.outlet_cell().map_or(0, |(_, y, _)| y);
                let ok = l.visible_m2 >= want;
                passed += usize::from(ok);
                areas.push(l.visible_m2);
                let (_, _, report) = crate::generate::staged_terrain(world.config(), &p.recipe);
                let h = crate::hollows::find(&world).len();
                carved.0 += report.carved.undercuts;
                carved.1 += report.carved.galleries;
                carved.2 += h;

                world.apply(crate::Command::SetOutlet { open: true });
                for _ in 0..12_000 {
                    world.step();
                }
                let after = lake(&world);
                let drift = i64::from(after.level_y) - i64::from(l.level_y);
                // Only the seeds the gate would keep. A rejected seed has no lake to
                // drift: `lake` picks whatever basin is lowest and open, and on a ring
                // with no pond that is a different basin ten minutes later.
                if ok {
                    worst_drift = worst_drift.max(drift.abs());
                }
                println!(
                    "  {} seed {seed}: floor {} datum {datum} level {} -> {} ({drift:+}), \
                     {:.2} m³ over {:.1} m², {:.1} m² visible {} (need {want:.1}); \
                     settle {} ticks {}",
                    p.name,
                    l.floor_y,
                    l.level_y,
                    after.level_y,
                    l.volume_m3,
                    l.surface_cells.len() as f64 * p.voxel_m * p.voxel_m,
                    l.visible_m2,
                    if ok { "PASS" } else { "fail" },
                    settled.ticks,
                    if settled.converged {
                        "converged"
                    } else {
                        "at the cap"
                    },
                );
            }
            areas.sort_by(f64::total_cmp);
            println!(
                "=== {}: depth {} m, bar {want} m²: {passed}/8 pass, visible {:.1}..{:.1} m², \
                 worst level drift {worst_drift} voxel(s) in ten minutes (passing seeds); \
                 over 8 seeds \
                 {} undercuts / {} galleries carved, {} habitable hollows",
                p.name,
                p.recipe.water.lake_depth_m,
                areas.first().copied().unwrap_or(0.0),
                areas.last().copied().unwrap_or(0.0),
                carved.0,
                carved.1,
                carved.2,
            );
        }
    }

    /// A ring with an **open-sky pit** and a **roofed sump lower than it** — the shape
    /// the deployed panel had, where every drop of pooled water ended up under rock
    /// (Wrysk, 2026-09-21). Ground to `y = 5`; the pit is open from `y = 4`; the cavity
    /// at `y = 2` is roofed and reaches the sky only through a shaft beside it.
    fn pit_and_sump() -> World {
        let c = Config {
            width: 16,
            height: 12,
            depth: 2,
            voxel_m: 0.25,
            ..Config::default()
        };
        let mut w = World::empty(c.clone());
        for z in 0..c.depth {
            for x in 0..c.width as i64 {
                for y in 1..=5 {
                    std::sync::Arc::make_mut(&mut w.material)[c.index(x, y, z)] = if y == 1 {
                        Material::Bedrock
                    } else {
                        Material::Soil
                    };
                }
            }
            // The pit: open sky over it, floor cells at y = 4, spilling at y = 6.
            for x in 3..=7i64 {
                for y in 4..=5 {
                    std::sync::Arc::make_mut(&mut w.material)[c.index(x, y, z)] = Material::Air;
                }
            }
            // The sump: two cells at y = 2 under rock, with a shaft at x = 12.
            for x in 11..=12i64 {
                std::sync::Arc::make_mut(&mut w.material)[c.index(x, 2, z)] = Material::Air;
            }
            for y in 3..=5 {
                std::sync::Arc::make_mut(&mut w.material)[c.index(12, y, z)] = Material::Air;
            }
        }
        w.rebuild_active_sets();
        // The datum package L places: the pit's rim. The sill stands one row over the
        // water it holds back, so a lake filling rows 4 and 5 seats it at 7.
        w.set_outlet_cell(Some((3, 7, 0)));
        w
    }

    /// The lake is filled **first**, and a sump does not get to be the ring's water
    /// feature just because it is deeper.
    #[test]
    fn the_lake_is_filled_first() {
        let mut w = pit_and_sump();
        let c = w.config().clone();
        let out = hydrate(
            &mut w,
            &Water {
                inventory_m: 0.06,
                atmosphere_fraction: 0.0,
                aquifer_head_m: 0.0,
                lake_depth_m: 0.5,
                ..Water::DRY
            },
        );
        assert!(out.lake_m3 > 0.0, "the pit took water: {out:?}");
        // Ten columns of pit, and `lake_cells` counts the cells holding **pool** water:
        // the lower row, brim full. The upper row takes what is left of the inventory,
        // which is a film — every cell of it is wet (asserted below) and none of it is a
        // pond ([`POOL_MIN_FILL`]).
        assert_eq!(
            out.lake_cells, 10,
            "five columns, two deep, one row of pool"
        );

        for z in 0..c.depth {
            for x in 3..=7i64 {
                for y in 4..=5 {
                    assert!(
                        w.free[c.index(x, y, z)] > 0.0,
                        "the pit stands full at ({x}, {y}, {z})"
                    );
                }
            }
            for x in 11..=12i64 {
                assert_eq!(
                    w.free[c.index(x, 2, z)],
                    0.0,
                    "the sump is dry while the lake is being filled"
                );
            }
        }
        let total = 0.06 * 16.0 * 2.0 * c.cell_area();
        assert!((out.total_m3() - total).abs() <= 1e-9 * total, "{out:?}");
    }

    /// Only open water counts, and only what the camera can read of it.
    #[test]
    fn lake_reports_only_open_water() {
        let mut w = pit_and_sump();
        let c = w.config().clone();
        hydrate(
            &mut w,
            &Water {
                inventory_m: 0.2,
                atmosphere_fraction: 0.0,
                aquifer_head_m: 0.0,
                lake_depth_m: 0.5,
                ..Water::DRY
            },
        );
        let l = lake(&w);
        assert_eq!(l.floor_y, 4, "the lowest basin with sky over its floor");
        for &i in &l.surface_cells {
            let (x, y, z) = c.coords(i);
            assert!(
                (3..=7).contains(&x),
                "a surface cell of the pit, not of the sump: ({x}, {y}, {z})"
            );
            assert!(
                !w.material[i + c.width as usize * c.depth as usize].is_solid(),
                "an open-water surface has void over it"
            );
        }
        let readable = l
            .surface_cells
            .iter()
            .filter(|&&i| {
                let (x, y, z) = c.coords(i);
                crate::hollows::floor_is_visible(&w, i64::from(x), y, z)
            })
            .count();
        assert!(
            (l.visible_m2 - readable as f64 * c.cell_area()).abs() < 1e-12,
            "visible_m2 counts exactly the cells the camera reads"
        );
        assert!(l.visible_m2 > 0.0, "the pit is in shot: {l:?}");
    }

    /// The lake **keeps** its level. Soil under it drains, showers fall on it, and an
    /// hour later it is still a lake.
    #[test]
    fn the_lake_survives_ten_minutes() {
        let mut w = pit_and_sump();
        let c = w.config().clone();
        // The sill's row; the water stands one under it.
        let level_y = w.outlet_cell().expect("the datum").1 - 1;
        hydrate(
            &mut w,
            &Water {
                inventory_m: 0.5,
                atmosphere_fraction: 0.06,
                aquifer_head_m: 1.0,
                closed_cycle: true,
                rain_m_per_s: 3.5e-5,
                evaporation_m_per_s: 3.0e-5,
                lake_depth_m: 0.5,
                min_lake_m2: 0.0,
                reentry_m3_per_s: 0.0,
                min_tier_pools: 0,
                reentry_from_aquifer: false,
                lake_drain_m2_per_s: 0.0,
                ..Water::DRY
            },
        );
        let before = lake(&w).level_y;
        for _ in 0..12_000 {
            w.step();
        }
        let after = lake(&w);
        assert!(
            after.level_y.abs_diff(level_y) <= 1,
            "the lake stands within a voxel of its datum after ten minutes: \
             {} against {level_y} (it began at {before})",
            after.level_y
        );
        assert!(after.visible_m2 > 0.0, "and it is still visible: {after:?}");
        let v = w.view();
        assert!(v.total_residual().abs() <= 1e-9 * v.total_water_m3().max(1.0));
        let _ = c;
    }

    /// A rock pool on a shelf with a notch over a one-voxel drop into a lower basin that
    /// holds the outlet on its rim: the smallest thing that is a cascade. The spring sits
    /// on the upper pool's floor, where package T1 will put it.
    fn two_bowls(reentry: f64) -> World {
        let c = Config {
            width: 16,
            height: 14,
            depth: 2,
            voxel_m: 0.25,
            rain_m_per_s: 3.5e-5,
            evaporation_m_per_s: 0.0,
            closed_water_budget: true,
            initial_atmosphere_m3: 2.0,
            // No rain: no hazards, and a sky of 2 m³ (almost all the world's water) at RH
            // ~0.9, well clear of the forced limit and well above the stream's floor at
            // RH 0.5.
            climate: {
                let mut c = crate::weather::Climate::tropical_jungle();
                c.capacity_share = 1.2;
                for m in [&mut c.drizzle, &mut c.shower, &mut c.downpour] {
                    m.lambda_max_per_h = 0.0;
                }
                c
            },
            reentry_m3_per_s: reentry,
            ..Config::default()
        };
        let mut w = World::empty(c.clone());
        for z in 0..c.depth {
            for x in 0..c.width as i64 {
                // The lower ground, to y = 3; the shelf behind it, to y = 7.
                let top = if x >= 8 { 7 } else { 3 };
                for y in 1..=top {
                    std::sync::Arc::make_mut(&mut w.material)[c.index(x, y, z)] = Material::Rock;
                }
            }
            // The upper pool: a rock bowl on the shelf, x 10..13, floor at y = 8, with a
            // notch in its front rim at x = 10 one voxel below the rest.
            for x in 10..=13i64 {
                std::sync::Arc::make_mut(&mut w.material)[c.index(x, 8, z)] = Material::Rock;
            }
            for x in 11..=13i64 {
                std::sync::Arc::make_mut(&mut w.material)[c.index(x, 9, z)] = Material::Rock;
                std::sync::Arc::make_mut(&mut w.material)[c.index(x, 10, z)] = Material::Rock;
            }
            for x in 11..=12i64 {
                for y in 9..=10 {
                    std::sync::Arc::make_mut(&mut w.material)[c.index(x, y, z)] = Material::Air;
                }
            }
            // The notch: x = 10 tops out at y = 9, a voxel under the rim at 10.
            std::sync::Arc::make_mut(&mut w.material)[c.index(10, 9, z)] = Material::Rock;
            // The lower basin: a real bowl, x 2..5, floor at y = 1, rimmed at y = 3 by the
            // ground either side of it, so the lake has somewhere to be and a top to it.
            for x in 2..=5i64 {
                for y in 2..=3 {
                    std::sync::Arc::make_mut(&mut w.material)[c.index(x, y, z)] = Material::Air;
                }
            }
        }
        w.rebuild_active_sets();
        w.set_spring_cell(Some((12, 9, 0)));
        // The datum: the sill stands one row over the water it holds back, so the lower
        // basin fills row 2 and spills from 4.
        w.set_outlet_cell(Some((2, 4, 0)));
        w
    }

    /// The stream runs: the upper pool stands at its notch, the fall column under it is
    /// wet on **every** tick, and the world's stored water stops changing even though the
    /// water in it never stops moving.
    #[test]
    fn a_stream_reaches_steady_state() {
        let mut w = two_bowls(0.0015);
        let c = w.config().clone();
        hydrate(
            &mut w,
            &Water {
                inventory_m: 0.04,
                atmosphere_fraction: 0.5,
                closed_cycle: true,
                rain_m_per_s: 3.5e-5,
                evaporation_m_per_s: 0.0,
                ..Water::DRY
            },
        );
        let settled = w.settle(600);
        assert!(
            !settled.dry_locked,
            "a running stream is not a drought: {settled:?}"
        );
        // The outlet is the stream's way home — the host opens it after seeding, and
        // without it the ring is a bath filling, not a river running.
        w.apply(crate::Command::SetOutlet { open: true });
        // Opening it is a transient of its own: the outlet's 0.05 m³/s is far more than
        // the stream's, so the lower pool draws down to the outlet's own lip before the
        // two rates can balance. Wait that out, then measure.
        for _ in 0..8000 {
            w.step();
        }

        // The fall: the void under the notch's outer lip, where the overflow drops.
        let fall = c.index(10, 10, 0);
        let mut wet = 0;
        let mut stored: Vec<f64> = Vec::new();
        for _ in 0..200 {
            w.step();
            if w.free[fall] > 0.0 {
                wet += 1;
            }
            stored.push(w.view().stored_m3());
        }
        assert_eq!(
            wet,
            200,
            "the fall column ran dry on {} of 200 ticks",
            200 - wet
        );

        let found = pools(&w);
        let upper = found
            .iter()
            .find(|p| p.floor_y >= 9)
            .unwrap_or_else(|| panic!("the upper pool holds water: {found:?}"));
        assert!(
            upper.level_y >= 10,
            "the upper pool stands at its notch: {upper:?}"
        );

        // The brief's test: stored water within one per cent across the last hundred ticks.
        let last = &stored[stored.len() - 100..];
        let (a, b) = (last[0], last[last.len() - 1]);
        assert!(
            (b - a).abs() <= 0.01 * a.max(1e-9),
            "flow-through is a steady state: stored {a:.4} then {b:.4} over the last 100 ticks"
        );
        assert!(w.view().total_residual().abs() < 1e-9);
    }

    /// `pools` is the open water, tier by tier: the upper pool counts and the lake does
    /// not count as a tier above itself.
    #[test]
    fn pools_reports_only_open_water_above_the_lake() {
        // No stream: this is a question about reading water, not about moving it. And a
        // thin inventory, so the lake stays in its own bowl instead of drowning the shelf
        // the upper pool sits on.
        let mut w = two_bowls(0.0);
        hydrate(
            &mut w,
            &Water {
                inventory_m: 0.04,
                atmosphere_fraction: 0.2,
                closed_cycle: true,
                ..Water::DRY
            },
        );
        w.settle(600);
        // Fill the upper bowl by hand. A thin inventory puts its water in the lake, which
        // is right — this test is about *reading* pools, not about who gets filled, and a
        // hand-poured pool is the same geometry a tier's own spring will make.
        let c = w.config().clone();
        for x in 11..=12i64 {
            for z in 0..c.depth {
                w.apply(crate::Command::AddWater {
                    x,
                    y: 9,
                    z,
                    volume_m3: c.voxel_volume(),
                });
            }
        }
        for _ in 0..40 {
            w.step();
        }
        let list = pools(&w);
        let lake = lake(&w);
        assert!(
            list.iter().any(|p| p.floor_y == lake.floor_y),
            "the lake is one of the pools: {lake:?} in {list:?}"
        );
        assert_eq!(
            tier_pools(&list, lake.level_y),
            1,
            "one pool stands above the lake: {list:?}"
        );
        for p in &list {
            for &i in &p.surface_cells {
                let plane = w.config().width as usize * w.config().depth as usize;
                assert!(
                    i + plane >= w.config().cells() || !w.material[i + plane].is_solid(),
                    "every surface cell is open water"
                );
            }
        }
    }

    /// **Study, not a test.** The cascade on every preset: settle, open the outlet, then
    /// ten simulated minutes. Per pool in the chain — where it stands against its notch —
    /// plus the fall columns' wet ticks, the store's range, the showers fired, and the
    /// grottos the tiers left.
    #[test]
    #[ignore = "study: run by name"]
    fn the_cascade_on_every_preset() {
        for p in crate::PRESETS {
            let mut world = World::new(Config {
                seed: 1,
                ..p.config()
            });
            let settled = world.settle(600);
            world.apply(crate::Command::SetOutlet { open: true });
            let lake = lake(&world);
            let list = pools(&world);
            println!(
                "=== {} seed 1: settle {} ticks {}, lake floor {} level {} ({:.1} m² visible), \
                 {} pool(s), {} above the lake; {} hollows; stream {:.1e} m³/s",
                p.name,
                settled.ticks,
                if settled.converged {
                    "converged"
                } else {
                    "at the cap"
                },
                lake.floor_y,
                lake.level_y,
                lake.visible_m2,
                list.len(),
                tier_pools(&list, lake.level_y),
                crate::hollows::find(&world).len(),
                p.recipe.water.reentry_m3_per_s,
            );
            for pool in &list {
                println!(
                    "    pool floor {:2} level {:2}: {:.3} m³ over {} cell(s), {:.1} m² visible",
                    pool.floor_y,
                    pool.level_y,
                    pool.volume_m3,
                    pool.surface_cells.len(),
                    pool.visible_m2,
                );
            }

            // The falls: void cells directly under each pool's own surface row that are
            // not part of any pool — where the overflow is on its way down.
            let c = world.config().clone();
            let plane = c.width as usize * c.depth as usize;
            let in_a_pool: std::collections::BTreeSet<usize> =
                list.iter().flat_map(|p| p.cells.iter().copied()).collect();
            let falls: Vec<usize> = (0..c.cells())
                .filter(|&i| {
                    i >= plane
                        && !world.material[i].is_solid()
                        && !in_a_pool.contains(&i)
                        && world.free[i] > 0.0
                })
                .collect();
            let showers0 = world.view().ledger.rain_events;
            let (mut lo, mut hi) = (world.atmosphere_m3(), world.atmosphere_m3());
            let mut wet = vec![0u32; falls.len()];
            for _ in 0..12_000 {
                world.step();
                lo = lo.min(world.atmosphere_m3());
                hi = hi.max(world.atmosphere_m3());
                for (n, &i) in wet.iter_mut().zip(&falls) {
                    if world.free[i] > 0.0 {
                        *n += 1;
                    }
                }
            }
            let always = wet.iter().filter(|&&n| n == 12_000).count();
            println!(
                "    {} falling cell(s) at the start, {always} wet on every one of 12 000 \
                 ticks; store {lo:.2}..{hi:.2} m³ ({:+.1} %); {} shower(s)",
                falls.len(),
                100.0 * (hi - lo) / lo.max(1e-9),
                world.view().ledger.rain_events - showers0,
            );
        }
    }

    /// **Study, not a test.** The smallest stream that reads: sweep `reentry_m3_per_s` on
    /// the two-bowl fixture and report, per rate, how many of 200 ticks the fall column
    /// holds water and what the sky store did. The rate that keeps it wet on every tick is
    /// the one the presets want, scaled by voxel volume.
    #[test]
    #[ignore = "study: run by name"]
    fn the_smallest_stream_that_reads() {
        let vol = 0.25f64.powi(3);
        for rate in [1e-5, 3e-5, 1e-4, 3e-4, 5e-4, 1e-3, 1.5e-3, 3e-3] {
            let mut w = two_bowls(rate);
            let c = w.config().clone();
            hydrate(
                &mut w,
                &Water {
                    inventory_m: 0.3,
                    atmosphere_fraction: 0.5,
                    closed_cycle: true,
                    ..Water::DRY
                },
            );
            w.settle(600);
            w.apply(crate::Command::SetOutlet { open: true });
            let fall = c.index(10, 10, 0);
            let sky0 = w.atmosphere_m3();
            let (mut wet, mut min_fill) = (0, f64::INFINITY);
            for _ in 0..200 {
                w.step();
                if w.free[fall] > 0.0 {
                    wet += 1;
                    min_fill = min_fill.min(w.free[fall]);
                }
            }
            println!(
                "rate {rate:8.1e} m³/s ({:6.4} of a voxel per tick): fall wet {wet}/200, \
                 thinnest fill {:.2e}, sky {sky0:.3} -> {:.3} ({:+.1} %)",
                rate * crate::DT / vol,
                if min_fill.is_finite() { min_fill } else { 0.0 },
                w.atmosphere_m3(),
                100.0 * (w.atmosphere_m3() - sky0) / sky0.max(1e-9),
            );
        }
    }

    /// **The lake is the water at the cut, not one puddle of it.** A stepped beach holds
    /// its sheet in several bodies once it has settled — measured on `small` seed 5,
    /// thirty-six of them, two the same size at the same floor — and picking one by cell
    /// index reported a third of the water that was there.
    #[test]
    fn the_lake_is_every_body_at_its_own_floor() {
        let c = Config {
            width: 16,
            height: 10,
            depth: 2,
            voxel_m: 0.25,
            ..Config::default()
        };
        let mut w = World::empty(c.clone());
        for z in 0..c.depth {
            for x in 0..c.width as i64 {
                for y in 1..=3 {
                    std::sync::Arc::make_mut(&mut w.material)[c.index(x, y, z)] = Material::Rock;
                }
            }
            // Two bowls at the same floor with a bar of rock between them.
            for x in [2i64, 3, 4, 7, 8, 9] {
                std::sync::Arc::make_mut(&mut w.material)[c.index(x, 3, z)] = Material::Air;
            }
        }
        w.rebuild_active_sets();
        for x in [2i64, 3, 4, 7, 8, 9] {
            for z in 0..c.depth {
                w.apply(crate::Command::AddWater {
                    x,
                    y: 3,
                    z,
                    volume_m3: c.voxel_volume(),
                });
            }
        }
        let list = pools(&w);
        assert!(
            list.len() >= 2,
            "the bar really does split the water in two: {list:?}"
        );
        let l = lake(&w);
        assert_eq!(
            l.surface_cells.len(),
            12,
            "the lake is both halves — six columns, two deep: {l:?}"
        );
        assert_eq!(l.floor_y, 3);
        assert!(
            (l.volume_m3 - 12.0 * c.voxel_volume()).abs() < 1e-9,
            "and all of the water in them: {l:?}"
        );
    }

    /// **Study, not a test.** The lake out of `hydrate` and after the gate's own settle,
    /// on eight seeds of the two presets that matter, with the ring walk beside it.
    #[test]
    #[ignore = "study: run by name"]
    fn the_lake_before_and_after_settle() {
        for name in ["small", "default", "wide"] {
            let p = crate::Preset::find(name).unwrap();
            let bar = p.recipe.water.min_lake_m2;
            for seed in 1..=8u64 {
                let w = World::new(Config { seed, ..p.config() });
                let before = lake(&w);
                let mut probe = w.clone();
                probe.settle(40);
                let after = lake(&probe);
                println!(
                    "{name} seed {seed}: {:.1} -> {:.1} m² (bar {bar}), {:.3} -> {:.3} m³, \
                     {} pool(s) above; walk {}",
                    before.visible_m2,
                    after.visible_m2,
                    before.volume_m3,
                    after.volume_m3,
                    tier_pools(&pools(&probe), after.level_y),
                    if crate::walk::around_the_ring(&w, 0.5) {
                        "ok"
                    } else {
                        "FAILS"
                    },
                );
            }
        }
    }

    /// **The panel's lake drained through its own outlet.** Seed 14400042426867678818 on
    /// `small` went 1.07 m³ to 0.37 in 4340 ticks, its ledger blaming `outlet_out` 0.78
    /// against 0.026 of stream (Fable, 2026-09-22). The outlet was seated *in* the lake's
    /// own top row, so the exchange put a sliver into it every tick and `outlet` — which
    /// runs last in the tick — took it. The cell reads empty afterwards every time, which
    /// is why it looked like nothing was happening there.
    ///
    /// A spillway is the row **above** the water, dry until there is surplus to carry.
    #[test]
    #[ignore = "study: run by name (two 4000-tick worlds)"]
    fn the_lake_does_not_drain_through_its_own_outlet() {
        let p = crate::Preset::find("small").unwrap();
        let mut w = World::new(Config {
            seed: 14400042426867678818,
            ..p.config()
        });
        let outlet = w.outlet_cell().expect("a staged world seats its outlet");
        let held = lake(&w);
        // The property that matters, and the one the old seating broke: the sill is dry.
        // (Not "every cell of the lake is below it" — `lake` unions the bodies at the cut
        // and a neighbouring puddle may stand a voxel higher without touching the sill.)
        let oi = w.config().index(i64::from(outlet.0), outlet.1, outlet.2);
        assert_eq!(
            w.free[oi], 0.0,
            "the spill is dry at creation: outlet {outlet:?}, lake {held:?}"
        );

        w.apply(crate::Command::SetOutlet { open: true });
        for _ in 0..4000 {
            w.step();
        }
        let after = lake(&w);
        let v = w.view();
        assert!(
            after.volume_m3 >= 0.95 * held.volume_m3,
            "the lake keeps what it was given: {:.3} of {:.3} m³ after 4000 ticks",
            after.volume_m3,
            held.volume_m3
        );
        let _ = &v;

        // And the sharpest form of "a sill above the free surface receives nothing": with
        // the stream off there is no disturbance to reach it, and it takes **nothing at
        // all** while the lake keeps what it was given.
        //
        // Not `outlet_out ≈ reentry_in`: the sill also carries the terrace pools and the
        // cascade settling, which were never the lake's water. Over 4000 ticks that is
        // 0.18 m³ against 0.024 m³ of stream while the lake itself holds — the export is
        // throughflow, not drawdown, and the lake is the thing the contract is about.
        let mut still = World::new(Config {
            seed: 14400042426867678818,
            ..p.config()
        });
        still.config.reentry_m3_per_s = 0.0;
        let held = lake(&still).volume_m3;
        still.apply(crate::Command::SetOutlet { open: true });
        for _ in 0..4000 {
            still.step();
        }
        assert_eq!(
            still.view().ledger.outlet_out,
            0.0,
            "a dry sill exports nothing"
        );
        // Within 2 % of what it was given less what the sky lifted off it — the contract's
        // "evaporation aside", spelled out rather than absorbed into the tolerance.
        let lifted = still.view().ledger.evaporation_out;
        let now = lake(&still).volume_m3;
        assert!(
            (now - (held - lifted)).abs() <= 0.02 * held,
            "and the lake holds within 2 % of {held:.3} less {lifted:.3} evaporated: {now:.3} m³"
        );
    }

    /// **Instrumentation for T6.** Fifty ticks of the panel's world with
    /// `CUBARIUM_OUTLET_TRACE=1`, so `water::outlet` says what was in its cell and what
    /// stood around it each time it took anything.
    #[test]
    #[ignore = "study: run by name"]
    fn trace_the_outlet() {
        let p = crate::Preset::find("small").unwrap();
        let mut w = World::new(Config {
            seed: 14400042426867678818,
            ..p.config()
        });
        let c = w.config().clone();
        let (ox, oy, oz) = w.outlet_cell().unwrap();
        let sill = c.index(i64::from(ox), oy, oz);
        let below = sill - c.width as usize * c.depth as usize;
        println!(
            "sill ({ox},{oy},{oz}) floor at {:.3} m; cell below is {:?} with free {:.4}; \
             lake top wet row {}",
            f64::from(oy) * c.voxel_m,
            w.material[below],
            w.free[below],
            lake(&w)
                .cells
                .iter()
                .map(|&i| c.coords(i).1)
                .max()
                .unwrap_or(0),
        );
        w.apply(crate::Command::SetOutlet { open: true });
        for _ in 0..50 {
            w.step();
        }
        println!(
            "outlet_out after 50 ticks: {:.5}",
            w.view().ledger.outlet_out
        );
    }

    /// **T6 step 1.** Where does the lake's water actually go? Four arms on the panel's
    /// world, 2000 ticks each, reporting the lake body's own volume against every sink.
    #[test]
    #[ignore = "study: run by name"]
    fn where_the_lake_body_loses_water() {
        let p = crate::Preset::find("small").unwrap();
        for (name, stream, seep, outlet_open) in [
            ("everything on", true, true, true),
            ("stream off", false, true, true),
            ("stream+seep off", false, false, true),
            ("outlet shut", true, true, false),
        ] {
            let mut w = World::new(Config {
                seed: 14400042426867678818,
                ..p.config()
            });
            if !stream {
                w.config.reentry_m3_per_s = 0.0;
            }
            if !seep {
                w.config.spring_k_m2_per_s = 0.0;
            }
            if outlet_open {
                w.apply(crate::Command::SetOutlet { open: true });
            }
            let l0 = lake(&w);
            let (pool0, pore0, aq0) = (w.pooled_m3(), w.pore_m3(), w.aquifer_m3);
            for _ in 0..2000 {
                w.step();
            }
            let l1 = lake(&w);
            let v = w.view();
            println!(
                "{name:16}: lake {:.3} -> {:.3} ({:3.0} %) | pooled {:+.3} pore {:+.3} \
                 aquifer {:+.3} | outlet_out {:.3} reentry {:.3} evap {:.3}",
                l0.volume_m3,
                l1.volume_m3,
                100.0 * l1.volume_m3 / l0.volume_m3.max(1e-9),
                w.pooled_m3() - pool0,
                w.pore_m3() - pore0,
                w.aquifer_m3 - aq0,
                v.ledger.outlet_out,
                v.ledger.reentry_in,
                v.ledger.evaporation_out,
            );
        }
    }

    /// **T6 step 2.** Is there a standing mound at the cascade's landing end? The lake's
    /// free-surface height in metres, by distance along the ring from the sill.
    #[test]
    #[ignore = "study: run by name"]
    fn the_lake_surface_near_the_sill_and_far_from_it() {
        let p = crate::Preset::find("small").unwrap();
        let mut w = World::new(Config {
            seed: 14400042426867678818,
            ..p.config()
        });
        let c = w.config().clone();
        let (ox, _, _) = w.outlet_cell().unwrap();
        let spring = w.spring_cell().unwrap();
        w.apply(crate::Command::SetOutlet { open: true });
        for _ in 0..600 {
            w.step();
        }
        // Surface height of the lake body per column, bucketed by wrapped distance from
        // the sill's column.
        let l = lake(&w);
        let mut by_dist: std::collections::BTreeMap<u32, (f64, f64, usize)> = Default::default();
        for &i in &l.cells {
            let (x, y, _) = c.coords(i);
            let dx = x.abs_diff(ox).min(c.width - x.abs_diff(ox));
            let top = (f64::from(y) + w.free[i]) * c.voxel_m;
            let e = by_dist.entry(dx / 8).or_insert((f64::MAX, 0.0, 0));
            e.0 = e.0.min(top);
            e.1 = e.1.max(top);
            e.2 += 1;
        }
        println!(
            "sill column {ox}; spring {spring:?}; lake {:.3} m³ over {} cells",
            l.volume_m3,
            l.cells.len()
        );
        for (bucket, (lo, hi, n)) in by_dist {
            println!(
                "  {:3}-{:3} voxels from the sill: surface {lo:.3}..{hi:.3} m, {n} cells",
                bucket * 8,
                bucket * 8 + 7
            );
        }
    }

    /// A dry recipe leaves the world exactly as it was.
    #[test]
    fn no_inventory_is_no_water() {
        let mut world = flat(8, 4, 4);
        let out = hydrate(&mut world, &Water::DRY);
        assert_eq!(out, Hydrated::default());
        assert!(world.free.iter().all(|&f| f == 0.0));
    }

    /// WX1b: a ring whose water table cannot reach its lake. The table stays where the
    /// inventory put it, the stream keeps 0.25 m of it, and the drain is seepage at the
    /// real head difference — so with the stream running the lake and the aquifer both
    /// hold.
    #[test]
    fn a_ring_lake_over_a_low_table_holds_with_the_stream_running() {
        let c = Config {
            width: 16,
            height: 12,
            depth: 2,
            voxel_m: 0.25,
            closed_water_budget: true,
            rain_m_per_s: 3.5e-5,
            evaporation_m_per_s: 0.0,
            reentry_m3_per_s: 2.0e-4,
            reentry_from_aquifer: true,
            lake_drain_m2_per_s: 0.1,
            climate: {
                let mut c = crate::weather::Climate::tropical_jungle();
                for m in [&mut c.drizzle, &mut c.shower, &mut c.downpour] {
                    m.lambda_max_per_h = 0.0;
                }
                c
            },
            ..Config::default()
        };
        let mut w = World::empty(c.clone());
        // Rock to y = 5; the lake a bowl in it, x 2..=5, floor at y = 3 (water in rows
        // 4 and 5), with the outlet on its rim a row over the water.
        for z in 0..c.depth {
            for x in 0..c.width as i64 {
                for y in 1..=5 {
                    std::sync::Arc::make_mut(&mut w.material)[c.index(x, y, z)] = Material::Rock;
                }
            }
            for x in 2..=5i64 {
                for y in 4..=5 {
                    std::sync::Arc::make_mut(&mut w.material)[c.index(x, y, z)] = Material::Air;
                }
            }
        }
        w.rebuild_active_sets();
        w.set_outlet_cell(Some((6, 6, 0)));
        w.lake_drain = (2..=5u32).flat_map(|x| (0..2u32).map(move |z| (x, 4, z))).collect();
        w.set_spring_cell(Some((3, 4, 0)));
        hydrate(
            &mut w,
            &Water {
                inventory_m: 0.3,
                aquifer_head_m: 0.3,
                closed_cycle: true,
                ring_stream_floor_m: 0.25,
                ..Water::DRY
            },
        );
        let table = w.config().aquifer_head_m(w.aquifer_m3);
        assert!(table < 1.25, "the table is under the lake: {table}");
        assert!((w.config().reentry_floor_head_m - (table - 0.25).max(0.0)).abs() < 1e-9);
        let k = w.config().lake_drain_m2_per_s;
        assert!((k - 2.0e-4 / (1.5 - table)).abs() < 1e-12, "seepage sized: {k}");

        let (lake0, aq0) = (lake(&w).volume_m3, w.aquifer_m3);
        assert!(lake0 > 0.1, "{lake0}");
        for _ in 0..400 {
            w.step();
            assert!(w.weather().stream_m3_s() > 0.0, "the stream runs");
        }
        let (lake1, aq1) = (lake(&w).volume_m3, w.aquifer_m3);
        assert!((lake1 / lake0 - 1.0).abs() < 0.03, "the lake holds: {lake0} -> {lake1}");
        assert!((aq1 / aq0 - 1.0).abs() < 0.03, "the aquifer holds: {aq0} -> {aq1}");
        let v = w.view();
        assert!(v.total_residual().abs() <= 1e-9 * v.total_water_m3().max(1.0));
    }

    // ---------------------------------------------------------------- ROCK-FOUNDING
    // Independent tests (test-author pass, 2026-10-19). Expectations come from the rule as
    // the brief and `RockFounding`'s doc state it, worked by hand on explicit knobs; no
    // tuned default is read except the materials' own field capacities.

    /// The rule's knobs for the unit cases: residual 0.2, fringe 0.5 m, rain 0.5 m,
    /// spring 1.5 m.
    fn rf(fringe_m: f64, rain_depth_m: f64, spring_reach_m: f64) -> RockFounding {
        RockFounding { enabled: true, residual_fill: 0.2, fringe_m, rain_depth_m, spring_reach_m }
    }

    /// Each source on its own, against hand-worked values (fc = 0.5, residual = 0.2).
    #[test]
    fn rock_fill_is_each_source_on_its_own() {
        let r = rf(0.5, 0.5, 1.5);
        let fc = 0.5;
        let e1 = (-1.0f64).exp();
        // Far from every source: the residual (the fringe term e^-200 is below 1e-12).
        assert!((r.fill(fc, 100.0, None, None) - 0.2).abs() < 1e-12);
        assert!((r.fill(fc, 100.0, Some(5.0), Some(100.0)) - 0.2).abs() < 1e-12);
        // At the table the fringe is saturated, and below it too (h clamped at 0).
        assert!((r.fill(fc, 0.0, None, None) - 1.0).abs() < 1e-12);
        assert!((r.fill(fc, -0.3, None, None) - 1.0).abs() < 1e-12);
        // One e-folding up: residual + (1 - residual)/e.
        assert!((r.fill(fc, 0.5, None, None) - (0.2 + 0.8 * e1)).abs() < 1e-12);
        // Inside the rain depth: field capacity; just past it: back to the residual.
        assert!((r.fill(fc, 100.0, Some(0.49), None) - fc).abs() < 1e-12);
        assert!((r.fill(fc, 100.0, Some(0.51), None) - 0.2).abs() < 1e-12);
        // At the spring: field capacity; one reach away: residual + (fc - residual)/e.
        assert!((r.fill(fc, 100.0, None, Some(0.0)) - fc).abs() < 1e-12);
        assert!((r.fill(fc, 100.0, None, Some(1.5)) - (0.2 + 0.3 * e1)).abs() < 1e-12);
    }

    /// A source with zero reach is off, not an infinitely steep one that still fires at
    /// its own origin.
    #[test]
    fn rock_fill_zero_reach_turns_a_source_off() {
        let fc = 0.5;
        assert!((rf(0.0, 0.5, 1.5).fill(fc, 0.0, None, None) - 0.2).abs() < 1e-12, "no fringe");
        assert!((rf(0.5, 0.0, 1.5).fill(fc, 100.0, Some(0.125), None) - 0.2).abs() < 1e-12, "no rain");
        assert!((rf(0.5, 0.5, 0.0).fill(fc, 100.0, None, Some(0.0)) - 0.2).abs() < 1e-12, "no spring");
    }

    /// The highest term wins whatever order the terms are tried in, and nothing passes
    /// saturation.
    #[test]
    fn rock_fill_is_the_max_of_its_terms_capped_at_saturation() {
        let r = rf(0.5, 0.5, 1.5);
        let fc = 0.5;
        // h = 0.5 ln 4 puts the fringe at exactly 0.2 + 0.8/4 = 0.4; a spring one reach
        // away gives 0.2 + 0.3/e ≈ 0.31. The fringe wins over the later spring term.
        let h = 0.5 * 4.0f64.ln();
        assert!((r.fill(fc, h, None, Some(1.5)) - 0.4).abs() < 1e-12);
        // A saturated fringe beats rain at field capacity and a near spring.
        assert!((r.fill(fc, 0.0, Some(0.1), Some(0.0)) - 1.0).abs() < 1e-12);
        // Rain at fc beats a fringe of 0.4 and a far spring.
        assert!((r.fill(fc, h, Some(0.1), Some(50.0)) - fc).abs() < 1e-12);
        // Never over saturation, even with an out-of-range residual or field capacity.
        let wet = RockFounding { residual_fill: 1.4, ..r };
        assert!(wet.fill(fc, 100.0, None, None) <= 1.0);
        assert!(r.fill(1.3, 100.0, Some(0.1), Some(0.0)) <= 1.0);
    }

    /// Bounded sweep: drier with height above the table and with distance from the spring,
    /// always finite and between the residual and saturation.
    #[test]
    fn rock_fill_is_monotone_in_height_and_spring_distance() {
        let r = rf(0.5, 0.5, 1.5);
        let fc = 0.5;
        for &depth in &[None, Some(0.1), Some(2.0)] {
            for &spring in &[None, Some(0.0), Some(0.7), Some(3.0)] {
                let mut last = f64::INFINITY;
                for k in 0..=80 {
                    let f = r.fill(fc, f64::from(k) * 0.05, depth, spring);
                    assert!(f.is_finite() && (0.2..=1.0).contains(&f), "{f}");
                    assert!(f <= last + 1e-15, "wetter higher up at h = {}", f64::from(k) * 0.05);
                    last = f;
                }
            }
            for &h in &[0.0, 0.3, 5.0] {
                let mut last = f64::INFINITY;
                for k in 0..=80 {
                    let f = r.fill(fc, h, depth, Some(f64::from(k) * 0.05));
                    assert!(f.is_finite() && (0.2..=1.0).contains(&f), "{f}");
                    assert!(f <= last + 1e-15, "wetter farther from the spring at d = {}", f64::from(k) * 0.05);
                    last = f;
                }
            }
        }
    }

    /// The staged fixture (24 × 14 × 2 at 0.25 m, closed budget, layers 1, 1, 2, 4, …):
    /// - x 0..=1: soil, rows 1..=10;
    /// - x 2..=5: open rock, rows 1..=10, sky over row 10;
    /// - x 6..=23: roofed rock, rows 1..=10, an air gallery at row 11 under a bedrock roof
    ///   at row 12; the spring in the gallery at (18, 11, 0).
    ///
    /// A 0.6 m table puts rows 0 and 1 under it (centres 0.125 and 0.375 m; row 2's is
    /// 0.625 m).
    fn cliffs(rock: RockFounding) -> (World, Hydrated) {
        let config = Config {
            width: 24,
            height: 14,
            depth: 2,
            voxel_m: 0.25,
            closed_water_budget: true,
            soil_layer_first_rows: 1,
            soil_layer_growth: 2.0,
            soil_layer_max: 6,
            rock_founding: rock,
            ..Config::default()
        };
        let mut world = World::empty(config.clone());
        for z in 0..config.depth {
            for x in 0..config.width as i64 {
                let m = if x < 2 { Material::Soil } else { Material::Rock };
                for y in 1..=10 {
                    std::sync::Arc::make_mut(&mut world.material)[config.index(x, y, z)] = m;
                }
                if x >= 6 {
                    std::sync::Arc::make_mut(&mut world.material)[config.index(x, 12, z)] = Material::Bedrock;
                }
            }
        }
        world.rebuild_active_sets();
        world.set_spring_cell(Some((18, 11, 0)));
        let out = hydrate(&mut world, &Water { inventory_m: 0.6, aquifer_head_m: 0.6, ..Water::DRY });
        (world, out)
    }

    /// Residual 0.15, fringe 0.1 m, rain 0.3 m, spring 0.25 m: every source is short, so
    /// the fixture's cells each sit near exactly one of them.
    const CLIFF_RF: RockFounding = RockFounding {
        enabled: true,
        residual_fill: 0.15,
        fringe_m: 0.1,
        rain_depth_m: 0.3,
        spring_reach_m: 0.25,
    };

    #[test]
    fn founding_raises_the_saturated_zone_and_wets_rock_by_its_sources() {
        let (world, out) = cliffs(CLIFF_RF);
        let c = world.config().clone();
        let fc_rock = c.materials.field_capacity(Material::Rock);
        let fc_soil = c.materials.field_capacity(Material::Soil);
        assert!(fc_rock > 0.35, "the fixture needs rock fc well over the 0.15 residual");
        assert!((out.aquifer_head_m - 0.6).abs() < 1e-9, "the inventory paid the head: {out:?}");
        assert_eq!(world.soil.sat_rows, 2, "rows 0 and 1 lie under a 0.6 m table");
        let v = world.view();
        let pore = |x: i64, y: u32, z: u32| v.pore(c.index(x, y, z));
        // Soil: saturated under the table, at field capacity in every row above it —
        // including row 2, whose layer used to straddle the table (rows 1–2).
        for x in 0..2 {
            for z in 0..2 {
                assert!((pore(x, 1, z) - 1.0).abs() < 1e-12);
                for y in 2..=10 {
                    assert!((pore(x, y, z) - fc_soil).abs() < 1e-9, "soil ({x},{y},{z}) {}", pore(x, y, z));
                }
            }
        }
        // Open rock: the top row is inside the rain's 0.3 m (centre 0.125 m down); the one
        // under it (0.375 m) is not, and is far from the table and the spring.
        for x in 2..6 {
            assert!((pore(x, 10, 0) - fc_rock).abs() < 1e-9, "rained-on top row at x {x}");
            assert!((pore(x, 9, 0) - 0.15).abs() < 1e-3, "dry second row at x {x}: {}", pore(x, 9, 0));
        }
        // Roofed rock far from the spring (x 8: 2.5 m round the ring): the residual.
        assert!((pore(8, 10, 0) - 0.15).abs() < 1e-3, "roofed rock {}", pore(8, 10, 0));
        assert!((pore(8, 9, 1) - 0.15).abs() < 1e-3);
        // Roofed rock right under the spring, 0.25 m (one reach) from it.
        let near = 0.15 + (fc_rock - 0.15) * (-1.0f64).exp();
        assert!((pore(18, 10, 0) - near).abs() < 1e-6, "{} vs {near}", pore(18, 10, 0));
        // A deep layer (rows 3..=6 of a far roofed column) holds the mean of its rows'
        // targets: the fringe at h = 0.275, 0.525, 0.775, 1.025 m.
        let mean = [0.275f64, 0.525, 0.775, 1.025]
            .iter()
            .map(|h| 0.15 + 0.85 * (-h / 0.1).exp())
            .sum::<f64>()
            / 4.0;
        for y in 3..=6 {
            assert!((pore(8, y, 0) - mean).abs() < 1e-6, "row {y}: {} vs {mean}", pore(8, y, 0));
        }
    }

    #[test]
    fn founding_switched_off_puts_rock_at_field_capacity() {
        let (world, _) = cliffs(RockFounding { enabled: false, ..CLIFF_RF });
        let c = world.config().clone();
        let fc_rock = c.materials.field_capacity(Material::Rock);
        let v = world.view();
        for x in 2..24 {
            for z in 0..2 {
                for y in 2..=10 {
                    let p = v.pore(c.index(x, y, z));
                    assert!((p - fc_rock).abs() < 1e-9, "rock ({x},{y},{z}) at {p}, not fc {fc_rock}");
                }
            }
        }
    }

    /// The founding is booked to the drop: the ledger explains every store at tick 0, and
    /// the closed cycle keeps it so.
    #[test]
    fn rock_founding_conserves_water_from_tick_zero() {
        let (mut world, out) = cliffs(CLIFF_RF);
        let v = world.view();
        let total = v.total_water_m3();
        assert!(
            (total - out.total_m3()).abs() <= 1e-12 * total,
            "what hydrate reports is what the world holds: {total} vs {out:?}"
        );
        assert!(v.total_residual().abs() <= 1e-12 * total, "residual {:e} at tick 0", v.total_residual());
        for _ in 0..120 {
            world.step();
        }
        let v = world.view();
        assert!(
            v.total_residual().abs() <= 1e-9 * v.total_water_m3(),
            "residual {:e} after 120 ticks",
            v.total_residual()
        );
    }

    /// A lake held at its outlet's level, and a rock cliff that founds drier with the
    /// switch on: the water dry rock does not take appears nowhere else — not in the lake,
    /// not in the aquifer, not standing anywhere — under the closed budget.
    #[test]
    fn drier_rock_puts_its_unused_water_nowhere_else() {
        let found = |enabled: bool| {
            let config = Config {
                width: 16,
                height: 12,
                depth: 2,
                voxel_m: 0.25,
                closed_water_budget: true,
                rock_founding: RockFounding { enabled, ..CLIFF_RF },
                ..Config::default()
            };
            let mut w = World::empty(config.clone());
            for z in 0..config.depth {
                for x in 0..config.width as i64 {
                    let top = if x >= 8 { 10 } else { 7 };
                    for y in 1..=top {
                        std::sync::Arc::make_mut(&mut w.material)[config.index(x, y, z)] = Material::Rock;
                    }
                }
                for x in 2..=5i64 {
                    for y in 6..=7 {
                        std::sync::Arc::make_mut(&mut w.material)[config.index(x, y, z)] = Material::Air;
                    }
                }
            }
            w.rebuild_active_sets();
            w.set_outlet_cell(Some((6, 8, 0)));
            let out = hydrate(
                &mut w,
                &Water { inventory_m: 1.0, aquifer_head_m: 0.3, lake_table_share: 0.0, ..Water::DRY },
            );
            let unit = config.voxel_volume();
            let standing: f64 = (0..config.cells())
                .filter(|&i| !w.material[i].is_solid())
                .map(|i| w.free[i] * unit)
                .sum();
            (out, w.view().stored_m3(), w.aquifer_m3, standing)
        };
        let (on, stored_on, aq_on, standing_on) = found(true);
        let (off, stored_off, aq_off, standing_off) = found(false);
        assert!(on.lake_m3 > 0.0, "the fixture has its lake: {on:?}");
        assert!(on.pore_m3 < off.pore_m3, "drier rock holds less: {on:?} vs {off:?}");
        assert_eq!(on.spare_m3, 0.0);
        assert!((on.lake_m3 - off.lake_m3).abs() < 1e-12, "the lake is its level's");
        assert!((on.pooled_m3 - off.pooled_m3).abs() < 1e-12, "no extra pool: {on:?} vs {off:?}");
        assert!((aq_on - aq_off).abs() < 1e-12, "no extra aquifer: {aq_on} vs {aq_off}");
        assert!((standing_on - standing_off).abs() < 1e-12, "no extra standing water");
        assert!(
            ((stored_off - stored_on) - (off.pore_m3 - on.pore_m3)).abs() < 1e-12,
            "the ground differs by the pore difference alone"
        );
    }
}

#[cfg(test)]
mod exact_geometry_tests {
    use super::*;
    use crate::{Config, Material, Topology};
    use std::sync::Arc;

    fn rock(topology: Topology) -> World {
        let mut world = World::empty(Config {
            width: 8, height: 8, depth: 4, topology,
            landform: crate::recipe::Landform::Staged(crate::recipe::Recipe {
                water: Water { lake_floor_band: 1, pool_min_fill: 0.25, min_pool_cells: 1, ..Water::DRY },
                ..crate::recipe::Recipe::default()
            }),
            ..Config::default()
        });
        Arc::make_mut(&mut world.material).fill(Material::Rock);
        for z in 0..4 {
            for x in 0..8 {
                carve(&mut world, x, z, 6, 8);
            }
        }
        world
    }

    fn carve(world: &mut World, x: i64, z: u32, bottom: u32, top: u32) {
        let c = world.config().clone();
        for y in bottom..top {
            Arc::make_mut(&mut world.material)[c.index(x, y, z)] = Material::Air;
        }
    }

    fn wet(world: &mut World, x: i64, y: u32, z: u32) -> usize {
        let i = world.config().index(x, y, z);
        world.free.set(i, 0.5);
        i
    }

    #[test]
    fn two_floors_keep_their_cells_and_spills() {
        let mut world = rock(Topology::Torus);
        carve(&mut world, 2, 1, 2, 6);
        carve(&mut world, 5, 1, 4, 6);
        let c = world.config().clone();
        let list = basins(&world);
        assert_eq!(list.len(), 2);
        assert_eq!((list[0].floor_y, list[0].spill_y), (2, 8));
        assert_eq!((list[1].floor_y, list[1].spill_y), (4, 6));
        assert_eq!(list[1].cells, vec![c.index(5, 4, 1), c.index(5, 5, 1)]);
        assert_eq!(list[0].cells.len(), 4 + 2 * 8 * 4);
        let lo = wet(&mut world, 2, 2, 1);
        let hi = wet(&mut world, 5, 4, 1);
        let pools = pools(&world);
        assert_eq!(pools.iter().map(|p| p.cells.clone()).collect::<Vec<_>>(), vec![vec![lo], vec![hi]]);
        assert_eq!(pools[0].volume_m3, 0.5 * c.voxel_volume());
        assert_eq!(lake_from_pools(&world, &pools), lake(&world));
    }

    #[test]
    fn roofed_bowl_is_a_basin_without_an_open_pool() {
        let mut world = rock(Topology::Torus);
        carve(&mut world, 2, 1, 2, 4);
        wet(&mut world, 2, 2, 1);
        wet(&mut world, 2, 3, 1);
        let list = basins(&world);
        assert_eq!((list[0].floor_y, list[0].spill_y, list[0].cells.len()), (2, 4, 2));
        assert!(!open_to_sky(&world, &list[0]));
        assert!(pools(&world).is_empty());
        assert!(lake(&world).cells.is_empty());
    }

    #[test]
    fn a_basin_and_pool_join_across_both_torus_seams() {
        let mut world = rock(Topology::Torus);
        let mut expected = Vec::new();
        for z in [0, 3] {
            for x in [0, 7] {
                carve(&mut world, x, z, 2, 6);
                expected.push(wet(&mut world, x, 2, z));
            }
        }
        expected.sort_unstable();
        let list = basins(&world);
        assert_eq!(list.len(), 1);
        assert_eq!((list[0].floor_y, list[0].spill_y, list[0].cells.len()), (2, 8, 16 + 64));
        let pools = pools(&world);
        assert_eq!(pools.len(), 1);
        assert_eq!(pools[0].cells, expected);
        assert_eq!(pools[0].surface_cells, expected);
    }

    #[test]
    fn stepped_beach_collects_every_body_at_the_cut_in_pool_order() {
        let mut world = rock(Topology::Torus);
        let band = recipe_water(&world).lake_floor_band;
        let mut expected = Vec::new();
        for (x, floor) in [(1, 2), (3, 2), (5, 2 + band)] {
            carve(&mut world, x, 1, floor, 6);
            expected.push(wet(&mut world, x, floor, 1));
        }
        carve(&mut world, 7, 1, 3 + band, 6);
        wet(&mut world, 7, 3 + band, 1);
        let list = pools(&world);
        assert_eq!(list.len(), 4);
        let lake = lake_from_pools(&world, &list);
        assert_eq!(lake.cells, expected);
        assert_eq!(lake.visible_cells, 3);
        assert_eq!(lake.volume_m3, 1.5 * world.config().voxel_volume());
    }

    #[test]
    fn visibility_recurrence_matches_each_nearer_column_at_every_height() {
        for topology in [Topology::Ring, Topology::Torus] {
            let mut world = rock(topology);
            for z in 0..4 {
                for x in 0..8 {
                    let top = 1 + (x as u32 * 3 + z * 5) % 7;
                    carve(&mut world, x, z, top, 8);
                }
            }
            let visibility = crate::hollows::FloorVisibility::new(&world);
            for z in 0..4 {
                for x in 0..8 {
                    for y in 0..8 {
                        assert_eq!(visibility.visible(x, y, z), crate::hollows::floor_is_visible(&world, i64::from(x), y, z), "{topology:?} ({x},{y},{z})");
                    }
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "hydrate_basins_tests.rs"]
mod basins_tests;

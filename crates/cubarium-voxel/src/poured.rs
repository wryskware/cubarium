//! **The founding's water, poured** (FOUNDING-FAST-B; Wrysk, 2026-10-23: "waay too much
//! time spent on water physics. that seems wholely unnecesary").
//!
//! The startup pre-roll used to step the water through an opening shower, its drain, the
//! lake's rest and a stream watch, a few thousand full world ticks, and remember the
//! deepest water every support face stood under on the way. [`pour`] builds the same two
//! things from the geometry instead, on a world [`crate::hydrate`] has already charged:
//!
//! - **The opening shower, poured.** Every perched basin on rock the sky reaches
//!   ([`crate::Basin::sky_catchment`]) is topped up by the rain its sky catchment would
//!   catch in the shower's guaranteed minimum ([`opening_rain_depth_m`]), never past its
//!   spill. The water comes out of the atmosphere store and is booked as rain, so the
//!   ledger's residual is what it was. A roofed bowl gets nothing (rain never reaches it);
//!   the lake keeps the head `hydrate` gave it, and the live world lifts it to its rest
//!   within minutes as `hydrate`'s soil-floored pools drain (nothing is drained here).
//! - **The flood map**: per support face, the deepest water it can be expected to stand
//!   under, which is what the seeder reads in place of the watched maximum. A face in a
//!   sky-fed perched basin stands under that basin filled to its spill, plus
//!   [`Founding::flood_margin_m`]; a face under the lake's resting top (through its sill's
//!   row, or the water table that feeds it) stands under the lake there, plus the margin;
//!   a face on the stream's course from the spring to the lake under
//!   [`Founding::stream_flood_m`]; and every face under whatever stands on it now.
//!
//! The shower also wets the ground (DIRECT-WETTING-2): its rain is routed over the faces
//! from the top row down, kept by the soil it lands or runs onto (perched soil to
//! saturation, draining soil to field capacity with the rest recharging the aquifer), and
//! a pool on soil perched on rock fills that soil before it stands. The spring's course is
//! charged from its actual supply at a depth derived from the existing pipe law over the
//! bed's cross-section, including its falling shafts, with the soil perched under it full
//! and the banks the shower's swollen stream covered left wet; no shower or water-only
//! settle is stepped.

use rustc_hash::{FxHashMap, FxHashSet};
use serde::{Deserialize, Serialize};

use crate::World;
use crate::hydrate::{Basin, basins};

/// How a fresh world's water gets to the state its founders are placed on:
/// `[world.founding] water_preroll`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WaterPreroll {
    /// Built from the geometry ([`pour`]): a short settle, the shower poured, the flood map
    /// derived. Wrysk's direction (2026-10-23), the default for every world.
    #[default]
    Direct,
    /// Stepped, tick for tick as before FOUNDING-FAST-B: the settle, the opening shower, its
    /// drain, the lake's rest and the stream watch, with the deepest water watched.
    Simulate,
}

/// **The founding's water** (`[world.founding]`, FOUNDING-FAST-B).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Founding {
    /// Direct (poured) or simulated pre-roll.
    pub water_preroll: WaterPreroll,
    /// The direct pre-roll's settle, ticks: the hydrated sheet finding its own hollows
    /// before the lake gate reads it. The same forty the gate's own settle steps
    /// (`cubarium-voxel-sim`'s `GATE_SETTLE_TICKS`), so both modes gate a seed alike.
    pub settle_ticks: u32,
    /// Head over a basin's resting level (its spill, or the lake's datum) that the flood
    /// map still counts as under water, metres: a full basin passing a shower over its lip.
    pub flood_margin_m: f64,
    /// Water the flood map stands on every face of the stream's course, metres.
    pub stream_flood_m: f64,
}

impl Default for Founding {
    fn default() -> Founding {
        Founding {
            water_preroll: WaterPreroll::Direct,
            settle_ticks: 40,
            flood_margin_m: 0.1,
            stream_flood_m: 0.1,
        }
    }
}

/// What [`pour`] did, and the flood map it read.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Poured {
    /// Rain poured into perched basins and the ground, cubic metres (booked as rain).
    pub poured_m3: f64,
    /// Perched basins the sky reaches, and how many took water.
    pub sky_basins: usize,
    pub basins_poured: usize,
    /// The lake's top: water stands in the cells under this row (`None`: no lake to flood).
    pub lake_top_y: Option<u32>,
    /// Per face asked for, the deepest water it is expected to stand under, metres.
    pub wettest: Vec<f64>,
    /// Faces the flood map counts as wet at all, and those on the stream's course.
    pub flood_faces: usize,
    pub stream_faces: usize,
}

/// The rain depth the opening shower drops over its guaranteed minimum, metres: its
/// [`crate::weather::Climate::opening_min_s`] at the shower's rate.
pub fn opening_rain_depth_m(world: &World) -> f64 {
    let c = world.config();
    (c.climate.opening_min_s * c.climate.shower.rate_r0 * c.rain_m_per_s).max(0.0)
}

/// Pour the founding's water and read its flood map on `faces` (support faces `(x, y, z)`,
/// `y` the solid cell). `rain` pours the opening shower (a fresh closed world); without it
/// the shower is skipped. A supplied spring is primed in either case. Geometry is read
/// once ([`basins`]).
pub fn pour(world: &mut World, rain: bool, faces: &[(u32, u32, u32)]) -> Poured {
    let c = world.config().clone();
    let h = c.height;
    let v = c.voxel_m;
    let fc = world.config().founding;
    let list = basins(world);
    let perched = |b: &Basin| b.spill_y < h;

    // Soil perched over rock keeps its water here, though much of what `hydrate`
    // shares into perched and roofed basins drains within minutes: measured on `terrarium`
    // seed 1, emptying every soil-floored basin into the aquifer founded with 0.3 m³ in the
    // roofed basins against the stepped pre-roll's 8.5 (soil over rock holds a pool once it
    // is wet) and a lake 26 % over it. What a pool does do is fill the soil perched under
    // it ([`seep_basin`], DIRECT-WETTING-2): on the wide strip seed 1 the stepped founding
    // stood 2.6 m³ less in sky-fed soil-floored bowls than this pour left there, and held
    // their floors' perched soil saturated where this left it at field capacity. The flood
    // map covers the faces that water stands on meanwhile (it reads what stands now).
    let connected = !world.lake_drain.is_empty();
    let level = world.lake_datum_y.or(world.outlet_cell.map(|(_, y, _)| y));
    let lakeside = |b: &Basin| connected && level.is_some_and(|l| b.floor_y + 1 < l);

    // The lake's top. Under an **outlet** it stands **in its sill's row** — the outlet
    // passes only what tops the sill, so the stream's inflow keeps the row part full
    // (`terrarium` seed 1 founded stepped with its surface in row 17 over a sill at 17,
    // `hydrate` pours it to 15). A lake its generator names by a **datum** instead (joined
    // to the aquifer through its floor, no outlet: the terrarium and the planned maps) has
    // no sill for inflow to stand over: `hydrate` pours it to the rows under `datum - 1`
    // and raises the water table to that surface, which holds it there (REED-HABITAT,
    // 2026-10-23: the wide strip seed 1 founded with its surface at row 11.0 under a datum
    // of 12 and stood 10.85 to 11.0 for thirty live minutes; mapping it through row 12,
    // as the outlet rule does, stood its shallows 0.34 m deeper than the water ever came
    // and left the reeds 601 of the 1285 lake-margin faces the stepped founding offers).
    // (Not the highest standing water in the rimless basins too: on a generated world that
    // reads a film on a high ledge, row 74 on that strip.) With neither datum nor outlet,
    // that reading. A lake the aquifer feeds through its floor (a spring, a floor drain)
    // rises to the water table. A world with none of these has no lake to flood anything.
    let min_fill = c.landform.water().map_or(crate::recipe::Water::DRY.pool_min_fill, |w| w.pool_min_fill);
    let fed_from_below = (world.spring_cell.is_some() && c.spring_k_m2_per_s > 0.0) || connected;
    let table_top = fed_from_below.then(|| (c.aquifer_head_m(world.aquifer_m3) / v).floor().max(0.0) as u32);
    let wet_top = || {
        list.iter()
            .filter(|b| !perched(b))
            .filter_map(|b| b.cells.iter().filter(|&&i| world.free[i] >= min_fill).map(|&i| c.coords(i).1 + 1).max())
            .max()
    };
    let datum_top = match (world.lake_datum_y, world.outlet_cell) {
        (Some(datum), _) => Some(datum.saturating_sub(1)),
        (None, Some((_, sill, _))) => Some(sill + 1),
        (None, None) => None,
    };
    let mut lake_top_y = [datum_top.or_else(wet_top), table_top].into_iter().flatten().max();

    // Perched basins by cell: the shower's routed water ends in the one it reaches (unless
    // the lake has drowned it), and the flood map reads them too.
    let mut basin_of: FxHashMap<usize, u32> = FxHashMap::default();
    for (k, b) in list.iter().enumerate() {
        if perched(b) {
            for &i in &b.cells {
                basin_of.insert(i, k as u32);
            }
        }
    }
    let sky_fed: Vec<usize> =
        (0..list.len()).filter(|&k| perched(&list[k]) && list[k].sky_catchment > 0 && !lakeside(&list[k])).collect();

    // **The opening shower, poured** (DIRECT-WETTING-2): every sky-exposed face takes the
    // shower's depth, and what its ground does not keep runs off over the faces below it
    // until the ground keeps it, a perched basin catches it, or it reaches the lake
    // ([`route_shower`]). Then each perched basin's water, what it stood with plus the rain
    // routed into it, first wets its floor's soil runs ([`seep_basin`]): soil over rock
    // holds a pool once saturated; draining soil keeps field capacity and recharges the
    // rest. All rain comes out of the sky store, scaled down together when the sky cannot pay.
    let mut poured_m3 = 0.0;
    let mut basins_poured = 0;
    let mut ground_time = std::time::Duration::ZERO;
    if rain && c.closed_water_budget {
        let ground_started = std::time::Instant::now();
        let depth = opening_rain_depth_m(world);
        let routed = route_shower(world, &basin_of, lake_top_y, depth);
        // The routing includes both rain on the basin and runoff that reaches it, once.
        let catch = |k: usize| routed.basins.get(&(k as u32)).copied().unwrap_or(0.0);
        // RAISED-LAKES: a sealed raised lake's bed takes none of its water.
        let sealed = if c.raised_lakes.is_empty() { FxHashSet::default() } else { crate::raised::sealed_cells(world) };
        let plans: Vec<(usize, BasinFloor)> = (0..list.len())
            .filter(|&k| perched(&list[k]) && !lakeside(&list[k]))
            .map(|k| {
                let mut f = basin_floor(world, &list[k]);
                if !sealed.is_empty() && list[k].cells.iter().any(|i| sealed.contains(i)) {
                    f.seep.clear();
                    f.room_m3 = list[k].cells.iter().map(|&i| (1.0 - world.free[i]).max(0.0)).sum::<f64>() * c.voxel_volume();
                }
                (k, f)
            })
            .filter(|(k, f)| (f.held_m3 > 0.0 && !f.seep.is_empty()) || catch(*k) > 0.0)
            .collect();
        let accepted: Vec<f64> = plans.iter().map(|(k, f)| catch(*k).min(f.room_m3).max(0.0)).collect();
        let want = routed.ground_m3() + accepted.iter().sum::<f64>();
        let scale = if want > world.atmosphere_m3 && want > 0.0 { world.atmosphere_m3.max(0.0) / want } else { 1.0 };
        let mut recharged = 0.0;
        for (i, amount, perched_run) in routed.ground {
            let (kept, recharge) = soak(world, i, amount * scale, perched_run);
            poured_m3 += kept + recharge;
            recharged += recharge;
        }
        world.aquifer_m3 += recharged;
        for ((k, floor), add) in plans.iter().zip(&accepted) {
            let add = add * scale;
            let placed = if floor.seep.is_empty() {
                raise_flat(world, &list[*k], add)
            } else {
                seep_basin(world, &list[*k], floor, add)
            };
            if placed > 0.0 {
                basins_poured += 1;
            }
            poured_m3 += placed;
        }
        ground_time += ground_started.elapsed();
        if poured_m3 > 0.0 {
            world.atmosphere_m3 -= poured_m3;
            world.ledger.rain_in += poured_m3;
            world.ledger.atmosphere_out += poured_m3;
        }
    }
    if poured_m3 > 0.0 {
        // Use the live table's rule for newly submerged roots, paid for by the aquifer.
        let ground_started = std::time::Instant::now();
        crate::water::water_table(world, 1);
        ground_time += ground_started.elapsed();
        if fed_from_below {
            let top = (c.aquifer_head_m(world.aquifer_m3) / v).floor().max(0.0) as u32;
            lake_top_y = lake_top_y.map(|old| old.max(top)).or(Some(top));
        }
    }

    // **The flood map.** Each sky-fed perched basin's cells, by the head over them at the
    // spill; roofed perched basins, so the lake's rule leaves them alone.
    let sky_fed_set: FxHashSet<u32> = sky_fed.iter().map(|&k| k as u32).collect();
    let stream = stream_course(world, &list, &basin_of, lake_top_y);
    let stream_started = std::time::Instant::now();
    let stream_m3 = prime_stream(world, &stream, &list, rain && c.closed_water_budget);
    let stream_time = stream_started.elapsed();
    if std::env::var_os("CUBARIUM_DIRECT_WETTING_TIMING").is_some() {
        eprintln!("direct wetting: ground_s={:.6} stream_s={:.6} stream_m3={stream_m3:.6}",
            ground_time.as_secs_f64(), stream_time.as_secs_f64());
    }
    if poured_m3 > 0.0 || stream_m3 > 0.0 {
        world.rebuild_active_sets();
    }
    let view = world.view();
    let mut flood_faces = 0;
    let mut stream_faces = 0;
    let wettest = faces
        .iter()
        .map(|&(x, y, z)| {
            let mut d = view.water_depth_m(i64::from(x), y, z);
            if y + 1 >= h {
                return d;
            }
            let f = c.index(i64::from(x), y + 1, z);
            let fy = y + 1;
            match basin_of.get(&f) {
                Some(&k) if sky_fed_set.contains(&k) => {
                    d = d.max(f64::from(list[k as usize].spill_y - fy) * v + fc.flood_margin_m);
                }
                Some(_) => {}
                None => {
                    if let Some(top) = lake_top_y {
                        let lake = f64::from(top) * v - f64::from(fy) * v + fc.flood_margin_m;
                        if lake > 0.0 {
                            d = d.max(lake);
                        }
                    }
                }
            }
            if stream.faces.contains(&f) {
                d = d.max(fc.stream_flood_m);
                stream_faces += 1;
            }
            if d > 0.0 {
                flood_faces += 1;
            }
            d
        })
        .collect();
    Poured { poured_m3, sky_basins: sky_fed.len(), basins_poured, lake_top_y, wettest, flood_faces, stream_faces }
}

/// Where the routed shower was kept: per support cell, the water its soil keeps, with
/// whether the soil run under it is perched.
#[derive(Default)]
struct Routed {
    ground: Vec<(usize, f64, bool)>,
    basins: FxHashMap<u32, f64>,
}
impl Routed {
    fn ground_m3(&self) -> f64 {
        self.ground.iter().map(|g| g.1).sum()
    }
}

/// The soil run a support cell `i` tops, read off the materials: its rows top down (those
/// over the saturated zone) and whether it is **perched** — its floor is a porous solid
/// that is not the foundation, so what drains to the bottom of the run stands there
/// ([`crate::water::drain`] passes it into the run below at the donating soil's rate,
/// capped by the receiving layer's room), rather than recharging the aquifer (on the saturated zone, on bedrock
/// or the world's floor) or dripping into a void under it. `None` for a cell that is not
/// soil.
fn soil_run(world: &World, i: usize) -> Option<(Vec<usize>, bool)> {
    let c = world.config();
    let plane = c.width as usize * c.depth as usize;
    if world.material[i] != crate::Material::Soil {
        return None;
    }
    let sat = world.soil.sat_rows as usize;
    let mut rows = Vec::new();
    let mut at = i;
    loop {
        if at / plane < sat {
            return Some((rows, false));
        }
        rows.push(at);
        if at < plane {
            return Some((rows, false));
        }
        let under = at - plane;
        match world.material[under] {
            crate::Material::Soil => at = under,
            crate::Material::Bedrock => return Some((rows, false)),
            m => return Some((rows, m.is_solid())),
        }
    }
}

/// What the soil under support cell `i` can keep of the shower and what runs onto it,
/// cubic metres: a perched run to saturation; a draining run whatever its conductivity
/// passes in the shower's minute (to field capacity in its rows, the rest on to the
/// aquifer). Rock and the foundation keep nothing here: `hydrate`'s rain fringe already
/// wet rock's crevices.
fn soil_room(world: &World, i: usize, duration_s: f64) -> (f64, bool) {
    let Some((rows, perched)) = soil_run(world, i) else {
        return (0.0, false);
    };
    let c = world.config();
    let mats = c.materials;
    let view = world.view();
    let per_row = mats.pore_capacity(crate::Material::Soil) * c.voxel_volume();
    let pass = mats.conductivity_m_per_s(crate::Material::Soil) * duration_s * c.cell_area();
    let room = if perched {
        rows.iter().map(|&r| (1.0 - view.pore(r)).max(0.0) * per_row).sum::<f64>()
    } else {
        pass
    };
    (room.min(pass).max(0.0), perched)
}

/// Put `amount` into the soil run under support cell `i`: its rows to field capacity
/// from the top down (the wetting front), then, perched, to saturation from the floor up
/// (the perched table rising); a draining run passes the rest to the aquifer. Returns
/// (kept in the pores, to recharge).
fn soak(world: &mut World, i: usize, amount: f64, perched: bool) -> (f64, f64) {
    let Some((rows, _)) = soil_run(world, i) else {
        return (0.0, 0.0);
    };
    let c = world.config();
    let mats = c.materials;
    let fc = mats.field_capacity(crate::Material::Soil);
    let per_row = mats.pore_capacity(crate::Material::Soil) * c.voxel_volume();
    let fills: Vec<f64> = rows.iter().map(|&r| world.view().pore(r)).collect();
    let mut wants: Vec<(usize, f64)> = rows.iter().zip(&fills).map(|(&r, &f)| (r, (fc - f).max(0.0) * per_row)).collect();
    if perched {
        wants.extend(rows.iter().zip(&fills).rev().map(|(&r, &f)| (r, (1.0 - f.max(fc)).max(0.0) * per_row)));
    }
    let mut left = amount.max(0.0);
    let mut kept = 0.0;
    for (r, want) in wants {
        if !(left > 0.0) {
            break;
        }
        let got = world.add_pore_at(r, want.min(left));
        kept += got;
        left -= got;
    }
    let recharge = if perched { 0.0 } else { left.max(0.0) };
    (kept, recharge)
}

/// **The opening shower routed over the ground.** The faces water can rest on (a solid
/// cell with void over it) are cut into **flats**, the faces of one row joined side by
/// side; water leaves a flat over its edge wherever the cell beside the water is void,
/// falling to the first face under it in that column, so every edge runs to a lower row
/// and one sweep from the top row down routes everything. Each sky-exposed face takes the
/// shower's depth; on a flat the water is kept first where it landed, then spreads from
/// there, nearest first, into the rest of the flat's room ([`soil_room`]); what the whole
/// flat cannot keep leaves over its edges in equal shares. The routing stops in a perched
/// basin (its full inflow is paid by [`pour`]) and at the lake (under
/// `lake_top_y`); at the lake, and in a hollow no perched basin holds, nothing more is kept, so
/// it stays aloft (the stepped founding sends it out of the outlet back to the sky).
/// Nothing is placed: the caller scales a thin sky over all of it first.
fn route_shower(
    world: &World,
    basin_of: &FxHashMap<usize, u32>,
    lake_top_y: Option<u32>,
    depth_m: f64,
) -> Routed {
    let c = world.config();
    let (w, h) = (c.width as usize, c.height as usize);
    let plane = w * c.depth as usize;
    let solid = |i: usize| world.material[i].is_solid();
    let duration = c.climate.opening_min_s.max(0.0);
    let rain = depth_m.max(0.0) * c.cell_area();
    let mut routed = Routed::default();
    if !(rain > 0.0) {
        return routed;
    }
    // Faces, bottom row first, and each column's topmost solid (the sky reaches only it).
    let mut faces: Vec<usize> = Vec::new();
    let mut node_of: FxHashMap<usize, u32> = FxHashMap::default();
    let mut top = vec![usize::MAX; plane];
    for y in 0..h.saturating_sub(1) {
        let row = y * plane;
        for col in 0..plane {
            let i = row + col;
            if solid(i) {
                top[col] = i;
                if !solid(i + plane) {
                    node_of.insert(i, faces.len() as u32);
                    faces.push(i);
                }
            }
        }
    }
    for col in 0..plane {
        if solid((h - 1) * plane + col) {
            top[col] = usize::MAX;
        }
    }
    let beside = |i: usize| -> [Option<usize>; 4] {
        let (x, y, z) = c.coords(i);
        [
            Some(c.index(i64::from(x) + 1, y, z)),
            Some(c.index(i64::from(x) - 1, y, z)),
            c.index_at(i64::from(x), y, i64::from(z) + 1),
            c.index_at(i64::from(x), y, i64::from(z) - 1),
        ]
    };
    // Flats.
    let n = faces.len();
    let mut flat_of = vec![u32::MAX; n];
    let mut flats: Vec<Vec<u32>> = Vec::new();
    for s in 0..n {
        if flat_of[s] != u32::MAX {
            continue;
        }
        let id = flats.len() as u32;
        flat_of[s] = id;
        let mut members = vec![s as u32];
        let mut k = 0;
        while k < members.len() {
            let i = faces[members[k] as usize];
            k += 1;
            for j in beside(i).into_iter().flatten() {
                if let Some(&m) = node_of.get(&j)
                    && flat_of[m as usize] == u32::MAX
                {
                    flat_of[m as usize] = id;
                    members.push(m);
                }
            }
        }
        flats.push(members);
    }
    let mut entry = vec![0.0f64; n];
    for (s, &i) in faces.iter().enumerate() {
        if top[i % plane] == i {
            entry[s] = rain;
        }
    }
    let mut room = vec![f64::NAN; n];
    let mut perched_of = vec![false; n];
    let mut order: Vec<u32> = (0..flats.len() as u32).collect();
    order.sort_by_key(|&f| std::cmp::Reverse(faces[flats[f as usize][0] as usize] / plane));
    let mut seen = vec![false; n];
    let mut keep = vec![0.0f64; n];
    for f in order {
        let members = &flats[f as usize];
        let inflow: f64 = members.iter().map(|&m| entry[m as usize]).sum();
        if !(inflow > 0.0) {
            continue;
        }
        let y = (faces[members[0] as usize] / plane) as u32;
        if lake_top_y.is_some_and(|t| y + 1 < t) {
            continue;
        }
        if let Some(&basin) = members.iter().find_map(|&m| basin_of.get(&(faces[m as usize] + plane))) {
            *routed.basins.entry(basin).or_default() += inflow;
            continue;
        }
        // Kept where it lands, then spread nearest first from where it landed.
        let mut left = 0.0;
        let mut queue = std::collections::VecDeque::new();
        for &m in members {
            let m = m as usize;
            if room[m].is_nan() {
                (room[m], perched_of[m]) = soil_room(world, faces[m], duration);
            }
            if entry[m] > 0.0 {
                let got = entry[m].min(room[m]);
                room[m] -= got;
                keep[m] += got;
                left += entry[m] - got;
                seen[m] = true;
                queue.push_back(m);
            }
        }
        while left > 0.0 {
            let Some(m) = queue.pop_front() else { break };
            let got = left.min(room[m]);
            room[m] -= got;
            keep[m] += got;
            left -= got;
            for j in beside(faces[m]).into_iter().flatten() {
                if let Some(&q) = node_of.get(&j)
                    && !seen[q as usize]
                {
                    seen[q as usize] = true;
                    queue.push_back(q as usize);
                }
            }
        }
        for &m in members {
            seen[m as usize] = false;
        }
        if !(left > 0.0) {
            continue;
        }
        // Over the edges, in equal shares.
        let mut exits: Vec<u32> = Vec::new();
        for &m in members {
            let i = faces[m as usize];
            for j in beside(i).into_iter().flatten() {
                if solid(j) || solid(j + plane) {
                    continue;
                }
                let mut at = j;
                while at >= plane && !solid(at - plane) {
                    at -= plane;
                }
                if at >= plane
                    && let Some(&q) = node_of.get(&(at - plane))
                {
                    exits.push(q);
                }
            }
        }
        let share = left / exits.len().max(1) as f64;
        for q in exits {
            entry[q as usize] += share;
        }
    }
    for (s, &k) in keep.iter().enumerate() {
        if k > 0.0 {
            routed.ground.push((faces[s], k, perched_of[s]));
        }
    }
    routed
}

/// A basin's soil floor: each run's room (saturation when perched, field capacity when
/// draining) and whether it is perched; standing water and total room. A draining run
/// passes excess to the aquifer, so the basin's receiving room is unbounded.
struct BasinFloor {
    seep: Vec<(usize, f64, bool)>,
    held_m3: f64,
    room_m3: f64,
}

fn basin_floor(world: &World, b: &Basin) -> BasinFloor {
    let c = world.config();
    let plane = c.width as usize * c.depth as usize;
    let vol = c.voxel_volume();
    let view = world.view();
    let mats = c.materials;
    let per_row = mats.pore_capacity(crate::Material::Soil) * vol;
    let mut seep = Vec::new();
    for &i in &b.cells {
        if i < plane || !world.material[i - plane].is_solid() {
            continue;
        }
        if let Some((rows, perched)) = soil_run(world, i - plane) {
            let target = if perched { 1.0 } else { mats.field_capacity(crate::Material::Soil) };
            let room: f64 = rows.iter().map(|&r| (target - view.pore(r)).max(0.0) * per_row).sum();
            if room > 0.0 || !perched {
                seep.push((i, room, perched));
            }
        }
    }
    let held_m3 = b.cells.iter().map(|&i| world.free[i]).sum::<f64>() * vol;
    let free_room = b.cells.iter().map(|&i| (1.0 - world.free[i]).max(0.0)).sum::<f64>() * vol;
    let room_m3 =
        if seep.iter().any(|s| !s.2) { f64::INFINITY } else { free_room + seep.iter().map(|s| s.1).sum::<f64>() };
    BasinFloor { seep, held_m3, room_m3 }
}

/// **A pool on soil**: basin `b`'s water — what stood in it plus `add` — rises from its
/// floor a level at a time, filling perched soil runs to saturation ([`soak`]) before
/// water stands on that level.
/// Draining runs fill to field capacity and pass any excess to the aquifer, leaving no
/// water standing on that level. The last level reached is part filled evenly. The live
/// world does the same thing in minutes (water infiltrates, drains to rock and perches; the pool
/// stands once the soil under it is full). What was standing moves into the soil, which
/// the books do not see; only `add` is new water. Returns the part of `add` placed.
fn seep_basin(world: &mut World, b: &Basin, floor: &BasinFloor, add: f64) -> f64 {
    let c = world.config().clone();
    let vol = c.voxel_volume();
    let mut water = floor.held_m3 + add.max(0.0);
    for &i in &b.cells {
        world.free.set(i, 0.0);
    }
    let seep: FxHashMap<usize, (f64, bool)> =
        floor.seep.iter().map(|&(i, room, perched)| (i, (room, perched))).collect();
    let mut cells = b.cells.clone();
    cells.sort_by_key(|&i| (c.coords(i).1, i));
    let plane = c.width as usize * c.depth as usize;
    let mut k = 0;
    while k < cells.len() && water > 0.0 {
        let y = c.coords(cells[k]).1;
        let end = cells[k..].iter().position(|&i| c.coords(i).1 != y).map_or(cells.len(), |n| k + n);
        let level = &cells[k..end];
        let soil: f64 = level.iter().filter_map(|i| seep.get(i)).map(|s| s.0).sum();
        let share = if soil > 0.0 { (water / soil).min(1.0) } else { 1.0 };
        for &i in level {
            if let Some(&(room, perched)) = seep.get(&i) {
                let (kept, recharge) = soak(world, i - plane, room * share, perched);
                world.aquifer_m3 += recharge;
                water -= kept + recharge;
            }
        }
        if level.iter().any(|i| seep.get(i).is_some_and(|s| !s.1)) {
            world.aquifer_m3 += water.max(0.0);
            water = 0.0;
            break;
        }
        let room = level.len() as f64 * vol;
        let fill = (water.max(0.0) / room).min(1.0);
        for &i in level {
            world.free.set(i, fill);
        }
        water -= fill * room;
        if fill < 1.0 {
            break;
        }
        k = end;
    }
    (add.max(0.0) - water.max(0.0)).max(0.0)
}

/// Raise one basin to a flat head out of `budget`, whole levels from its floor up and the
/// last part-filled level evenly, never past its spill and never lowering a cell. The
/// volume placed.
fn raise_flat(world: &mut World, b: &Basin, budget: f64) -> f64 {
    if !(budget > 0.0) {
        return 0.0;
    }
    let c = world.config().clone();
    let vol = c.voxel_volume();
    let mut cells = b.cells.clone();
    cells.sort_by_key(|&i| (c.coords(i).1, i));
    let mut rest = budget;
    let mut placed = 0.0;
    let mut k = 0;
    while k < cells.len() && rest > 0.0 {
        let y = c.coords(cells[k]).1;
        let end = cells[k..].iter().position(|&i| c.coords(i).1 != y).map_or(cells.len(), |n| k + n);
        // What this level still takes, and the head that spends `rest` on it evenly.
        let room: f64 = cells[k..end].iter().map(|&i| (1.0 - world.free[i]).max(0.0)).sum::<f64>() * vol;
        if room <= 0.0 {
            k = end;
            continue;
        }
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
        k = end;
    }
    placed
}

/// **The stream's course**: the void cells over the support faces the spring's water runs
/// across on its way to the lake, traced from the geometry. Water falls until it rests on
/// solid, then runs along the ground at that level to the **nearest lip** (a breadth-first
/// walk over the ground cells to the first cell with void under it), and falls again; a
/// perched basin it lands in fills, and it leaves over the spill the same way, from the
/// basin's top. It ends in the lake (under its top) or where it finds no lip. The course is
/// one cell wide, so each of its ground cells' neighbours on the same level is added too:
/// a creek bed is wider than one voxel.
#[derive(Default)]
struct StreamCourse {
    faces: FxHashSet<usize>,
    reaches: Vec<Vec<usize>>,
    falls: FxHashSet<usize>,
    pools: FxHashSet<u32>,
}

fn stream_course(
    world: &World,
    list: &[Basin],
    basin_of: &FxHashMap<usize, u32>,
    lake_top_y: Option<u32>,
) -> StreamCourse {
    let c = world.config();
    let plane = c.width as usize * c.depth as usize;
    let n = c.cells();
    let solid = |i: usize| world.material[i].is_solid();
    let mut course = StreamCourse::default();
    let Some((sx, sy, sz)) = world.spring_cell else {
        return course;
    };
    let Some(mut cur) = c.index_at(i64::from(sx), sy, i64::from(sz)) else {
        return course;
    };
    // A spring named inside the rock emerges from its face: start at the first void over it.
    while cur < n && solid(cur) {
        cur += plane;
    }
    if cur >= n {
        return course;
    }
    let neighbours = |i: usize| {
        let (x, y, z) = c.coords(i);
        let mut out = [None; 4];
        out[0] = Some(c.index(i64::from(x) + 1, y, z));
        out[1] = Some(c.index(i64::from(x) - 1, y, z));
        out[2] = c.index_at(i64::from(x), y, i64::from(z) + 1);
        out[3] = c.index_at(i64::from(x), y, i64::from(z) - 1);
        out
    };
    let mut seen: FxHashSet<usize> = FxHashSet::default();
    let mut ground: Vec<usize> = Vec::new();
    let mut pooled: Option<u32> = None;
    // Every cell is walked at most once, so the walk is bounded by the world.
    loop {
        let in_pool = |i: usize| pooled.is_some_and(|k| basin_of.get(&i) == Some(&k));
        let mut fell = false;
        while cur >= plane && !solid(cur - plane) && !in_pool(cur - plane) {
            course.falls.insert(cur);
            cur -= plane;
            fell = true;
        }
        if fell { course.falls.insert(cur); }
        let y = c.coords(cur).1;
        let mut seeds: Vec<usize> = Vec::new();
        match basin_of.get(&cur) {
            Some(&k) if pooled != Some(k) => {
                // It fills the basin it landed in and leaves over the spill, from the
                // cells over its top row.
                ground.push(cur);
                let b = &list[k as usize];
                pooled = Some(k);
                course.pools.insert(k);
                for &i in &b.cells {
                    if c.coords(i).1 + 1 == b.spill_y && i + plane < n && !solid(i + plane) {
                        seeds.push(i + plane);
                    }
                }
            }
            _ if lake_top_y.is_some_and(|top| y < top) && !basin_of.contains_key(&cur) => {
                // Into the lake.
                break;
            }
            _ => {
                ground.push(cur);
                pooled = None;
                seeds.push(cur);
            }
        }
        let in_pool = |i: usize| pooled.is_some_and(|k| basin_of.get(&i) == Some(&k));
        // Breadth first over the level to the nearest lip.
        let mut parent: FxHashMap<usize, usize> = FxHashMap::default();
        let mut queue = std::collections::VecDeque::new();
        for &s in &seeds {
            if seen.insert(s) {
                queue.push_back(s);
            }
        }
        let mut lip = None;
        'walk: while let Some(i) = queue.pop_front() {
            for j in neighbours(i).into_iter().flatten() {
                if solid(j) || seen.contains(&j) {
                    continue;
                }
                seen.insert(j);
                parent.insert(j, i);
                let under = j >= plane && !solid(j - plane) && !in_pool(j - plane);
                if under {
                    lip = Some(j);
                    break 'walk;
                }
                queue.push_back(j);
            }
        }
        let Some(lip) = lip else {
            break;
        };
        let mut reach = vec![lip];
        let mut back = parent.get(&lip).copied();
        while let Some(i) = back {
            if i >= plane && solid(i - plane) {
                ground.push(i);
                reach.push(i);
            }
            back = parent.get(&i).copied();
        }
        reach.reverse();
        course.reaches.push(reach);
        cur = lip;
    }
    for &g in &ground {
        course.faces.insert(g);
        for j in neighbours(g).into_iter().flatten() {
            if !solid(j) && j >= plane && solid(j - plane) {
                course.faces.insert(j);
            }
        }
    }
    course
}

/// The void cells of the spring's course as [`pour`] traces it under a lake standing below
/// `lake_top_y` (its faces' water cells and its falling shafts), for a probe comparing what
/// a founding leaves running there.
pub fn stream_course_cells(world: &World, lake_top_y: Option<u32>) -> Vec<usize> {
    let list = basins(world);
    let h = world.config().height;
    let mut basin_of: FxHashMap<usize, u32> = FxHashMap::default();
    for (k, b) in list.iter().enumerate() {
        if b.spill_y < h {
            for &i in &b.cells {
                basin_of.insert(i, k as u32);
            }
        }
    }
    let course = stream_course(world, &list, &basin_of, lake_top_y);
    let mut out: Vec<usize> = course.faces.iter().chain(&course.falls).copied().collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// Backwater on each horizontal reach is solved upstream from its lip. At each section
/// the existing steady pipe law must carry the source rate across the bed's cross-section
/// (the cells either side the surface stands over, banks included, DIRECT-WETTING-2);
/// retention, roughness, damping, held films and Froude limiting are the live solver's.
/// Falling shafts and their landings hold one substep's delivery per row (a section wider
/// than its lip cell falls in a shaft per cell, each its own share); fall shifts one row per
/// substep. Pools traversed by the spring are charged to their spill. This is a geometric
/// initial condition, not a stepped pre-roll or an exact two-dimensional flow solution.
fn prime_stream(world: &mut World, course: &StreamCourse, basins: &[Basin], shower: bool) -> f64 {
    use cubarium_rules::water::pipes::steady;
    let rate = crate::water::founding_stream_rate(world);
    if !(rate > 0.0) {
        return 0.0;
    }
    // **The shower's flood** (DIRECT-WETTING-2): while the opening shower falls the stream
    // swells toward `storm_stream_gain` times the shower's rate against a downpour's, over
    // `swell_rise_s` (`crate::weather`'s swell), and the swollen stream stands over banks
    // its steady flow does not reach. Its peak is read at the shower's end, from the same
    // law, and what it covered is left as the receding flood leaves it: the held film on
    // the bed, and the soil perched under it full.
    let peak = if shower {
        let cl = world.config().climate;
        let hard = if cl.downpour.rate_r0 > 0.0 { (cl.shower.rate_r0 / cl.downpour.rate_r0).clamp(0.0, 1.0) } else { 0.0 };
        let rise = if cl.swell_rise_s > 0.0 { 1.0 - (-cl.opening_min_s.max(0.0) / cl.swell_rise_s).exp() } else { 1.0 };
        let was = world.weather.swell;
        world.weather.swell = was.max(cl.storm_stream_gain * hard * rise);
        let peak = crate::water::founding_stream_rate(world);
        world.weather.swell = was;
        peak.max(rate)
    } else {
        rate
    };
    let c = world.config().clone();
    let v = c.voxel_m;
    let vol = c.voxel_volume();
    let plane = c.width as usize * c.depth as usize;
    let p = crate::water::pipe_params(&c);
    let n_cells = c.cells();
    let supported = |i: usize| i >= plane && world.material[i - plane].is_solid() && !world.material[i].is_solid();
    let mut target: FxHashMap<usize, f64> = FxHashMap::default();
    let mut flows = Vec::new();
    // A depth's stack is shared with the existing standing water; a previously full cell
    // needs no second payment. Max also prevents overlap at reach corners counting twice.
    let mut set = |i: usize, depth: f64| {
        let rows = depth / v;
        let (_, y, _) = c.coords(i);
        for k in 0..(rows.ceil() as u32).min(c.height - y) {
            let at = i + k as usize * plane;
            if world.material[at].is_solid() {
                break;
            }
            let f = (rows - f64::from(k)).clamp(0.0, 1.0);
            target.entry(at).and_modify(|t| *t = t.max(f)).or_insert(f);
        }
    };
    let fall_rows = rate * world.water_dt() / f64::from(c.water_substeps.max(1)) / vol;
    let mut shafts: Vec<(usize, f64)> = Vec::new();
    let mut flooded: FxHashSet<usize> = FxHashSet::default();
    for reach in &course.reaches {
        let mut downstream = 0.0;
        let mut downstream_peak = 0.0;
        let last = reach.len().saturating_sub(2);
        for (n, pair) in reach.windows(2).enumerate().rev() {
            let (i, next) = (pair[0], pair[1]);
            if !supported(i) {
                continue;
            }
            let (x, y, z) = c.coords(i);
            let (nx, _, nz) = c.coords(next);
            let along_x = x != nx;
            let mat = usize::from(world.material[i - plane] == crate::Material::Soil);
            let retain = p.retain[mat] * v;
            let ceiling = (f64::from(c.height - y) * v - retain).max(0.0);
            let (lo, hi) = (0.0, ceiling);
            // The bed's **cross-section** under a water surface `depth` over this cell's
            // bed (DIRECT-WETTING-2): the cells either side, across the flow, that the
            // surface stands over — the same row, or a bank's top up to the surface —
            // out to the first bank the surface does not reach or the first cell with
            // nothing under it. Each holds the surface less its own floor.
            let section = |depth: f64| -> Vec<(usize, f64)> {
                let mut out = vec![(i, depth)];
                for sign in [-1i64, 1] {
                    let mut k = 1i64;
                    loop {
                        let col = if along_x {
                            c.wrap().z(i64::from(z) + sign * k).map(|zz| c.index(i64::from(x), y, zz))
                        } else if k < i64::from(c.width) {
                            Some(c.index(i64::from(x) + sign * k, y, z))
                        } else {
                            None
                        };
                        let Some(mut at) = col else { break };
                        if !world.material[at].is_solid() {
                            if !world.material[at - plane].is_solid() {
                                break;
                            }
                        } else {
                            while at < n_cells && world.material[at].is_solid() {
                                at += plane;
                            }
                            if at >= n_cells {
                                break;
                            }
                        }
                        let rise = f64::from(c.coords(at).1 - y) * v;
                        if !(depth > rise) || out.iter().any(|o| o.0 == at) {
                            break;
                        }
                        out.push((at, depth - rise));
                        k += 1;
                    }
                }
                out
            };
            let carried = |depth: f64, downstream: f64| -> f64 {
                let slope = ((depth - downstream) / v).max(0.0);
                section(depth).iter().map(|&(at, d)| {
                    let m = usize::from(world.material[at - plane] == crate::Material::Soil);
                    steady((d - p.retain[m] * v).max(0.0), slope, p.manning[m], &p) * v
                }).sum()
            };
            let solve = |flow: f64, downstream: f64| -> f64 {
                let (mut lo, mut hi) = (lo, hi);
                // Numerical root, not an ecological constant: f64 precision on a voxel depth.
                for _ in 0..f64::MANTISSA_DIGITS {
                    let mid = (lo + hi) * 0.5;
                    if carried(retain + mid, downstream) < flow {
                        lo = mid;
                    } else {
                        hi = mid;
                    }
                }
                retain + hi
            };
            let depth = solve(rate, downstream);
            if peak > rate {
                let high = solve(peak, downstream_peak);
                for (at, _) in section(high) {
                    flooded.insert(at);
                }
                downstream_peak = high;
            }
            let slope = ((depth - downstream) / v).max(0.0);
            for (at, d) in section(depth) {
                set(at, d);
                let m = usize::from(world.material[at - plane] == crate::Material::Soil);
                let moving = (d - p.retain[m] * v).max(0.0);
                let q = steady(moving, slope, p.manning[m], &p);
                let (cx, cy, cz) = c.coords(at);
                // Only the forward face over this same bed is given momentum. The far
                // section edge can be a wall; it neither conducts nor receives a flow.
                let dest = if along_x {
                    let dx = if (x + 1) % c.width == nx { 1 } else { -1 };
                    c.index_at(i64::from(cx) + dx, cy, i64::from(cz))
                } else {
                    let dz = if c.wrap().z(i64::from(z) + 1) == Some(nz) { 1 } else { -1 };
                    c.index_at(i64::from(cx), cy, i64::from(cz) + dz)
                };
                if let Some(dest) = dest
                    && !world.material[dest].is_solid()
                {
                    flows.push((at, dest, q, moving));
                    // At the reach's lip the whole section goes over: each side cell's
                    // share falls in its own shaft, a substep's delivery per row, as the
                    // traced shaft carries the thalweg's.
                    if n == last && at != i && dest >= plane && !world.material[dest - plane].is_solid() {
                        let rows = q * v * world.water_dt() / f64::from(c.water_substeps.max(1)) / vol;
                        let mut k = dest;
                        while k >= plane && !world.material[k].is_solid() {
                            shafts.push((k, rows.min(1.0)));
                            if world.material[k - plane].is_solid() {
                                break;
                            }
                            k -= plane;
                        }
                    }
                }
            }
            downstream = depth;
        }
    }
    for (i, rows) in shafts {
        set(i, rows * v);
    }
    for &i in &course.falls {
        set(i, fall_rows.min(1.0) * v);
    }
    for &k in &course.pools {
        for &i in &basins[k as usize].cells {
            set(i, v);
        }
    }
    let mut flooded: Vec<usize> = flooded.into_iter().collect();
    flooded.sort_unstable();
    for &at in &flooded {
        let m = usize::from(world.material[at - plane] == crate::Material::Soil);
        set(at, p.retain[m] * v);
    }
    // The soil perched under the course's water (and the flood's) fills from it.
    let mut soaks: Vec<(usize, f64)> = target
        .iter()
        .filter(|&(&i, &f)| f > 0.0 && supported(i))
        .filter_map(|(&i, _)| match soil_run(world, i - plane) {
            Some((rows, true)) => {
                let per_row = c.materials.pore_capacity(crate::Material::Soil) * vol;
                let room: f64 = rows.iter().map(|&r| (1.0 - world.view().pore(r)).max(0.0) * per_row).sum();
                (room > 0.0).then_some((i - plane, room))
            }
            _ => None,
        })
        .collect();
    soaks.sort_unstable_by_key(|p| p.0);
    // Stable accumulation independent of hash-table iteration order.
    let mut wants: Vec<_> = target
        .into_iter()
        .filter_map(|(i, fill)| {
            let add = (fill - world.free[i]).max(0.0);
            (add > 0.0).then_some((i, add))
        })
        .collect();
    wants.sort_unstable_by_key(|p| p.0);
    let want = wants.iter().map(|p| p.1 * vol).sum::<f64>() + soaks.iter().map(|p| p.1).sum::<f64>();
    if !(want > 0.0) {
        return 0.0;
    }
    let got = crate::water::founding_stream_take(world, want / rate, want);
    let scale = (got / want).min(1.0);
    let mut placed = 0.0;
    for (i, room) in soaks {
        placed += soak(world, i, room * scale, true).0;
    }
    let last = wants.last().map(|p| p.0);
    for (i, add) in wants {
        world.free.set(i, world.free[i] + add * scale);
        placed += add * scale * vol;
    }
    // Rounding between what the source paid and what landed goes to the water, so the
    // books close to the bit (the soil takes exactly its room: `soak` fills nothing else).
    if let Some(i) = last {
        world.free.set(i, world.free[i] + (got - placed) / vol);
    }
    if c.pipes.enabled && got > 0.0 {
        world.pipe_flow.x.resize(plane, 0.0);
        world.pipe_flow.z.resize(plane, 0.0);
        for (from, to, q, depth) in flows {
            let (x, _, z) = c.coords(from);
            let (nx, _, nz) = c.coords(to);
            let q = q * scale;
            if z == nz {
                let (col, sign) = if (x + 1) % c.width == nx { (from % plane, 1.0) } else { (to % plane, -1.0) };
                world.pipe_flow.x[col] = q * sign;
            } else {
                let (col, sign) =
                    if c.wrap().z(i64::from(z) + 1) == Some(nz) { (from % plane, 1.0) } else { (to % plane, -1.0) };
                world.pipe_flow.z[col] = q * sign;
            }
            let h = depth * scale;
            if h > 0.0 {
                let speed = q / h + (cubarium_rules::water::pipes::GRAVITY * h).sqrt();
                world.pipe_flow.speed = world.pipe_flow.speed.max(speed);
            }
        }
    }
    got
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Command, Config, Material};

    const V: f64 = 0.25;

    /// A closed ring 16 x 12 x 2 at 0.25 m over a rock floor (solid to `y = 1`), its sky
    /// holding plenty, a shower of 0.6 m over its minute: an **open bowl** at `x = 3..=5`
    /// (floor `y = 4`, rim `y = 5`: it holds rows 4 and 5, 12 cells, and spills at 6) and the
    /// same bowl **roofed** at `x = 10..=12` (a roof at `y = 7` over `x = 8..=14`).
    fn two_bowls() -> World {
        let mut cfg = Config {
            width: 16,
            height: 12,
            depth: 2,
            voxel_m: V,
            closed_water_budget: true,
            initial_atmosphere_m3: 10.0,
            rain_m_per_s: 0.01,
            evaporation_m_per_s: 0.0,
            ..Config::default()
        };
        cfg.climate.opening_min_s = 60.0;
        cfg.climate.shower.rate_r0 = 1.0;
        let mut w = World::empty(cfg);
        let rock = |w: &mut World, x: i64, ys: std::ops::RangeInclusive<u32>| {
            for z in 0..2 {
                for y in ys.clone() {
                    w.apply(Command::SetMaterial { x, y, z, material: Material::Rock });
                }
            }
        };
        for x in 0..16 {
            rock(&mut w, x, 1..=1);
        }
        for (lo, hi) in [(2, 6), (9, 13)] {
            rock(&mut w, lo, 2..=5);
            rock(&mut w, hi, 2..=5);
            for x in lo + 1..hi {
                rock(&mut w, x, 2..=3);
            }
        }
        for x in 8..=14 {
            rock(&mut w, x, 7..=7);
        }
        w
    }

    fn free(w: &World, x: i64, y: u32, z: u32) -> f64 {
        w.view().free_at(x, y, z)
    }

    #[test]
    fn a_draining_basin_recharges_everything_beyond_its_floors_field_capacity() {
        let mut w = two_bowls();
        for x in 3..=5 {
            for z in 0..2 {
                w.apply(Command::SetMaterial { x, y: 0, z, material: Material::Bedrock });
                for y in 1..=3 {
                    w.apply(Command::SetMaterial { x, y, z, material: Material::Soil });
                }
            }
        }
        let b = basins(&w).into_iter().find(|b| b.cells.contains(&w.config().index(4, 4, 0))).unwrap();
        let vol = w.config().voxel_volume();
        let fc = w.config().materials.field_capacity(Material::Soil);
        let floor = basin_floor(&w, &b);
        let room = floor.seep.iter().map(|s| s.1).sum::<f64>();
        assert!(room > 0.0 && floor.seep.iter().all(|s| !s.2));
        let budget = room + b.cells.len() as f64 * vol;
        let total = w.view().total_water_m3();
        let aquifer = w.aquifer_m3;
        assert!((seep_basin(&mut w, &b, &floor, budget) - budget).abs() < 1e-12);
        assert!(b.cells.iter().all(|&i| w.free[i] == 0.0));
        for x in 3..=5 {
            for z in 0..2 {
                for y in 1..=3 {
                    assert!((w.view().pore_at(x, y, z) - fc).abs() < 1e-12);
                }
            }
        }
        assert!((w.aquifer_m3 - aquifer - (budget - room)).abs() < 1e-12);
        assert!((w.view().total_water_m3() - total - budget).abs() < 1e-12);
        // Already-wet draining soil must keep draining, even with no remaining pore room.
        let floor = basin_floor(&w, &b);
        assert!((seep_basin(&mut w, &b, &floor, budget) - budget).abs() < 1e-12);
        assert!(b.cells.iter().all(|&i| w.free[i] == 0.0));
        assert!((w.aquifer_m3 - aquifer - (2.0 * budget - room)).abs() < 1e-12);
    }

    /// **The opening shower, poured**: the open bowl stands full to its spill and no
    /// higher, the roofed one gets nothing, and every drop came out of the sky, booked as
    /// rain, so both residuals still close.
    #[test]
    fn the_open_bowl_fills_to_its_spill_the_roofed_one_stays_dry_and_the_books_close() {
        let mut w = two_bowls();
        let total = w.view().total_water_m3();
        let sky = w.atmosphere_m3();
        let got = pour(&mut w, true, &[]);
        for z in 0..2 {
            for x in 3..=5 {
                for y in 4..=5 {
                    assert!((free(&w, x, y, z) - 1.0).abs() < 1e-12, "open bowl ({x}, {y}, {z}) full");
                }
                assert_eq!(free(&w, x, 6, z), 0.0, "nothing over the spill at ({x}, 6, {z})");
            }
            for x in 10..=12 {
                for y in 4..=6 {
                    assert_eq!(free(&w, x, y, z), 0.0, "the roofed bowl is dry at ({x}, {y}, {z})");
                }
            }
        }
        let held = 12.0 * V * V * V;
        assert!((got.poured_m3 - held).abs() < 1e-12, "poured {} into a bowl holding {held}", got.poured_m3);
        assert_eq!(got.basins_poured, 1);
        assert!((w.atmosphere_m3() - (sky - held)).abs() < 1e-12, "out of the sky");
        assert!((w.view().ledger.rain_in - held).abs() < 1e-12, "booked as rain");
        assert!((w.view().total_water_m3() - total).abs() < 1e-12, "no water made or lost");
        assert!(w.view().total_residual().abs() < 1e-12, "residual {}", w.view().total_residual());
        assert!(w.view().water_residual().abs() < 1e-12 && w.view().atmosphere_residual().abs() < 1e-12);
    }

    /// A sky that cannot pay for the whole shower pours what it holds, and never more.
    #[test]
    fn a_thin_sky_pours_only_what_it_holds() {
        let mut cfg = two_bowls().config().clone();
        cfg.initial_atmosphere_m3 = 0.05;
        let mut w = two_bowls();
        // The same bowls under the thinner sky.
        let mut thin = World::empty(cfg);
        for i in 0..w.config().cells() {
            let (x, y, z) = w.config().coords(i);
            if w.material[i] == Material::Rock {
                thin.apply(Command::SetMaterial { x: i64::from(x), y, z, material: Material::Rock });
            }
        }
        let got = pour(&mut thin, true, &[]);
        assert!((got.poured_m3 - 0.05).abs() < 1e-12, "the whole sky, {}", got.poured_m3);
        assert!(thin.atmosphere_m3().abs() < 1e-12);
        assert!(thin.view().total_residual().abs() < 1e-12);
        // And with no rain asked for, nothing is poured at all.
        let before = w.free.clone();
        assert_eq!(pour(&mut w, false, &[]).poured_m3, 0.0);
        assert_eq!(w.free, before);
    }

    /// **The flood map**: a face in the sky-fed bowl stands under the bowl at its spill plus
    /// the margin; a roofed bowl's face under what stands on it (nothing); a lake floor
    /// under the lake at its datum plus the margin; a face higher than that under nothing.
    #[test]
    fn the_flood_map_reads_the_spill_the_lake_datum_and_leaves_the_roofed_bowl() {
        let mut w = two_bowls();
        // An outlet at row 4: the lake at rest stands through the sill's row, under row 5.
        w.set_outlet_cell(Some((0, 4, 0)));
        let margin = w.config().founding.flood_margin_m;
        // (x, solid y, z): the open bowl's floor, the roofed bowl's floor, the lake floor
        // beside the bowls, the open bowl's rim top.
        let faces = [(4, 3, 0), (11, 3, 1), (7, 1, 0), (2, 5, 0)];
        let got = pour(&mut w, false, &faces);
        assert_eq!(got.lake_top_y, Some(5));
        let want = [2.0 * V + margin, 0.0, 3.0 * V + margin, 0.0];
        for (k, (&d, &e)) in got.wettest.iter().zip(&want).enumerate() {
            assert!((d - e).abs() < 1e-12, "face {:?}: {d} against {e}", faces[k]);
        }
        assert_eq!(got.flood_faces, 2);
    }

    /// The margin is the lake's: the first dry row over its top is wet on the map only
    /// while the margin reaches it.
    #[test]
    fn the_lake_margin_reaches_only_as_far_as_it_is_set() {
        for (margin, wet) in [(0.0, false), (0.2, false), (0.3, true)] {
            let mut cfg = two_bowls().config().clone();
            cfg.founding.flood_margin_m = margin;
            let mut w = World::empty(cfg);
            for x in 0..16 {
                for z in 0..2 {
                    w.apply(Command::SetMaterial { x, y: 1, z, material: Material::Rock });
                }
            }
            for z in 0..2 {
                for y in 2..=5 {
                    w.apply(Command::SetMaterial { x: 7, y, z, material: Material::Rock });
                }
            }
            w.set_outlet_cell(Some((0, 4, 0)));
            // The step's face cell is row 6, one over the lake's resting top (row 5): under
            // water on the map only when the margin is more than one cell, 0.25 m.
            let got = pour(&mut w, false, &[(7, 5, 0)]);
            assert_eq!(got.lake_top_y, Some(5));
            assert_eq!(got.wettest[0] > 0.0, wet, "margin {margin}: {}", got.wettest[0]);
        }
    }

    /// **The stream's course**: from a spring on a shelf, the water runs to the nearest lip
    /// and falls; the faces it runs over (and their neighbours on the level) stand under
    /// `stream_flood_m`, a face elsewhere on the shelf under nothing.
    #[test]
    fn the_stream_runs_from_the_spring_to_the_nearest_lip() {
        let cfg = Config { width: 16, height: 12, depth: 2, voxel_m: V, ..Config::default() };
        let mut w = World::empty(cfg);
        for z in 0..2 {
            for x in 0..16 {
                w.apply(Command::SetMaterial { x, y: 1, z, material: Material::Rock });
            }
            for x in 4..=11 {
                for y in 2..=5 {
                    w.apply(Command::SetMaterial { x, y, z, material: Material::Rock });
                }
            }
        }
        w.set_spring_cell(Some((6, 6, 0)));
        let s = w.config().founding.stream_flood_m;
        // On the course: the spring's face, the run west to the lip at x = 3, a neighbour
        // across the depth, and the landing on the floor below the lip. Off it: the far
        // end of the shelf.
        let on = [(6, 5, 0), (5, 5, 0), (4, 5, 0), (5, 5, 1), (3, 1, 0)];
        let off = [(10, 5, 0), (11, 5, 1), (13, 1, 0)];
        let faces: Vec<_> = on.iter().chain(&off).copied().collect();
        let got = pour(&mut w, false, &faces);
        for (k, f) in faces.iter().enumerate() {
            let want = if k < on.len() { s } else { 0.0 };
            assert_eq!(got.wettest[k], want, "face {f:?}");
        }
        assert_eq!(got.stream_faces, on.len());
    }

    /// A ring 24 x 12 x 2 at 0.25 m whose lake its generator names by a **datum** (row 6),
    /// with no outlet, joined to the aquifer through a floor drain: the terrarium's and the
    /// planned maps' kind of lake. Rock floor to row 1; a wall at `x = 0..=1` to row 8; the
    /// lake's bowl shelves up from its floor in steps (`x = 2..=4` on row 1, `5..=6` on row
    /// 2, `7..=8` on row 3, `9..=10` on row 4) to the land, `x = 11..=23` to row 6. Hydrated
    /// as a fresh world is; no rain, no evaporation, an empty sky; a 0.1 m flood margin.
    fn datum_lake() -> World {
        let cfg = Config {
            width: 24,
            height: 12,
            depth: 2,
            voxel_m: V,
            closed_water_budget: false,
            initial_atmosphere_m3: 0.0,
            rain_m_per_s: 0.0,
            evaporation_m_per_s: 0.0,
            founding: Founding { flood_margin_m: 0.1, ..Founding::default() },
            ..Config::default()
        };
        let mut w = World::empty(cfg);
        for x in 0..24i64 {
            let top = match x {
                0..=1 => 8,
                2..=4 => 1,
                5..=6 => 2,
                7..=8 => 3,
                9..=10 => 4,
                _ => 6,
            };
            for z in 0..2 {
                for y in 0..=top {
                    w.apply(Command::SetMaterial { x, y, z, material: Material::Rock });
                }
            }
        }
        w.lake_drain = vec![(3, 2, 0), (3, 2, 1)];
        w.lake_datum_y = Some(6);
        crate::hydrate::hydrate(&mut w, &crate::recipe::Water { inventory_m: 1.0, ..crate::recipe::Water::DRY });
        w.rebuild_active_sets();
        w
    }

    /// The support faces of [`datum_lake`]: every column's top solid, both depths.
    fn datum_lake_faces(w: &World) -> Vec<(u32, u32, u32)> {
        let view = w.view();
        let mut faces = Vec::new();
        for z in 0..2 {
            for x in 0..24 {
                let y = (0..12).rev().find(|&y| view.material_at(x, y, z).is_solid()).unwrap();
                faces.push((x as u32, y, z));
            }
        }
        faces
    }

    /// **A lake named by its datum is mapped where it was founded** (REED-HABITAT). It has no
    /// outlet, so no sill for the inflow to stand over; the water table `hydrate` raises to
    /// its surface holds it there. Each face under it stands, on the map, under the water the
    /// founded world holds there plus the margin; the shelf just over its surface under the
    /// margin alone; the land under nothing. (Mapped through the datum's row, as an outlet's
    /// lake through its sill's, its shallows would stand rows deeper than the water does.)
    #[test]
    fn a_datum_lake_is_mapped_at_its_founded_surface_plus_the_margin() {
        let mut w = datum_lake();
        let margin = w.config().founding.flood_margin_m;
        let wet = [(3u32, 1u32, 0u32), (5, 2, 1), (7, 3, 0)];
        let shore = (9, 4, 0);
        let land = (15, 6, 1);
        let depth = |w: &World, (x, y, z): (u32, u32, u32)| w.view().water_depth_m(i64::from(x), y, z);
        let founded: Vec<f64> = wet.iter().map(|&f| depth(&w, f)).collect();
        // The fixture is the case in question: a lake of whole rows, its surface under the
        // datum's row (row 5 dry over the deepest floor), shelving to a dry shore.
        for (k, &d) in founded.iter().enumerate() {
            assert!(d > 0.0 && (d / V).fract().abs() < 1e-9, "face {:?} under {d} m", wet[k]);
        }
        assert!(founded[0] > founded[1] && founded[1] > founded[2], "{founded:?}");
        assert_eq!(depth(&w, shore), 0.0);
        assert_eq!(w.view().free_at(3, 5, 0), 0.0, "the lake is founded under its datum's row");
        let faces: Vec<_> = wet.iter().copied().chain([shore, land]).collect();
        let got = pour(&mut w, false, &faces);
        for (k, &d) in founded.iter().enumerate() {
            assert!((got.wettest[k] - (d + margin)).abs() < 1e-9, "face {:?}: map {} for {d} m of lake", wet[k], got.wettest[k]);
        }
        assert!((got.wettest[3] - margin).abs() < 1e-9, "the shore: {}", got.wettest[3]);
        assert_eq!(got.wettest[4], 0.0, "the land");
    }

    /// ...and the live water never stands deeper than that map: over five minutes of the
    /// world's own solver after founding, no face of [`datum_lake`] stood under more water
    /// than its flood map said.
    #[test]
    fn a_datum_lake_never_stands_deeper_than_its_flood_map() {
        let mut w = datum_lake();
        let faces = datum_lake_faces(&w);
        let map = pour(&mut w, false, &faces).wettest;
        let mut deepest = vec![0.0f64; faces.len()];
        for _ in 0..5 * 60 * crate::TICK_HZ {
            w.step();
            let view = w.view();
            for (d, &(x, y, z)) in deepest.iter_mut().zip(&faces) {
                *d = d.max(view.water_depth_m(i64::from(x), y, z));
            }
        }
        assert!(deepest.iter().any(|&d| d > 0.0), "the lake is still there");
        for (k, f) in faces.iter().enumerate() {
            assert!(deepest[k] <= map[k] + 1e-9, "face {f:?} stood under {} m, the map said {}", deepest[k], map[k]);
        }
    }
}

#[cfg(test)]
#[path = "poured_testpass_tests.rs"]
mod poured_testpass_tests;

#[cfg(test)]
#[path = "direct_wetting_testpass_tests.rs"]
mod direct_wetting_testpass_tests;

#[cfg(test)]
#[path = "direct_wetting_2_tests.rs"]
mod direct_wetting_2_tests;

#[cfg(test)]
#[path = "direct_wetting_indep_tests.rs"]
mod direct_wetting_indep_tests;

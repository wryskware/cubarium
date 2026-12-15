//! Water: prescribed rain and evaporation, a conservative free-water solver over the
//! void voxels (fall, then a **local head-driven exchange** between neighbouring cells),
//! infiltration into soil pores, drainage to the aquifer, spring discharge where head
//! exceeds the spring cell, and one named outlet that exports.
//!
//! # One tick
//!
//! Every rate below is per second and is applied over one [`crate::DT`]. Only step 3 is
//! subdivided; the re-levelling inside it has no rate in it, so nothing there is divided
//! by `water_substeps`, but infiltration does have one and it is applied over the
//! substep's own `DT / water_substeps`. Every interface is limited at both ends as well —
//! by the donor's water and the receiver's room — and the material named with it is the
//! one whose constants set the rate.
//!
//! 1. **Rain**: `rain_m_per_s * DT` metres of water onto each column's sky-exposed
//!    void cell, limited by that cell's room. A roof shadows what is under it: the rain
//!    lands on the roof. Under the closed budget, weather events and cloud rain draw from
//!    the sky stores instead of using the prescribed rate.
//! 2. **Evaporation**: `evaporation_m_per_s * DT` metres off each column's sky-exposed
//!    free-water surface, limited by the water there. Water under a roof does not
//!    evaporate. Under the closed budget, humidity and temperature scale the rate; under
//!    either, the near sun's heat does (`World::life_heat`, 1 at a heat effect of 0).
//! 3. **`water_substeps` free-water substeps**, each in this order: *infiltrate* (free
//!    water into the soil bucket of the run whose top row is directly below it, the
//!    **receiving** run's material setting the rate at its own `conductivity_m_per_s`
//!    across the cell face, `K * cell_area * sub_dt`), then *fall* (every void cell hands its water to the void cell below
//!    while that has room, one cell per substep), then *[`exchange`]*: with
//!    [`crate::Pipes::enabled`] (the default since PIPES), first the spring's share of the
//!    tick, then the **virtual pipes** over every face between two sky-open columns, then
//!    the local exchange over every other face (water under a roof); without them, the
//!    local exchange everywhere (every wet cell offers water to its four horizontal
//!    neighbours and the cell below, driven by the difference in column head).
//! 4. **Drainage**: pore water lives in **soil buckets** per (column, soil run, layer)
//!    ([`crate::soil`], WATER-TABLE (b)), and water above a layer's own `field_capacity`
//!    moves down — into the layer below, into the aquifer where a run sits on bedrock, on
//!    the foundation or on the saturated zone, as a drip into free water where a run roofs
//!    a void, or into the top of the run of another material under it. A layer inside the
//!    saturated zone is skipped: it has nowhere lower to go. The run's material sets both
//!    the threshold and the rate (its own `conductivity_m_per_s` across one cell face).
//!    This is field-capacity drainage, not "saturated soil only": rock above its field
//!    capacity drips too, just very slowly, and soil stops draining at `field_capacity`
//!    rather than at zero — that fraction is the retained water ecology gets to read. A
//!    run's top two layers are single rows, so near the surface this is the old cell rule.
//!    Before it, in a dry season, the sun dries exposed topsoil ([`dry_soil`]): pore water
//!    out of a dry-surfaced column's upper soil into the air, booked as evaporation.
//! 5. **Water table**: every permeable voxel whose centre lies at or below the aquifer's
//!    head is saturated **by rule** — the rows the table has reached hold full pores, and
//!    water moves between them and the aquifer only when the head crosses a row — and the
//!    aquifer seeps free water into the void cells the head reaches over saturated ground.
//!    `drain` leaves the saturated zone alone. See [`water_table`] — this is what makes low
//!    ground wetter than high ground.
//! 6. **Spring**: out of the aquifer into the spring cell. See below.
//! 7. **Outlet**: while open, the one named outlet cell exports up to
//!    `outlet_m3_per_s * DT` of its free water into `Ledger::outlet_out`. This is the
//!    separate named export and has nothing to do with the spring.
//!
//! # Runoff is what infiltration refuses
//!
//! Infiltration is offered **before** anything moves the water, and inside the substep
//! rather than once at the end of the tick, because that is the physical statement: rain
//! reaches the ground, the ground takes what it can take, and what is left over runs
//! off. The other order — flow first, infiltrate with whatever is still standing at the
//! end of the tick — can make a slope shed water it never refused, since flow can carry
//! water away within the same tick it landed in before the soil under it is asked.
//!
//! What is left standing at the end of a tick can be a retained film as well as runoff.
//! Since WATER-FILM a cell standing on a floor keeps that floor's retention depth against
//! horizontal flow (`Config::film_retention_rock_m` / `_soil_m`: by default 2 mm on rock
//! and 4 mm on soil), and only the excess spreads. The film still infiltrates, evaporates
//! and falls where there is room below; it is not all transit water on its way downhill.
//! Water over void has no floor retention; its local horizontal offers use the much smaller
//! spreading threshold at `MIN_SPREAD_DEPTH_M`. The order remains infiltrate, fall, exchange.
//!
//! # The spring, and what it is not
//!
//! `h_spring = y * voxel_m`: the elevation of the spring cell's own floor, in metres
//! above `y = 0`, from that cell's `y`. `head` is [`crate::Config::aquifer_head_m`] of
//! the current store — the aquifer is a single number, not a field. The drive is
//! `max(head - h_spring, 0)`, so a spring cell at or above the head discharges nothing
//! at all, and
//!
//! ```text
//! Q = spring_k_m2_per_s * max(head - h_spring, 0)
//! ```
//!
//! The volume that actually leaves the aquifer in one tick is the smallest of `Q * DT`,
//! the aquifer's whole stock, and the room at the destination. The seep emerges at the
//! named cell and, if that is brim full, in the void cells above it, so a spring under
//! standing water still reaches the surface; a solid stops it there. Whatever it could
//! not push out **stays in the aquifer**: discharge stops only when no reachable void
//! has room before a solid or the world top blocks the vertical delivery, never losing water.
//!
//! **With the virtual pipes** the spring (seep, stream and the Core's pump alike) is
//! delivered every substep, a substep's share at a time, at the head that substep sees, and
//! spread over its pool: the standing water joined to the spring column, nearest first, up
//! to [`crate::Pipes::spring_pool_columns`] columns, each share at its own surface. A dry or
//! roofed spring takes it at the cell as before. The tick's stream rate is read back from
//! what the substeps placed.
//!
//! **Limitation, plainly: discharge is one-way this wave.** There is no submerged
//! backpressure. A pool standing over the spring does not push back on it — only the
//! destination's *room* limits the flow — and water never runs from the cell back into
//! the aquifer. So this is a room-limited source, not a groundwater equilibrium, and the
//! paths back into the aquifer include infiltration followed by drainage (step 4).
//!
//! # The virtual pipes: open water (PIPES)
//!
//! Wrysk, 2026-10-20: "yes option 1 pipes". Water standing open to the sky moves by
//! discharge per metre of face kept from substep to substep and updated by the
//! local-inertial rule with semi-implicit Manning friction (Bates et al. 2010), so a stream
//! keeps moving and a deeper one carries more; a lake at rest feels no force. The rule is
//! [`cubarium_rules::water::pipes`]; the state is `World::pipe_flow` (saved); the design is
//! `design/water-pipes-2026-10-20.md`. It runs **before** the local exchange in the
//! substep, straight after the fall, so every column's supported stack it reads is closed;
//! the exchange makes no offer across a face the pipes own (both cells sky-open), so nothing
//! is moved twice. Water under a roof — caves, flooded passages, a cave mouth's confined
//! cells — keeps the local exchange below, and meets the pipes at the cell: a column's
//! sky-open stack is the pipes', the rows under its roof the exchange's.
//!
//! # The local exchange: what moves water sideways
//!
//! There is no region search and no connected-component solve. Each substep, every **wet**
//! cell offers water across its four horizontal faces and to the cell below, and the drive
//! is the difference in **column head**: the surface level `s + free[s]` of the packed
//! full stack the cell sits at the foot of, `s` being the first row at or above it that is
//! not full — a partial cell's own level, a full cell's the partial cell capping its stack
//! (package H; until then it was the top of the whole wet run, packed or not). A dry
//! cell's head is its own floor, so water runs into an empty neighbour and off a ledge; a
//! deep column's bottom cell carries its whole column's head, so it pushes hard sideways;
//! and a **confined full** cell (a full run capped by a roof or the world top) carries the
//! highest head that reaches it across its horizontal faces ([`cubarium_rules::water::HEAD_PASSES`] local passes
//! per substep), which is how the weight of one column arrives at the foot of another
//! through a flooded passage.
//!
//! A push against a full neighbour is **displaced**, not refused: the water enters the
//! lowest cells with room at or above that neighbour inside its own void run, bottom first
//! ([`offer_up_the_run`]). That is incompressibility, locally, and it is what lifts the far
//! shaft of a U-tube — nothing ever flows upward against its own head, and there is no
//! separate up-push, which would only shuffle a column against `fall`.
//!
//! Three caps make it stable and conservative: a cell's offers are **divided by the number
//! of faces** it offers across (ordinary Jacobi damping — `FLOW_PER_SUBSTEP` is safe for
//! one pair, and a cell with two low neighbours would otherwise hand each of them half its
//! head and empty itself), then **scaled to what it holds**, and then every proposal into
//! one destination is **scaled by that destination's room**. Both ends of every proposal
//! are read from the water as it stood at the start of the substep and the whole of it is
//! applied at the end, so no cell's result depends on the order the active set was walked
//! in, and the phase is parallelisable by construction.
//!
//! Only the wet cells and the columns around them are ever looked at: the active sets in
//! [`crate::World`] are maintained by the store primitives, so dry rock and dry air cost
//! nothing at all (`design/7_Research/voxel-tick-profile-2026-09-18.md`).
//!
//! ## What this model is, and what the old one was
//!
//! The old solver grew every connected water region and set it to one surface level in a
//! single substep. It was exact and it was 45 % of the tick. This one relaxes toward the
//! same answer at half a head difference per substep per face: a U-tube levels in about a
//! second, a ten-column roofed passage in a few, and the answers the fixtures in
//! `tests/core.rs` pin — the spill thresholds, the mirrored shelf, the symmetric spill,
//! the U-tube's own levels — come out the same. A **closed, surcharged** passage used to be
//! the one case that did not settle flat: two columns facing each other over several full
//! rows each sent half their head difference per row, so they swapped levels every substep
//! and the surface above a flooded roof stayed uneven by a few tenths of a cell. Package P
//! caps what a stack sends across one face at one row's worth, and that fixture now levels
//! (`a_roofed_passage_pushes_the_far_shaft_above_the_roof`).
//!
//! Both numbers in it — `FLOW_PER_SUBSTEP` and `HEAD_PASSES` — are **placeholders**
//! (`design/backlog.md`), and so is `water_substeps` 4, which is unchanged.
//!
//! # Limits of the local exchange, plainly
//!
//! - **No inertia in the local exchange.** It keeps no momentum; sky-open water uses the
//!   virtual pipes and their persistent discharge instead.
//! - **No current in the local exchange.** Its flux is a head difference across one
//!   face and nothing remembers it. A waterfall is a column of cells that each hand their
//!   water down one cell per substep, not a jet.
//! - **Settling travels.** A lake 100 cells wide no longer levels in one substep: head
//!   crosses `HEAD_PASSES` cells per substep and a face moves `FLOW_PER_SUBSTEP` of its own
//!   difference, so a wide body relaxes over ticks. `Config::free_transfer_cap` above zero
//!   caps what one face may pass and slows it further without changing where the water ends
//!   up.
//! - **Still water settles by relaxation, not at once.** Two columns side by side level in
//!   one substep; a pool six columns wide agrees to the last bit after a few hundred
//!   (package P). There is no pressure solve: head reaches `HEAD_PASSES` cells a substep.
//! - **Water above the level is not carried down at once.** A film running down a slope
//!   descends a cell per substep.
//! - **`f64` stores.** `free` is an `f64` fraction and the soil buckets `f64` volumes, so
//!   an internal transfer debits its source exactly what it credited its destination. There is no
//!   quantization term: the ledger residual `stored - initial_stored - net_in` is the
//!   raw conservation error and nothing corrects it.

use cubarium_rules::water::column::{Ground, Table};
use cubarium_rules::water::host::{self, Exec};

use crate::material::REFERENCE_VOXEL_M;
use crate::world::MASK_ROWS;
#[cfg(test)]
use crate::world::VoidRun;
use crate::{Command, Config, DT, Material, World};

// `FLOW_PER_SUBSTEP` (0.5, the fraction of a head difference that crosses one face in
// one substep), `ROOM_EPS` and `HEAD_PASSES` (4) are the exchange's own numbers and live
// with its rule in `cubarium_rules::water` (the single-source trial). Both are
// **placeholders** (`design/backlog.md`).
#[cfg(any(test, feature = "profile"))]
use cubarium_rules::water::HEAD_PASSES;
#[cfg(test)]
use cubarium_rules::water::{FLOW_PER_SUBSTEP, ROOM_EPS};

/// **Minimum spreading depth** (package C, agreed by Wrysk 2026-09-22): free water
/// shallower than this — metres of depth in its own cell, so `free < MIN_SPREAD_DEPTH_M /
/// voxel_m` — makes no **horizontal** offers in the exchange. It stays where it is and still
/// infiltrates, evaporates, falls and offers downward; nothing is deleted. It is the
/// shallow-water solvers' wet/dry threshold. The test is on the giver's **own** `free`,
/// never its head or drive, so the thin surface cell of a lake does not stop the full
/// cells under it from pushing.
///
/// Without it every film spreads into every empty neighbour on its row, because an empty
/// cell's head is its own floor, and rain multiplies near-empty wet cells.
///
/// **Placeholder** (`design/backlog.md`). 0.125 µm, a millionth of a 0.125 m cell: the
/// smallest decade past which the shower stops getting steeply cheaper on the desktop
/// world (census, 2026-09-22 — proposals per tick 303 k with no threshold, 171 k here,
/// 135 k and 125 k at ten and a hundred times it). The next decade is also where the
/// shipped `small` landform's spring-route fixture fails, because what it counts at the
/// spring is invisible spray; see the package C commit.
///
/// Since WATER-FILM a cell standing on a floor keeps far more than this — the floor's
/// retention depth, millimetres (`Config::film_retention_rock_m` / `_soil_m`,
/// `cubarium_rules::water::Params::retain`) — so this threshold now decides only for water
/// over void: hanging and falling cells, and a cell over water that is not full.
const MIN_SPREAD_DEPTH_M: f64 = 1.25e-7;

// ---------------------------------------------------------------- store primitives
//
// Every one of these returns the volume the store *actually* moved, so the ledger can
// be written from what happened rather than from what was asked for.

#[inline]
fn voxel(w: &World) -> f64 {
    w.config.voxel_volume()
}

/// The volume one cell face passes in `dt` at the material's hydraulic conductivity:
/// the solver's one transport rate (package 1c,
/// `design/handoffs/voxel-water-units-2026-09-22.md`).
///
/// **The rule.** A flux between two cells is a conductivity in metres per second times
/// the shared face area in m² times the timestep, `K · A · dt`, with `K =
/// Materials::conductivity_m_per_s(m)`. What stood here before was `permeability_per_s ·
/// dt · pore_capacity · voxel_volume` — a *fraction of a cell* per tick, so the physical
/// flux was `permeability · pore_capacity · voxel_m` metres per second and halved with
/// the cell: on the panel's 0.125 m ring the ground drained at half the speed the 0.25 m
/// ring's did, and the first shower stood 0.03–0.08 m deep and drowned half the stands
/// (D5, `design/handoffs/voxel-small-collapse-2026-09-22.md`).
///
/// **Why the factors are in this order.** Mathematically this is `K · A · dt`. It is
/// written as `(permeability · dt) · pore_capacity · (A · REFERENCE_VOXEL_M)` because on
/// the 0.25 m reference grid `A · 0.25` *is* `voxel_volume()` exactly — both are powers
/// of two times the cell, so no rounding enters — and the whole expression then
/// reproduces the pre-1c one bit for bit rather than to within an ulp. Reassociating
/// `permeability · dt · pore_capacity` into `(permeability · pore_capacity) · dt` is what
/// costs that last place; the reference grid is meant to be untouched, so it is not paid.
/// `units_tests` pins both halves: bit identity against the old expression on 0.25 m, and
/// agreement with `K · A · dt` to within one ulp on both grids.
///
/// Storage terms — `pore_room_m3`, the `room` a seepage target has, a cell's `unit` of
/// pore capacity — stay volumes and are **not** this. Rain and evaporation were already
/// per area (`rain_m_per_s · DT · cell_area()`) and are untouched.
#[inline]
fn pore_flux_m3(m: Material, c: &Config, dt: f64) -> f64 {
    c.materials.permeability_per_s(m)
        * dt
        * c.materials.pore_capacity(m)
        * (c.cell_area() * REFERENCE_VOXEL_M)
}

fn free_m3(w: &World, i: usize) -> f64 {
    if w.material[i].is_solid() {
        0.0
    } else {
        w.free[i] * voxel(w)
    }
}

fn free_room_m3(w: &World, i: usize) -> f64 {
    if w.material[i].is_solid() {
        0.0
    } else {
        (1.0 - w.free[i]).max(0.0) * voxel(w)
    }
}

fn add_free(w: &mut World, i: usize, vol: f64) -> f64 {
    if vol <= 0.0 || w.material[i].is_solid() {
        return 0.0;
    }
    let (after, moved) = cubarium_rules::water::fill(w.free[i], vol, voxel(w));
    w.free.set(i, after);
    // The active set is maintained here because this is one of the two places free water
    // is written: a phase that iterates the wet set can only be right if the primitives
    // keep it right.
    w.wet.set(i, after > 0.0);
    moved
}

fn take_free(w: &mut World, i: usize, vol: f64) -> f64 {
    if vol <= 0.0 || w.material[i].is_solid() {
        return 0.0;
    }
    let (after, moved) = cubarium_rules::water::empty(w.free[i], vol, voxel(w));
    w.free.set(i, after);
    w.wet.set(i, after > 0.0);
    moved
}

/// Hand water a loss phase took out of the in-world stores to wherever this world's
/// budget sends it, and book the deposit.
///
/// Open budget: nowhere — it leaves, exactly as it always did. Closed budget: into the
/// lumped atmosphere, which is why `evaporation_out`, `transpiration_out` and
/// `outlet_out` read as flows *into* the store there. The phase books its own `*_out`
/// term either way, so [`crate::Ledger::expected_stored`] is right under both.
///
/// The outlet's export goes here too rather than into a second reserve behind the
/// spring. Reasons, in order: one store means one threshold, one residual line and one
/// thing for route C to replace; the spring is already fed by the aquifer, which
/// infiltration and the water table recharge from above, so a reserve would need its own
/// recharge rule and its own head; and the outlet is the only path that empties standing
/// water, so returning it to the sky is what keeps a full basin's water in the cycle
/// instead of piping it underground where the surface can never see it again.
fn release(w: &mut World, volume: f64) {
    if !w.config.closed_water_budget || !(volume > 0.0) {
        return;
    }
    w.atmosphere_m3 += volume;
    w.ledger.atmosphere_in += volume;
}

// ---------------------------------------------------------------- geometry helpers

/// The six face neighbours. `x` wraps, and `z` on a torus; `y` stops at the floor and the
/// ceiling, and `z` at a ring's walls.
fn neighbours(c: &Config, i: usize) -> [Option<usize>; 6] {
    let (x, y, z) = c.coords(i);
    let (x, z) = (i64::from(x), i64::from(z));
    let mut out = [None; 6];
    out[0] = Some(c.index(x - 1, y, z as u32));
    out[1] = Some(c.index(x + 1, y, z as u32));
    if y > 0 {
        out[2] = Some(c.index(x, y - 1, z as u32));
    }
    if y + 1 < c.height {
        out[3] = Some(c.index(x, y + 1, z as u32));
    }
    out[4] = c.index_at(x, y, z - 1);
    out[5] = c.index_at(x, y, z + 1);
    out
}

/// Per column, the highest **wet** row inside the run the sky reaches down into
/// ([`crate::world::VoidRuns::sky_floor`]), or `u32::MAX` where that run is dry or there
/// is none.
///
/// This is what rain and evaporation used to find by walking every column down from the
/// ceiling each tick, one cache line per row (2.0 ms a tick on the board, package PA).
/// The sky floor moves only with the terrain and is cached with the void runs; the water
/// part is read off the wet set — one word per column where the set keeps row masks, the
/// wet cells where it keeps a list. Above the highest wet cell of the sky's run there is
/// only dry air, which is exactly what the walk stepped over.
fn sky_tops(w: &mut World) -> Vec<u32> {
    sky_tops_on(w, 1)
}

/// [`sky_tops`] with the columns in [`SKY_BAND`]s across `threads` ([`on_bands`]).
fn sky_tops_on(w: &mut World, threads: usize) -> Vec<u32> {
    #[cfg(feature = "profile")]
    let _timer = crate::profile::start(crate::profile::Phase::SkyTops);
    // The wet set is a cache and may be stale between ticks (a decoded world, a command
    // before the first step); this reads it, so it must be true first.
    begin(w);
    w.ensure_void_runs();
    let plane = w.config.width as usize * w.config.depth as usize;
    let floor = &w.void_runs.sky_floor;
    if let Some(masks) = w.wet.columns() {
        let words = (w.config.height as usize).div_ceil(MASK_ROWS);
        let mut top = vec![u32::MAX; plane];
        let jobs: Vec<_> = top
            .chunks_mut(SKY_BAND)
            .zip(masks.chunks(SKY_BAND * words))
            .zip(floor.chunks(SKY_BAND))
            .collect();
        on_bands(["sky_tops bands", "sky_tops pass"], plane, threads, jobs, |((top, masks), floor)| {
            for ((t, column), &floor) in top.iter_mut().zip(masks.chunks_exact(words)).zip(floor) {
                *t = sky_top_of(column, floor);
            }
        });
        return top;
    }
    let mut top = vec![u32::MAX; plane];
    for i in w.wet.members() {
        let y = i / plane;
        let col = i - y * plane;
        let y = y as u32;
        if y >= floor[col] && (top[col] == u32::MAX || y > top[col]) {
            top[col] = y;
        }
    }
    top
}

/// One column's [`sky_tops`] entry off its row-mask words: the highest wet row at or above
/// the sky floor.
#[inline]
fn sky_top_of(column: &[u128], floor: u32) -> u32 {
    for (k, &word) in column.iter().enumerate().rev() {
        let base = k * MASK_ROWS;
        let floor = floor as usize;
        let open = if floor >= base + MASK_ROWS {
            0
        } else if floor > base {
            word >> (floor - base) << (floor - base)
        } else {
            word
        };
        if open != 0 {
            return (base + MASK_ROWS - 1 - open.leading_zeros() as usize) as u32;
        }
    }
    u32::MAX
}

/// The void cell of column `col` that sees the sky: the first cell above whatever the sky
/// meets looking down — ground, or a brim-full cell — or the highest wet cell itself while
/// it still has room. `None` when the column is packed to the ceiling. `top` is that
/// column's entry of [`sky_tops`].
fn sky_cell_at(w: &World, col: usize, top: u32) -> Option<usize> {
    let plane = w.config.width as usize * w.config.depth as usize;
    sky_cell_in(&w.free, &w.void_runs.sky_floor, plane, w.config.height as usize, col, top)
}

/// [`sky_cell_at`] off the free water and the sky floor alone, for a band of columns.
#[inline]
fn sky_cell_in(free: &[f64], floor: &[u32], plane: usize, height: usize, col: usize, top: u32) -> Option<usize> {
    if top == u32::MAX {
        let floor = floor[col] as usize;
        return (floor < height).then_some(floor * plane + col);
    }
    let i = top as usize * plane + col;
    if free[i] >= 1.0 {
        (top as usize + 1 < height).then_some(i + plane)
    } else {
        Some(i)
    }
}

/// The sky-exposed free-water surface of column `col`, if it has one: the highest wet
/// cell the sky reaches. Water under a roof is not in the sky's run and has none.
fn open_water_at(w: &World, col: usize, top: u32) -> Option<usize> {
    let plane = w.config.width as usize * w.config.depth as usize;
    (top != u32::MAX).then_some(top as usize * plane + col)
}

/// Every column's [`sky_cell_at`], in column order (`z`, then `x`): the cells rain lands on.
fn sky_cells(w: &mut World) -> Vec<usize> {
    let top = sky_tops(w);
    (0..top.len())
        .filter_map(|col| sky_cell_at(w, col, top[col]))
        .collect()
}

// ------------------------------------------------- the sky passes by column bands (W-D)

/// **Columns per band of the sky passes** (WATER-COLUMNS): the sky tops, the rain's credit
/// and the evaporation's draw split the plane into bands this many columns wide and run the
/// bands across the water pool ([`on_bands`]). Fixed by the column count, never by the
/// thread count, and every sum a pass books is still folded on the calling thread in column
/// order, so the water and the ledger are the same bits at every thread count and the same
/// as the one-loop passes these replaced. Execution only, not a knob of the world.
const SKY_BAND: usize = 2048;

/// The column ranges of [`SKY_BAND`]s over a plane of `plane` columns, in order.
fn sky_bands(plane: usize) -> impl Iterator<Item = std::ops::Range<usize>> {
    (0..plane.div_ceil(SKY_BAND)).map(move |b| b * SKY_BAND..((b + 1) * SKY_BAND).min(plane))
}

/// `f` over `jobs` (one per band, in band order): on the process's water pool of `threads`
/// when [`pooled`], else on the calling thread. The results in band order whichever thread
/// ran which band. With `profile`, the spot `name[0]` books the bands' summed time (the
/// processor time the pass spread over the pool) and `name[1]` the pass's own wall time.
fn on_bands<J: Send, R: Send>(
    name: [&'static str; 2],
    plane: usize,
    threads: usize,
    jobs: Vec<J>,
    f: impl Fn(J) -> R + Sync,
) -> Vec<R> {
    #[cfg(feature = "profile")]
    let (busy, pass) = (std::sync::atomic::AtomicU64::new(0), std::time::Instant::now());
    let run = |job: J| {
        #[cfg(feature = "profile")]
        let at = std::time::Instant::now();
        let r = f(job);
        #[cfg(feature = "profile")]
        busy.fetch_add(at.elapsed().as_nanos() as u64, std::sync::atomic::Ordering::Relaxed);
        r
    };
    let out = run_bands(plane, threads, jobs, &run);
    #[cfg(feature = "profile")]
    {
        let bands = out.len() as u64;
        crate::profile::spot::book_many(name[0], busy.into_inner(), bands);
        crate::profile::spot::book_many(name[1], pass.elapsed().as_nanos() as u64, 1);
    }
    #[cfg(not(feature = "profile"))]
    let _ = name;
    out
}

/// [`on_bands`]' executor: the pool when [`pooled`], else the calling thread.
#[cfg(feature = "parallel")]
fn run_bands<J: Send, R: Send>(plane: usize, threads: usize, jobs: Vec<J>, f: &(impl Fn(J) -> R + Sync)) -> Vec<R> {
    if pooled(plane, threads) {
        use rayon::prelude::*;
        let pool = host::pool(threads);
        return pool.install(|| jobs.into_par_iter().map(f).collect());
    }
    jobs.into_iter().map(f).collect()
}

#[cfg(not(feature = "parallel"))]
fn run_bands<J: Send, R: Send>(plane: usize, threads: usize, jobs: Vec<J>, f: &(impl Fn(J) -> R + Sync)) -> Vec<R> {
    let _ = (plane, threads);
    jobs.into_iter().map(f).collect()
}

/// [`sky_cells`] by [`SKY_BAND`]: band `b`'s cells, in column order, are entry `b`.
fn sky_cell_bands(w: &mut World, threads: usize) -> Vec<Vec<usize>> {
    let top = sky_tops_on(w, threads);
    let plane = top.len();
    let height = w.config.height as usize;
    let (free, floor): (&[f64], &[u32]) = (&w.free, &w.void_runs.sky_floor);
    let top = &top;
    on_bands(["sky_cells bands", "sky_cells pass"], plane, threads, sky_bands(plane).collect(), |cols| {
        cols.filter_map(|col| sky_cell_in(free, floor, plane, height, col, top[col])).collect()
    })
}

/// The free water and its wet set as the bands of a sky pass write them: each band owns its
/// columns' cells and their mask words, so no two tasks touch the same cell or word. The
/// cells are the array's own memory viewed as atomics (relaxed loads and stores, a plain
/// `mov`), which is what lets safe code share it; the journal's marks are atomic already.
struct SkyWater<'a> {
    cells: &'a [std::sync::atomic::AtomicU64],
    marks: cubarium_rules::water::Marks<'a>,
    material: &'a [Material],
    plane: usize,
    words: usize,
    voxel: f64,
}

impl SkyWater<'_> {
    #[inline]
    fn get(&self, i: usize) -> f64 {
        f64::from_bits(self.cells[i].load(std::sync::atomic::Ordering::Relaxed))
    }

    /// [`add_free`] on cell `i` of a column of the band whose first column is `first` and
    /// whose mask words are `masks`; `delta` counts the wet set's members it adds.
    #[inline]
    fn add(&self, masks: &mut [u128], first: usize, delta: &mut isize, i: usize, vol: f64) -> f64 {
        if vol <= 0.0 || self.material[i].is_solid() {
            return 0.0;
        }
        let (after, moved) = cubarium_rules::water::fill(self.get(i), vol, self.voxel);
        self.put(masks, first, delta, i, after);
        moved
    }

    /// [`take_free`], as [`SkyWater::add`].
    #[inline]
    fn take(&self, masks: &mut [u128], first: usize, delta: &mut isize, i: usize, vol: f64) -> f64 {
        if vol <= 0.0 || self.material[i].is_solid() {
            return 0.0;
        }
        let (after, moved) = cubarium_rules::water::empty(self.get(i), vol, self.voxel);
        self.put(masks, first, delta, i, after);
        moved
    }

    /// `FreeWater::set` (store and mark only on a change of bits) and `CellSet::set`.
    #[inline]
    fn put(&self, masks: &mut [u128], first: usize, delta: &mut isize, i: usize, after: f64) {
        let (y, col) = (i / self.plane, i % self.plane);
        let bits = after.to_bits();
        let cell = &self.cells[i];
        if cell.load(std::sync::atomic::Ordering::Relaxed) != bits {
            cell.store(bits, std::sync::atomic::Ordering::Relaxed);
            self.marks.mark(col, y);
        }
        let word = &mut masks[(col - first) * self.words + y / MASK_ROWS];
        let bit = 1u128 << (y % MASK_ROWS);
        if after > 0.0 {
            if *word & bit == 0 {
                *word |= bit;
                *delta += 1;
            }
        } else if *word & bit != 0 {
            *word &= !bit;
            *delta -= 1;
        }
    }
}

/// `f` over the bands of a sky pass with the world's water shared as [`SkyWater`]: each band
/// gets its column range, its mask words and its entry of `aux` (one per band, in order).
/// The wet set's count is adjusted by what the bands report. `None` when the wet set keeps a
/// member list (tests only): the caller runs its one loop then.
fn on_sky_water<A: Send, R: Send>(
    name: [&'static str; 2],
    w: &mut World,
    threads: usize,
    aux: Vec<A>,
    f: impl Fn(&SkyWater<'_>, std::ops::Range<usize>, &mut [u128], A, &mut isize) -> R + Sync,
) -> Option<Vec<R>> {
    let plane = w.config.width as usize * w.config.depth as usize;
    let words = (w.config.height as usize).div_ceil(MASK_ROWS);
    let voxel = voxel(w);
    let World { material, free, wet, .. } = w;
    let masks = wet.columns_mut()?;
    let (cells, marks) = free.split_mut();
    let sky = SkyWater {
        cells: std::sync::atomic::AtomicU64::from_mut_slice(bytemuck::cast_slice_mut(cells)),
        marks,
        material,
        plane,
        words,
        voxel,
    };
    assert_eq!(aux.len(), plane.div_ceil(SKY_BAND), "one entry of aux per band");
    let jobs: Vec<_> = sky_bands(plane).zip(masks.chunks_mut(SKY_BAND * words)).zip(aux).collect();
    let sky = &sky;
    let out = on_bands(name, plane, threads, jobs, |((cols, masks), a)| {
        let mut delta = 0isize;
        let r = f(sky, cols, masks, a, &mut delta);
        (r, delta)
    });
    let delta: isize = out.iter().map(|o| o.1).sum();
    wet.adjust(delta);
    Some(out.into_iter().map(|o| o.0).collect())
}

/// Credit `vol` to every cell of `targets` ([`sky_cell_bands`]) and return what they took,
/// summed in target order: the bands across `threads`, the sum on the calling thread.
fn credit_sky(w: &mut World, targets: &[Vec<usize>], vol: f64, threads: usize) -> f64 {
    let moved = on_sky_water(["rain bands", "rain pass"], w, threads, targets.iter().collect(), |sky, cols, masks, band, delta| {
        band.iter().map(|&i| sky.add(masks, cols.start, delta, i, vol)).collect::<Vec<f64>>()
    });
    let mut taken = 0.0;
    match moved {
        Some(bands) => {
            for m in bands.iter().flatten() {
                taken += m;
            }
        }
        None => {
            for &i in targets.iter().flatten() {
                taken += add_free(w, i, vol);
            }
        }
    }
    taken
}

/// The walk [`sky_cell_at`] replaced, kept as its test oracle.
#[cfg(test)]
fn sky_cell_walk(w: &World, x: i64, z: u32) -> Option<usize> {
    let c = &w.config;
    for y in (0..c.height).rev() {
        let i = c.index(x, y, z);
        if w.material[i].is_solid() || w.free[i] >= 1.0 {
            return if y + 1 < c.height {
                Some(c.index(x, y + 1, z))
            } else {
                None
            };
        }
        if w.free[i] > 0.0 {
            return Some(i);
        }
    }
    Some(c.index(x, 0, z))
}

/// The walk [`open_water_at`] replaced, kept as its test oracle.
#[cfg(test)]
fn open_water_cell_walk(w: &World, x: i64, z: u32) -> Option<usize> {
    let c = &w.config;
    for y in (0..c.height).rev() {
        let i = c.index(x, y, z);
        if w.material[i].is_solid() {
            return None;
        }
        if w.free[i] > 0.0 {
            return Some(i);
        }
    }
    None
}

// GPU-WATER-D: the GPU backend's side of the world (`cubarium-water-gpu` drives it).
pub mod gpu;

// ---------------------------------------------------------------- the tick

/// Make a world's active sets trustworthy before any phase iterates them.
///
/// The sets are a cache of what the water arrays say, so a fresh, decoded or resized world
/// has to rebuild them first. Every entry point that runs phases — [`step`] here and the
/// schedule in `cubarium-voxel-sim` — calls this once before the first phase of a tick.
pub fn begin(world: &mut World) {
    crate::voxel_phase!(Begin, { ensure_sets(world) });
}

/// Rebuild the active sets if any of them is stale: [`begin`]'s work, untimed, for a phase
/// that may be called on its own.
fn ensure_sets(world: &mut World) {
    let n = world.config.cells();
    if world.wet.needs_rebuild(n) || !world.soil.built_for(&world.config) {
        world.rebuild_active_sets();
    }
    // The change journals record from the first phase on (`crate::water_journal`): a world
    // built, decoded or resized starts recording here, under a fresh identity.
    if !world.free.journal().fits(&world.config) {
        world.free.fit(&world.config);
    }
    if !world.soil.journal().fits(&world.config) {
        world.soil.fit_journal(&world.config);
    }
}

/// One tick of water, as one call. **The phase order is the rule** and it is written out
/// once, here; `cubarium-voxel-sim`'s schedule chains the same public phases in the same
/// order and this stays as the three-call sequence's water leg for tests and warm-ups.
/// `threads` sizes the pool the phases split their columns across ([`exchange`]); `1`
/// runs them all on the calling thread.
///
/// A training world's coarse water ([`World::set_water_every`]) runs the vertical phases —
/// rain, evaporation, infiltration and fall — every tick as always, and the lateral and
/// groundwater phases — the exchange, drainage, the water table, the spring and the
/// outlet — on one tick in `every`, at `every` ticks' worth of their rates.
///
/// Drainage, the water table and lake floor seepage run on the slow water clock on top of that
/// ([`slow_phases`], [`Config::slow_water_every`]).
pub fn step(world: &mut World, threads: usize) {
    let due = world.water_due();
    begin(world);
    crate::voxel_phase!(WorldStep, {
        rain_with(world, threads);
        evaporate_with(world, threads);
        let substeps = world.config.water_substeps.max(1);
        let sub_dt = DT / substeps as f64;
        crate::voxel_phase!(Substeps, {
            for _ in 0..substeps {
                // Infiltration first, and inside the substep: water standing on a permeable
                // cell is offered to it before anything moves the water somewhere else. See
                // the module doc on why runoff is what infiltration refuses.
                infiltrate(world, sub_dt, threads);
                fall(world, threads);
                if due {
                    exchange(world, threads);
                }
            }
        });
        if due {
            slow_phases(world, threads);
        }
    });
}

/// The phases after the substeps, on a water step: the dry season's soil evaporation
/// ([`dry_soil`]), drainage and the water table, the Core's draw on the dry season's sky
/// ([`core_draw`]) and its return to the sky when the season is over ([`core_return`]), the
/// spring, then the outlet. The draw, the return, the spring and the outlet run every water
/// step; the soil evaporation, drainage and the table and lake floor seepage only on the slow
/// water clock, each run covering [`World::slow_water_steps`] steps' time. With
/// `slow_water_every` 1 this is exactly `dry_soil`, `drain`, `water_table`, `core_draw`,
/// `core_return`, `spring`, `outlet`. `cubarium-voxel-sim`'s schedule calls this
/// too, so the two keep one order.
pub fn slow_phases(world: &mut World, threads: usize) {
    let slow = world.slow_water_due().then(|| world.slow_water_steps());
    if let Some(n) = slow {
        dry_soil(world, threads, n);
        drain_over(world, threads, n);
        water_table_over(world, threads, n);
    }
    core_draw(world);
    core_return(world);
    spring(world);
    // The sill can be re-fed between water steps. Batching its withdrawals would cap
    // export at one cell per slow period, regardless of the configured weir rate.
    outlet(world);
}

/// The tick's weather and rain ([`crate::weather`]): the clock and the temperature
/// always; under the open budget the prescribed rate falling on every sky-exposed column
/// from nowhere, and under the closed one the running event's rain, drawn only out of the
/// atmosphere store.
pub fn rain(w: &mut World) {
    rain_with(w, 1);
}

/// [`rain`] with the rain's credit split by column bands across `threads` ([`SKY_BAND`]):
/// the same water and ledger at every thread count.
pub fn rain_with(w: &mut World, threads: usize) {
    #[cfg(feature = "profile")]
    let census = crate::profile::census::before(w, crate::profile::census::Tag::Rain);
    crate::voxel_phase!(Rain, {
        crate::weather::step(w, threads);
    });
    #[cfg(feature = "profile")]
    crate::profile::census::after(w, census);
}

pub(crate) fn prescribed_rain(w: &mut World, threads: usize) {
    let per_column = w.config.rain_m_per_s * DT * w.config.cell_area();
    if per_column <= 0.0 {
        return;
    }
    // GPU-WATER-D: the GPU backend spreads it ([`gpu::SkyCapture`]).
    if let Some(cap) = w.sky_capture.as_mut() {
        cap.open_m3_per_cell = per_column;
        return;
    }
    let targets = sky_cell_bands(w, threads);
    let credited = credit_sky(w, &targets, per_column, threads);
    w.ledger.rain_in += credited;
}

pub fn evaporate(w: &mut World) {
    evaporate_with(w, 1);
}

/// [`evaporate`] with the draw split by column bands across `threads` ([`SKY_BAND`]): the
/// same water and ledger at every thread count.
pub fn evaporate_with(w: &mut World, threads: usize) {
    // Measurement only. An early return inside the phase skips `after`, and every early
    // return in these phases comes before any water has moved, so nothing is missed.
    #[cfg(feature = "profile")]
    let census = crate::profile::census::before(w, crate::profile::census::Tag::Evaporate);
    crate::voxel_phase!(Evaporate, {
        // The closed budget's air has a humidity: evaporation falls to nothing as it
        // saturates and follows what the warmer or cooler air can take
        // (`crate::weather::evaporation_scale`). The open budget has no air to fill.
        let air = if w.config.closed_water_budget {
            crate::weather::evaporation_scale(&w.config.climate, w.rh(), w.weather.temp_c)
        } else {
            1.0
        };
        // A near sun dries harder under either budget (SEASONS-YEAR, `World::life_heat`: 1 at
        // a heat effect of 0).
        let scale = air * w.life_heat();
        let per_column = w.config.evaporation_m_per_s * DT * w.config.cell_area() * scale;
        if per_column <= 0.0 {
            return;
        }
        let top = sky_tops_on(w, threads);
        let mut debited = 0.0;
        // Sleeping columns (SLEEPING-WATER): what each column's draw took off its surface
        // cell, in cells, and whether it was the whole draw (the cell kept water).
        let sleeping = w.config.water_sleep.enabled && w.water_sleep.state.any_asleep();
        let mut drawn: Vec<(f64, bool)> = if sleeping { vec![(0.0, false); top.len()] } else { Vec::new() };
        // By column bands ([`on_sky_water`]); each band's draws come back in column order
        // and are summed here, in the order the one loop summed them.
        let plane = top.len();
        let mut drawn_bands: Vec<&mut [(f64, bool)]> = drawn.chunks_mut(SKY_BAND).collect();
        drawn_bands.resize_with(plane.div_ceil(SKY_BAND), Default::default);
        let aux: Vec<_> = top.chunks(SKY_BAND).zip(drawn_bands).collect();
        let banded = on_sky_water(["evaporate bands", "evaporate pass"], w, threads, aux, |sky, cols, masks, (top, drawn), delta| {
            let mut taken = Vec::new();
            for (k, &t) in top.iter().enumerate() {
                if t == u32::MAX {
                    continue;
                }
                let i = t as usize * sky.plane + cols.start + k;
                let before = sky.get(i);
                taken.push(sky.take(masks, cols.start, delta, i, per_column));
                if let Some(d) = drawn.get_mut(k) {
                    let after = sky.get(i);
                    *d = (before - after, after > 0.0);
                }
            }
            taken
        });
        match banded {
            Some(bands) => {
                for t in bands.iter().flatten() {
                    debited += t;
                }
            }
            None => {
                for col in 0..top.len() {
                    if let Some(i) = open_water_at(w, col, top[col]) {
                        let before = w.free[i];
                        debited += take_free(w, i, per_column);
                        if sleeping {
                            drawn[col] = (before - w.free[i], w.free[i] > 0.0);
                        }
                    }
                }
            }
        }
        if sleeping {
            if w.water_sleep.force_written {
                uniform_draw(w, &drawn);
            } else {
                uniform_draw_on(w, &drawn, threads);
            }
        }
        w.ledger.evaporation_out += debited;
        release(w, debited);
    });
    #[cfg(feature = "profile")]
    crate::profile::census::after(w, census);
}

/// **Uniform evaporation keeps a sleeping lake asleep** (SLEEPING-WATER): a level surface
/// drawn down by the same amount everywhere stays level, so an asleep column's rest is not
/// broken by its own draw when it and every wet neighbour column took the whole draw this
/// tick. Its sleep anchor moves by what it lost and it sleeps on. Anywhere else — a
/// neighbour under a roof, a draw that emptied a cell — the loss counts against the anchor
/// like any other change and wakes the column once it passes `eps`. A neighbour that just
/// dried is still part of that comparison, even though its wet mask is now empty. `drawn` is per column
/// `(cells taken off the surface cell, whether that was the whole draw)`.
fn uniform_draw(w: &mut World, drawn: &[(f64, bool)]) {
    let grid = w.config.water_grid();
    let words = grid.mask_words();
    let Some(masks) = w.wet.columns() else {
        return;
    };
    let wet = |col: usize| masks[col * words..(col + 1) * words].iter().any(|&m| m != 0);
    let state = &mut w.water_sleep.state;
    for col in 0..drawn.len() {
        let (taken, whole) = drawn[col];
        if !whole || taken <= 0.0 || !state.is_asleep(col) {
            continue;
        }
        if grid.neighbours(col).iter().all(|&n| {
            n == cubarium_rules::water::NONE || drawn[n].1 || (!wet(n) && drawn[n].0 == 0.0)
        }) {
            state.discount(col, taken);
        }
    }
}

/// Every column reads the completed draw, including neighbours in the next band.
/// Only its own anchor and cached surface can change.
fn uniform_draw_on(w: &mut World, drawn: &[(f64, bool)], threads: usize) {
    let grid = w.config.water_grid();
    let Some(masks) = w.wet.columns() else { return };
    let draw = |col: usize| {
        let (taken, whole) = drawn[col];
        if !whole || taken <= 0.0 { return None; }
        let level = grid.neighbours(col).iter().all(|&n| {
            n == cubarium_rules::water::NONE || drawn[n].1 ||
                (drawn[n].0 == 0.0 && grid.column(masks, n).iter().all(|&word| word == 0))
        });
        level.then_some(taken)
    };
    let marks = w.free.journal().marks();
    w.water_sleep.draw_reads += with_exec(grid.plane(), threads, |exec| {
        w.water_sleep.state.discount_draws(&exec, &w.free, marks, w.config.water_sleep.eps, draw)
    });
}

/// What one tick of the closed budget's rain put down ([`deliver_sky`]).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Fell {
    /// The running event's share, cubic metres.
    pub event_m3: f64,
    /// The cloud stage's own rain, cubic metres, and that as a rate over the sky-open
    /// cells, metres per second.
    pub cloud_m3: f64,
    pub cloud_m_per_s: f64,
}

/// One tick of the closed budget's rain out of the sky: the running event's at
/// `event_rate_m_per_s`, and `cloud_m3` of the cloud stage's own rain (CORE-SEASON). Reserve,
/// spread evenly over every sky-exposed cell, refund what the world refused. Returns what
/// actually fell of each; zero when there is no sky, no store, or no room (a brim-full
/// world), which ends the event.
///
/// The cloud's own rain comes out of the cloud store; the event's out of what cloud is left,
/// then the vapour (a storm rains what the air carries). With no cloud this is the event's
/// rain out of the vapour alone, exactly as before the stage.
///
/// The volume is reserved *before* it is distributed — withdrawn from the store, then
/// spread, with whatever a full cell refuses refunded in the same call
/// (`design/terrain-and-ecosystem-proposal-2026-09-16.md`, "reserve water before
/// distributing a rain event"). Spatially uniform; choosing *where* it rains is route
/// C's job, not this store's.
#[cfg(test)]
pub(crate) fn deliver_sky(w: &mut World, event_rate_m_per_s: f64, cloud_m3: f64) -> Fell {
    deliver_sky_on(w, event_rate_m_per_s, cloud_m3, 1)
}

/// [`deliver_sky`] with the credit split by column bands across `threads` ([`credit_sky`]).
pub(crate) fn deliver_sky_on(w: &mut World, event_rate_m_per_s: f64, cloud_m3: f64, threads: usize) -> Fell {
    {
        let per_column = event_rate_m_per_s.max(0.0) * DT * w.config.cell_area();
        let cloud_m3 = cloud_m3.max(0.0);
        if !(per_column > 0.0) && !(cloud_m3 > 0.0) {
            return Fell::default();
        }
        // On the device route only the count enters the reservation. A column with
        // a void, non-full ceiling has a target somewhere in its sky run, even if
        // the first cell with room is the ceiling itself.
        let (targets, n_targets) = if w.sky_capture.is_some() {
            let plane = w.config.water_grid().plane();
            let ceiling = (w.config.height as usize - 1) * plane;
            let count = w.material[ceiling..].iter().zip(&w.free[ceiling..])
                .filter(|(m, f)| !m.is_solid() && **f < 1.0).count();
            (Vec::new(), count)
        } else {
            let targets = sky_cell_bands(w, threads);
            let count = targets.iter().map(Vec::len).sum();
            (targets, count)
        };
        if n_targets == 0 {
            return Fell::default();
        }

        // Reserve first: the volume leaves the store before a drop of it is placed.
        let own = cloud_m3.min(w.cloud_m3);
        let event_m3 = per_column * n_targets as f64;
        let event_cloud = event_m3.min(w.cloud_m3 - own);
        let event_vapour = (event_m3 - event_cloud).min(w.atmosphere_m3);
        let from_cloud = own + event_cloud;
        let reserved = from_cloud + event_vapour;
        if reserved <= 0.0 {
            return Fell::default();
        }
        w.cloud_m3 -= from_cloud;
        w.atmosphere_m3 -= event_vapour;
        w.ledger.atmosphere_out += reserved;
        w.ledger.cloud_rain += from_cloud;

        // GPU-WATER-D: the GPU backend spreads the reservation over the sky cells and refunds
        // what they refused at its readback ([`gpu::SkyCapture`]); until then it reads as fallen.
        if let Some(cap) = w.sky_capture.as_mut() {
            cap.reserved_m3 += reserved;
            cap.from_cloud_m3 += from_cloud;
            let event_fell = if from_cloud > 0.0 { event_cloud + event_vapour } else { reserved };
            let sky_m2 = n_targets as f64 * w.config.cell_area();
            return Fell {
                event_m3: event_fell,
                cloud_m3: own,
                cloud_m_per_s: own / (DT * sky_m2),
            };
        }

        let mut left = reserved;
        let mut credited = 0.0;
        for _ in 0..4 {
            let share = left / n_targets as f64;
            if share <= 0.0 {
                break;
            }
            let taken = credit_sky(w, &targets, share, threads);
            credited += taken;
            left -= taken;
            if taken <= 0.0 || left <= 1e-15 {
                break;
            }
        }
        w.ledger.rain_in += credited;
        // Refund what the world refused, so the reservation never invents or loses water:
        // to each store its share.
        let refund = reserved - credited;
        let kept = if reserved > 0.0 { credited / reserved } else { 0.0 };
        if refund > 0.0 {
            let to_cloud = if from_cloud > 0.0 { refund * (from_cloud / reserved) } else { 0.0 };
            w.cloud_m3 += to_cloud;
            w.ledger.cloud_rain -= to_cloud;
            w.atmosphere_m3 += refund - to_cloud;
            w.ledger.atmosphere_out -= refund;
        }
        let event_fell = if from_cloud > 0.0 { (event_cloud + event_vapour) * kept } else { credited };
        let cloud_fell = own * kept;
        let sky_m2 = n_targets as f64 * w.config.cell_area();
        Fell {
            event_m3: event_fell,
            cloud_m3: cloud_fell,
            cloud_m_per_s: cloud_fell / (DT * sky_m2),
        }
    }
}

/// The column a lightning strike hits: of [`crate::weather::STRIKE_COLUMNS`] sky-open
/// columns picked by `picks` (uniform draws), the one whose sky cell stands highest —
/// so tall things get hit. `(x, z)`, or `None` with no sky at all.
pub(crate) fn strike_column(w: &mut World, picks: &[f64]) -> Option<(u32, u32)> {
    let cells = sky_cells(w);
    if cells.is_empty() {
        return None;
    }
    let plane = w.config.width as usize * w.config.depth as usize;
    let i = picks
        .iter()
        .map(|&u| cells[((u * cells.len() as f64) as usize).min(cells.len() - 1)])
        .max_by_key(|&i| i / plane)?;
    let (x, _, z) = w.config.coords(i);
    Some((x, z))
}

/// Every void cell hands what it can to the void cell below. Purely vertical, so no
/// horizontal direction is picked; a column compacts by one cell per substep.
///
/// Over a **snapshot of the wet cells taken at the start of this call**, bottom-up in each
/// column (`cubarium_rules::water::column::fall`). The snapshot is what keeps the rule: a
/// cell wetted by a transfer from the cell above it is **not** in the snapshot, so it does
/// not carry that arrival farther down in the same call, while a wet cell above still gets
/// its own turn later and makes room. Every move is inside one column, so the columns are
/// independent and split across `threads` ([`exchange`] says how the pool is chosen); the
/// old walk of the whole ascending wet set visited each column's rows in this same order
/// (`design/handoffs/voxel-sparse-fall-2026-09-18.md`).
pub fn fall(w: &mut World, threads: usize) {
    #[cfg(feature = "profile")]
    let census = crate::profile::census::before(w, crate::profile::census::Tag::Fall);
    crate::voxel_phase!(Fall, {
        let dt = DT;
        fall_phase(w, threads, dt);
    });
    #[cfg(feature = "profile")]
    crate::profile::census::after(w, census);
}

// ---------------------------------------------------------------- the column phases

/// Every material, in the order of its discriminant: what [`grounds`] is indexed by.
const MATERIALS: [Material; 10] = Material::ALL;
const _: () = {
    assert!(Material::Air as usize == 0 && Material::Bedrock as usize == 1);
    assert!(Material::Rock as usize == 2 && Material::Soil as usize == 3);
    assert!(Material::StoneWall as usize == 4 && Material::Door as usize == 5);
    assert!(Material::TimberWall as usize == 6 && Material::EarthWall as usize == 7);
    assert!(Material::DirtPile as usize == 8 && Material::Liner as usize == 9);
};

/// What the column phases read about each material, with every flux over `dt`: the
/// per-column rules' view of [`Material`] and [`pore_flux_m3`].
fn grounds(c: &Config, dt: f64) -> [Ground; 10] {
    MATERIALS.map(|m| Ground {
        solid: m.is_solid(),
        bedrock: m == Material::Bedrock,
        capacity: c.materials.pore_capacity(m),
        permeable: c.materials.permeability_per_s(m) > 0.0,
        field_capacity: c.materials.field_capacity(m),
        flux: pore_flux_m3(m, c, dt),
    })
}

/// **The serial threshold**: a world with fewer columns (`width × depth`) than this runs
/// every water phase on the calling thread whatever `threads` says, because below it the
/// pool's hand-off costs more than the columns it splits.
///
/// **Placeholder**, measured once on the desktop (7 workers on 8 cores, slices of the
/// `small` ring after a rain pulse, 2026-09-24): at 192 columns the pool's water tick was
/// 26 % slower than one thread's, at 384 columns 28 % faster, at 768 twice as fast. 512
/// leaves room for the board's slower wake-ups; every preset is at least 3,072 columns.
#[cfg_attr(not(feature = "parallel"), allow(dead_code))]
const SERIAL_BELOW_COLUMNS: usize = 512;

/// Whether `threads` put a world `plane` columns wide on the pool.
#[cfg(feature = "parallel")]
#[inline]
fn pooled(plane: usize, threads: usize) -> bool {
    threads > 1 && plane >= SERIAL_BELOW_COLUMNS
}

/// `f` with where the column phases run: the process's pool of `threads` workers
/// ([`cubarium_rules::water::host::pool`]) when [`pooled`], else the calling thread.
fn with_exec<R>(plane: usize, threads: usize, f: impl FnOnce(Exec<'_>) -> R) -> R {
    #[cfg(feature = "parallel")]
    if pooled(plane, threads) {
        let pool = cubarium_rules::water::host::pool(threads);
        return f(Exec::on(&pool));
    }
    let _ = (plane, threads);
    f(Exec::serial())
}

/// [`fall`] through `cubarium_rules::water::host` on `threads` ([`with_exec`]), with
/// contiguous words for every column at every height: free water and its wet set alone.
fn fall_phase(w: &mut World, threads: usize, dt: f64) {
    ensure_sets(w);
    // A caller can run consecutive falls without an exchange. Rediscover those writes.
    w.free.take_after_fall();
    let sleeping = sleep_begin(w);
    let grid = w.config.water_grid();
    let plane = grid.plane();
    let table = grounds(&w.config, dt);
    let voxel = w.config.voxel_volume();
    let sp = sleep_params(&w.config);
    let World {
        material,
        free,
        wet,
        water_sleep,
        ..
    } = w;
    let material: &[Material] = material;
    let ground = |i: usize| table[material[i] as usize];
    let view = if sleeping { water_sleep.state.fall_view(&sp) } else { None };
    let (free, marks) = free.split_mut();
    let (delta, woken, drifted, reads) = with_exec(plane, threads, |exec| {
        host::fall_free_counted(
            exec,
            grid,
            voxel,
            free,
            wet.columns_mut().expect("water sets use column masks"),
            &ground,
            view,
            marks,
        )
    });
    wet.adjust(delta);
    if sleeping {
        let masks = w.wet.columns().expect("water sets use column masks");
        let state = &mut w.water_sleep.state;
        let phase = (state.stats.substeps % 4) as usize;
        state.work.fill_reads[phase] = reads + std::mem::take(&mut w.water_sleep.draw_reads);
        state.work.pools_shared[phase] = 0;
        let faces = w.config.pipes.enabled.then(|| (&w.pipe_flow.x[..], &w.pipe_flow.z[..]));
        with_exec(plane, threads, |exec| {
            if grid.mask_words() == 1 {
                state.after_fall_with_faces(&exec, grid, cubarium_rules::water::One, masks, &woken, &drifted, faces);
            } else {
                let layout = cubarium_rules::water::Stride(grid.mask_words());
                state.after_fall_with_faces(&exec, grid, layout, masks, &woken, &drifted, faces);
            }
        });
        w.free.watch_after_fall();
        w.water_sleep.checked = true;
        w.water_sleep.threads = threads;
    }
}

/// The solver's sleep history and the fall-to-exchange handoff.
#[derive(Clone, Default)]
pub(crate) struct SleepCache {
    pub(crate) state: cubarium_rules::water::sleep::Sleep,
    seen: Option<u64>,
    force_written: bool,
    draw_reads: u64,
    checked: bool,
    /// The fall's thread count, which the exchange's bookkeeping after it runs on.
    threads: usize,
}

/// Wake the sleeping water column of cell `i` and its four neighbours before the next fall: a
/// terrain change the solidity record does not carry (a solid-to-solid soil edit).
pub(crate) fn wake_column(w: &mut World, i: usize) {
    let grid = w.config.water_grid();
    w.water_sleep.wake_column(grid, i % grid.plane());
}

impl World {
    pub(crate) fn sleep_history(&self) -> Option<cubarium_rules::water::sleep::History> {
        self.water_sleep.state.history(self.water_sleep.seen)
    }

    pub(crate) fn restore_sleep_history(&mut self, history: cubarium_rules::water::sleep::History) -> anyhow::Result<()> {
        self.water_sleep.seen = history.passage_revision;
        self.water_sleep.state = history.restore(self.config.water_grid().plane(), self.config.height)
            .map_err(anyhow::Error::msg)?;
        Ok(())
    }

    /// Fill reads and pool reductions in the last four substeps.
    pub fn water_sleep_work(&self) -> cubarium_rules::water::sleep::SleepWork {
        self.water_sleep.state.work
    }

    /// Select the CPU column traversal for comparison runs.
    pub fn force_water_plane(&mut self, force: bool) {
        self.water_sleep.state.force_plane(force);
    }

    /// Reference path for comparing sleep checks against a full read of every sleeper.
    pub fn force_water_written(&mut self, force: bool) {
        self.water_sleep.force_written = force;
        self.free.track_sleep(force);
    }
}

impl SleepCache {
    fn wake_column(&mut self, grid: cubarium_rules::water::Grid, col: usize) {
        self.state.wake(col);
        for n in grid.neighbours(col) {
            if n != cubarium_rules::water::NONE {
                self.state.wake(n);
            }
        }
    }
}

impl PartialEq for SleepCache {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl std::fmt::Debug for SleepCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "SleepCache({:?})", self.state.stats)
    }
}

fn sleep_params(c: &Config) -> cubarium_rules::water::sleep::SleepParams {
    cubarium_rules::water::sleep::SleepParams {
        eps: c.water_sleep.eps,
        rest_substeps: c.water_sleep.rest_substeps.max(1),
        // Pools share over the pipes' sky-open stacks: without the pipes, none.
        pool_wake: if c.pipes.enabled { c.water_sleep.pool_wake_cells } else { 0.0 },
        edge_head: c.water_sleep.still_head_cells * c.water_sleep.wake_factor.max(1.0),
    }
}

/// **The sleeping columns' start of a substep, before its fall** (SLEEPING-WATER): wake the
/// columns of any solidity flip since the last substep and their neighbours (every column when
/// the edit log cannot say which), plus queued floor-material changes and other host wakes.
/// Returns whether the fall and the next exchange sleep; with the switch off it wakes
/// everything and returns `false`.
fn sleep_begin(w: &mut World) -> bool {
    let cache = &mut w.water_sleep;
    cache.checked = false;
    if !w.config.water_sleep.enabled {
        if cache.state.any_asleep() {
            cache.state.reset();
        }
        return false;
    }
    let grid = w.config.water_grid();
    let plane = grid.plane();
    cache.state.ensure(plane);
    w.free.track_sleep(cache.force_written);
    let version = w.solid_log.version();
    if cache.seen != Some(version) {
        match cache.seen.and_then(|seen| w.solid_log.since(seen)) {
            // The edited column and its neighbours: an edit changes the room a neighbour's
            // proposal could find, and what a dry neighbour's floor offers.
            Some(cells) => {
                for i in cells {
                    cache.wake_column(grid, i % plane);
                }
            }
            None => cache.state.reset(),
        }
        cache.seen = Some(version);
    }
    if w.wet.columns().is_none() {
        cache.state.reset();
        return false;
    }
    cache.state.begin(plane);
    true
}

/// The water table: the aquifer and the world exchanging water according to head.
///
/// `Config::aquifer_head_m` turns the aquifer store into a level above `y = 0`, and that
/// level is a real boundary rather than just the spring's drive:
///
/// 1. **The saturated zone, by rule** (WATER-TABLE (a), 2026-10-18). Every permeable voxel
///    whose centre lies at or below the table is saturated: the rows the table has reached
///    ([`crate::soil::Soil::sat_rows`]) hold full pore stores without per-step refilling.
///    Water moves only when the head **crosses** a row:
///    - **rising** over a row, every permeable cell in it is topped up to full out of the
///      aquifer at once — exactly its pore room, in index order, so a stock too small for
///      the whole row fills its first cells and leaves the row outside the zone until the
///      aquifer can pay;
///    - **falling** below a row moves nothing at the crossing: the row simply leaves the
///      zone, and from the next step `drain` lets its cells down to their field capacity,
///      into the aquifer under them — the same path the old per-step fill left them to.
///
///    A root drinking inside the zone draws on the aquifer (see [`take_root_water`]) and a
///    terrain edit that makes a permeable cell there fills it from the aquifer, so the
///    band's cells stay full without the band ever being walked.
/// 2. **Seepage.** A void voxel the table reaches, standing on a permeable voxel that is
///    itself saturated, takes free water from the aquifer up to the table's own level
///    inside that cell — `clamp((table - y * voxel_m) / voxel_m, 0, 1)` of the cell — at
///    the *support's* permeability rate, because the water has to come up through it.
///    Seepage never lifts a free surface above the table, and a cell already at or above
///    it takes nothing: from there the path back down is the ordinary
///    infiltrate-then-drain. Only the void cells over permeable ground can seep, so the
///    phase walks a cached list of them ([`SeepSites`]) rather than every cell under the
///    head.
///
/// Both directions are internal transfers between the aquifer and a voxel, so the ledger
/// has nothing to say about them and the conservation residual must not move. The table
/// is read once per step and held fixed for the whole of it; within a step the top-up and
/// the seepage run in index order, which is also the order a scarce stock is shared in.
///
/// The named spring is untouched and still one cell with its own conductance: it is the
/// world's one *feature*, while this is the ambient boundary the whole world sits on.
pub fn water_table(w: &mut World, threads: usize) {
    water_table_over(w, threads, 1);
}

/// [`water_table`] as one step covering `steps` water steps' time (the slow water clock,
/// [`slow_phases`]): the seepage at `steps` times its per-step volume, each site still
/// capped at the table's level.
pub fn water_table_over(w: &mut World, threads: usize, steps: u32) {
    // Measurement only; an early return skips `after` before anything has moved.
    #[cfg(feature = "profile")]
    let census = crate::profile::census::before(w, crate::profile::census::Tag::WaterTable);
    crate::voxel_phase!(WaterTable, {
        // Serial: the step touches the rows the head crossed and the seep sites under it,
        // never the band, so there is nothing worth a pool.
        let _ = threads;
        ensure_sets(w);
        let table = w.config.aquifer_head_m(w.aquifer_m3);
        let height = w.config.height as usize;
        let t = Table::new(table, w.config.voxel_m, height);
        let band = if table > 0.0 { t.band as u32 } else { 0 };
        let mats = w.config.materials;
        // A fall: the rows above the head leave the zone, and drainage takes them from here.
        w.soil.lower_sat_rows(&mats, band);
        if !(table > 0.0) {
            return;
        }
        #[cfg(feature = "profile")]
        crate::profile::add(
            crate::profile::Count::WaterTableCells,
            u64::from(band - w.soil.sat_rows) * u64::from(w.config.depth) * u64::from(w.config.width),
        );
        // What the aquifer gives up is accumulated and debited once: subtracting a
        // microlitre from a store of tens of cubic metres forty thousand times is forty
        // thousand roundings against the store's own ulp; one subtraction is one.
        let charged = w.aquifer_m3;
        let mut taken = 0.0;
        while w.soil.sat_rows < band {
            let (got, whole) = w.soil.raise_sat_row(&mats, charged - taken);
            taken += got;
            if !whole {
                break;
            }
        }
        taken += seep(w, &t, charged - taken, w.water_dt() * f64::from(steps.max(1)));
        w.aquifer_m3 = (charged - taken).max(0.0);
    });
    #[cfg(feature = "profile")]
    crate::profile::census::after(w, census);
}

/// The seepage half of [`water_table`] over the seep sites under the table's seep rows, in
/// index order, out of `budget` m³. Returns what it took.
fn seep(w: &mut World, t: &Table, budget: f64, dt: f64) -> f64 {
    let plane = w.config.width as usize * w.config.depth as usize;
    let height = w.config.height as usize;
    let sites = std::mem::take(&mut w.seep_sites);
    let sites = sites.ensure(w);
    // Sites are in index order, so those under the seep rows are a prefix.
    let end = sites.cells.partition_point(|&i| (i as usize) < t.seep_top * plane);
    let voxel = w.config.voxel_volume();
    let mats = w.config.materials;
    let mut taken = 0.0;
    for &i in &sites.cells[..end] {
        let i = i as usize;
        let y = i / plane;
        let level = t.level(y);
        // A cell already at the table's level takes nothing; only a surface seeps (a cell
        // with water standing over it is under that water's own pressure); and only
        // saturated ground under it seeps (unsaturated soil takes the water itself).
        if w.free[i] >= level {
            continue;
        }
        if y + 1 < height {
            let above = i + plane;
            if !w.material[above].is_solid() && w.free[above] > 1e-9 {
                continue;
            }
        }
        if w.soil.fill(&mats, i % plane, (y - 1) as u32) < 1.0 - 1e-9 {
            continue;
        }
        let support = w.material[i - plane];
        let room = (level - w.free[i]) * voxel;
        let want = pore_flux_m3(support, &w.config, dt).min(room).max(0.0);
        let want = want.min((budget - taken).max(0.0));
        if want > 0.0 {
            taken += add_free(w, i, want);
        }
    }
    w.seep_sites = sites;
    taken
}

/// **A cache, not state**: every cell the water table can seep into — a void cell at row 1
/// or above whose cell below is porous and permeable — in index order, for the terrain
/// version it was read at. Not serialized; a clone keeps it (a clone shares the terrain),
/// and every direct write of `material` ends in [`World::rebuild_active_sets`], which
/// empties it.
#[derive(Clone, Default)]
pub(crate) struct SeepSites {
    version: Option<u64>,
    cells: Vec<u32>,
}

impl SeepSites {
    /// This cache, rebuilt first if the terrain has moved since it was read.
    fn ensure(mut self, w: &World) -> SeepSites {
        if self.version == Some(w.terrain_version) {
            return self;
        }
        let plane = w.config.width as usize * w.config.depth as usize;
        let m = &w.config.materials;
        let site = |i: usize| {
            let below = w.material[i - plane];
            !w.material[i].is_solid() && m.pore_capacity(below) > 0.0 && m.permeability_per_s(below) > 0.0
        };
        // TERRAIN-EDITS: an edit decides only its own cell and the one over it.
        if let Some(edits) = self.version.and_then(|v| w.solid_log.edits_since(v, w.terrain_version)) {
            crate::voxel_reader!(SeepSites);
            let mut near: Vec<u32> = edits
                .flat_map(|e| [e.cell as usize, e.cell as usize + plane])
                .filter(|&i| i >= plane && i < w.material.len())
                .map(|i| i as u32)
                .collect();
            near.sort_unstable();
            near.dedup();
            let mut out = Vec::with_capacity(self.cells.len() + near.len());
            let mut k = 0;
            for &c in &self.cells {
                while k < near.len() && near[k] < c {
                    if site(near[k] as usize) {
                        out.push(near[k]);
                    }
                    k += 1;
                }
                if k < near.len() && near[k] == c {
                    k += 1;
                    if !site(c as usize) {
                        continue;
                    }
                }
                out.push(c);
            }
            out.extend(near[k..].iter().copied().filter(|&c| site(c as usize)));
            self.cells = out;
            self.version = Some(w.terrain_version);
            return self;
        }
        crate::voxel_reader!(SeepSites, whole);
        self.cells.clear();
        for i in plane..w.material.len() {
            let below = w.material[i - plane];
            if !w.material[i].is_solid()
                && m.pore_capacity(below) > 0.0
                && m.permeability_per_s(below) > 0.0
            {
                self.cells.push(i as u32);
            }
        }
        self.version = Some(w.terrain_version);
        self
    }
}

/// A cache compares equal whatever it holds.
impl PartialEq for SeepSites {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl std::fmt::Debug for SeepSites {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SeepSites")
    }
}

/// **A root's withdrawal from one cell** ([`Command::WithdrawPore`], [`World::withdraw_pores`]):
/// at most `volume` m³ out of the soil bucket the cell lies in ([`crate::soil`]), capped by
/// that bucket's water. A bucket is well mixed, so a root reaching any of its rows draws on
/// all of it: the cap is the bucket, not the row's share, which is what lets the plant
/// layer's per-cell plan (each cell bounded by its own share above the wilting point before
/// anything is withdrawn) come out the same in any order. With the default layering the top
/// two buckets are single rows, so there the cap is the cell's own water as it always was.
/// Inside the saturated zone the water comes out of the aquifer, which is what holds those
/// rows full by rule, and the row stays full; only what the aquifer cannot pay comes out of
/// the soil, and then the zone falls to that row first. Returns what moved.
pub(crate) fn take_root_water(w: &mut World, i: usize, volume: f64) -> f64 {
    let mut drawn = 0.0;
    let got = take_root_water_held(w, i, volume, &mut drawn);
    w.aquifer_m3 -= drawn;
    got
}

/// [`take_root_water`] with the aquifer's part held back: what this cell draws from the
/// aquifer is added to `drawn` (what the caller has drawn so far and will debit once,
/// [`withdraw_pores`]) instead of coming off [`World::aquifer_m3`], and the aquifer reads
/// as `aquifer_m3 - drawn` for the cap.
fn take_root_water_held(w: &mut World, i: usize, volume: f64, drawn: &mut f64) -> f64 {
    if !(volume > 0.0) {
        return 0.0;
    }
    let plane = w.config.width as usize * w.config.depth as usize;
    let (col, y) = (i % plane, (i / plane) as u32);
    let mats = w.config.materials;
    let Some(r) = w.soil.locate(w.soil.soil_col(col), y) else {
        return 0.0;
    };
    let unit = mats.pore_capacity(w.soil.run(r).material) * w.config.voxel_volume();
    let mut from_aquifer = 0.0;
    let mut want = volume;
    if w.soil.row_slot(&mats, r, y) == crate::soil::RowSlot::Saturated {
        let cap = volume.min(unit);
        from_aquifer = cap.min((w.aquifer_m3 - *drawn).max(0.0));
        *drawn += from_aquifer;
        want = cap - from_aquifer;
        if want <= 0.0 {
            return from_aquifer;
        }
        // The aquifer is short: the zone falls to this row, and the rest comes out of the
        // row's own water.
        w.soil.lower_sat_rows(&mats, y);
    }
    let crate::soil::RowSlot::Layer { k, .. } = w.soil.row_slot(&mats, r, y) else {
        return from_aquifer;
    };
    from_aquifer + w.soil.take(&mats, r, k, want)
}

/// Scratch buffers for [`exchange`], reused for the life of the thread so the phase
/// allocates nothing: four substeps a tick used to allocate and zero eight grid-sized
/// vectors each (`design/7_Research/voxel-tick-profile-2026-09-18.md`). Every entry is
/// written before it is read inside one call, so nothing here is state.
///
/// **Everything per cell is in the world's own index order** (`y`, then `z`, then `x`),
/// and the active set is walked ascending, so the phase reads `free`, `material` and these
/// buffers front to back. The column-major layout that existed to hand a parallel scan
/// disjoint spans is gone with that scan (package PA, 2026-09-22: the pool sat on the
/// board's little cores at an IPC of 0.1 and the scan was 1.7 ms of the tick).
#[cfg(test)]
#[derive(Default)]
struct Scratch {
    /// A wet cell's head, in cell units: the surface of the full stack it sits at the foot
    /// of (package H, [`scan_column`]) — its own `y + free` if it is not full. Valid
    /// for the wet cells of this substep's active columns.
    head: Vec<f64>,
    /// Dense reference only: for every non-solid cell of
    /// an active column, the lowest cell **at or above** it, inside its own void run, that
    /// still has room — where a push against this cell actually displaces water to.
    /// `u32::MAX` when the run is full to its ceiling. The value is a world cell index.
    room_target: Vec<u32>,
    /// Dense fallback only: the top cell of each non-solid cell's own void run, where a
    /// displacement stops. A world cell index.
    run_top: Vec<u32>,
    /// One cell's offers this pass, `(destination, volume)`, before the giver's own stock
    /// scales them.
    offers: Vec<(usize, f64)>,
    /// Package P: every giver's offers this substep, `(destination, volume, face)` with
    /// face 0-3 horizontal and 4 down, kept until its stack's totals are known; and the
    /// givers themselves, in the active set's order.
    offer_list: Vec<(u32, f64, u8)>,
    givers: Vec<Giver>,
    /// Package P: each wet cell's stack this substep (an index into `stacks`), and each
    /// stack's per-face totals.
    stack_of: Vec<u32>,
    stacks: Vec<StackFaces>,
    /// The **driving** head: a cell's own surface head, raised to the highest head that
    /// reaches it through submerged water. A giver pushes with its `drive`; a receiver
    /// resists with its own `head`, because what a neighbour presents to the water arriving
    /// is its surface level and not the pressure passing through it.
    drive: Vec<f64>,
    /// The next `drive` while the current one is read: the propagation is Jacobi, two
    /// buffers, so it does not depend on the order the set is walked in.
    drive_next: Vec<f64>,
    /// The wet cells at the start of the substep, **ascending**, copied so the sets may be
    /// edited while the flux is applied; `rows` holds each one's `y`, found by walking the
    /// ascending list rather than by dividing.
    active: Vec<usize>,
    rows: Vec<u32>,
    /// The bitmap [`crate::sparse::CellSet::sorted_into`] sorts through; all zero between
    /// calls.
    bits: Vec<u64>,
    /// The **full** cells of the active set, as positions in `active`: the submerged ones,
    /// which are the only cells that carry another column's head.
    full: Vec<u32>,
    /// Columns holding or neighbouring water, deduplicated by `col_stamp`.
    columns: Vec<usize>,
    col_stamp: Vec<u32>,
    /// Cells named by an edge, deduplicated by `touch_stamp`.
    touched: Vec<usize>,
    touch_stamp: Vec<u32>,
    stamp: u32,
    /// The proposals: from, to, and the volume in cell units.
    edges: Vec<(u32, u32, f64)>,
    /// Per-cell accumulators: what was proposed into a cell, the fraction of it the cell
    /// accepts, and the net change applied at the end.
    proposed_in: Vec<f64>,
    accept: Vec<f64>,
    delta: Vec<f64>,
    /// Per column: its four horizontal neighbours' columns in the exchange's face order
    /// — `x - 1`, `x + 1`, `z - 1`, `z + 1` — with `u32::MAX` past a ring's `z` wall. The same
    /// row's neighbour cell is `y * plane + nbr[col][k]`: no `coords`, no `rem_euclid`.
    nbr: Vec<[u32; 4]>,
    nbr_wrap: Option<cubarium_rules::wrap::Wrap>,
    /// Measurement only: the substep's stamp on every cell an edge actually moved water
    /// into or out of, for the census's no-edge count.
    #[cfg(feature = "profile")]
    moved_stamp: Vec<u32>,
}

#[cfg(test)]
impl Scratch {
    fn ensure(&mut self, n: usize, plane: usize, wrap: cubarium_rules::wrap::Wrap) {
        if self.head.len() != n {
            self.head = vec![0.0; n];
            self.drive = vec![0.0; n];
            self.drive_next = vec![0.0; n];
            self.room_target = vec![u32::MAX; n];
            self.run_top = vec![u32::MAX; n];
            self.stack_of = vec![0; n];
            self.touch_stamp = vec![0; n];
            self.proposed_in = vec![0.0; n];
            self.accept = vec![0.0; n];
            self.delta = vec![0.0; n];
            #[cfg(feature = "profile")]
            {
                self.moved_stamp = vec![0; n];
            }
            self.stamp = 0;
        }
        if self.col_stamp.len() != plane {
            self.col_stamp = vec![0; plane];
            self.stamp = 0;
        }
        if self.nbr_wrap != Some(wrap) {
            self.nbr = neighbour_columns(wrap);
            self.nbr_wrap = Some(wrap);
        }
    }

    /// Bytes of buffer held (capacity), for [`ExchangeScratch::bytes`].
    fn bytes(&self) -> usize {
        use std::mem::size_of;
        8 * (self.head.capacity()
            + self.drive.capacity()
            + self.drive_next.capacity()
            + self.proposed_in.capacity()
            + self.accept.capacity()
            + self.delta.capacity())
            + 4 * (self.room_target.capacity()
                + self.run_top.capacity()
                + self.stack_of.capacity()
                + self.touch_stamp.capacity()
                + self.col_stamp.capacity()
                + self.full.capacity()
                + self.rows.capacity())
            + 8 * (self.active.capacity()
                + self.columns.capacity()
                + self.touched.capacity()
                + self.bits.capacity())
            + size_of::<(u32, u32, f64)>() * self.edges.capacity()
            + size_of::<(u32, f64, u8)>() * self.offer_list.capacity()
            + size_of::<Giver>() * self.givers.capacity()
            + size_of::<StackFaces>() * self.stacks.capacity()
            + size_of::<[u32; 4]>() * self.nbr.capacity()
    }

    /// A fresh stamp for this substep's dedup arrays, clearing them on the wrap.
    fn next_stamp(&mut self) {
        self.stamp = self.stamp.wrapping_add(1);
        if self.stamp == 0 {
            self.col_stamp.fill(0);
            self.touch_stamp.fill(0);
            #[cfg(feature = "profile")]
            self.moved_stamp.fill(0);
            self.stamp = 1;
        }
    }
}

/// One giver's offers in [`Scratch::offer_list`] (`start..end`), and what it placed across
/// each horizontal face and down, before its stack's cap and the Jacobi division.
#[cfg(test)]
struct Giver {
    i: u32,
    #[cfg(feature = "profile")]
    y: u32,
    stack: u32,
    start: u32,
    end: u32,
    have: f64,
    placed: [f64; 4],
    down: f64,
}

/// A **stack**'s offers across each horizontal face (package P): the sum over its rows and
/// the most any single row placed, and whether its bottom cell offers down out of it.
#[cfg(test)]
#[derive(Default)]
struct StackFaces {
    placed: [f64; 4],
    best: [f64; 4],
    down: bool,
}

/// **The exchange's working memory, owned by the world it serves** (terrain-first package,
/// 2026-10-08). It used to be per stepping thread (`thread_local!`) and was never freed: a
/// wide world's per-column scratch is several hundred megabytes of address space, and four
/// founding threads kept four of them for the life of the process. Now a world carries its
/// own, built on its first exchange and freed when it drops; a clone starts without one (a
/// probe settled on a clone builds its own and frees it with the probe).
///
/// Only the driver in use is kept: switching between the serial and the pooled driver drops
/// the other's buffers. **A cache, not state:** never serialized, and two worlds compare
/// equal whatever their scratch holds.
#[derive(Default)]
pub(crate) struct ExchangeScratch {
    /// The dense reference's buffers.
    #[cfg(test)]
    dense: Option<Box<Scratch>>,
    /// The per-column rule on the calling thread.
    serial: Option<Serial>,
    /// The per-column rule on the process's shared pool of the thread count it was last
    /// asked for; the pool itself is the process's, only the buffers are the world's.
    #[cfg(feature = "parallel")]
    parallel: Option<Parallel>,
    /// The virtual pipes' per-column buffers (PIPES).
    pipes: cubarium_rules::water::pipes::PipeScratch,
}

impl ExchangeScratch {
    /// Bytes of buffer this scratch holds (capacity, not use).
    pub(crate) fn bytes(&self) -> usize {
        #[cfg(test)]
        let dense = self.dense.as_ref().map_or(0, |d| d.bytes());
        #[cfg(not(test))]
        let dense = 0;
        let serial = self.serial.as_ref().map_or(0, Serial::scratch_bytes);
        #[cfg(feature = "parallel")]
        let parallel = self.parallel.as_ref().map_or(0, Parallel::scratch_bytes);
        #[cfg(not(feature = "parallel"))]
        let parallel = 0;
        dense + serial + parallel + self.pipes.bytes()
    }
}

impl Clone for ExchangeScratch {
    fn clone(&self) -> Self {
        ExchangeScratch::default()
    }
}

impl PartialEq for ExchangeScratch {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl std::fmt::Debug for ExchangeScratch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ExchangeScratch({} bytes)", self.bytes())
    }
}

/// Every column's four horizontal neighbour columns, in the exchange's face order: `x`
/// wraps, `z` wraps on a torus and stops at a ring's walls (`u32::MAX`). A column is
/// `z * width + x`.
#[cfg(test)]
fn neighbour_columns(wrap: cubarium_rules::wrap::Wrap) -> Vec<[u32; 4]> {
    (0..wrap.columns())
        .map(|col| wrap.neighbours4(col).map(|n| if n == cubarium_rules::wrap::NONE { u32::MAX } else { n as u32 }))
        .collect()
}

/// The `y` of every cell of an **ascending** index list, by walking the rows alongside it:
/// one comparison per cell and one addition per row instead of a division per cell.
#[cfg(test)]
fn rows_of(cells: &[usize], plane: usize, rows: &mut Vec<u32>) {
    rows.clear();
    let (mut y, mut end) = (0u32, plane);
    for &i in cells {
        while i >= end {
            end += plane;
            y += 1;
        }
        rows.push(y);
    }
}

/// **The free-water exchange:** virtual pipes on sky-open faces when enabled, followed
/// by the local exchange on the remaining faces. The local rule replaced the region solver.
///
/// In the local rule each substep every wet cell offers water to its four horizontal neighbours and to the
/// cell below, driven by the difference in **column head** — the surface level of the
/// packed full stack the cell sits at the foot of (`cubarium_rules::water::column_heads`): its own
/// `y + free` if it is not full. That one
/// definition is what carries pressure without any connectivity search: the bottom cell of
/// a deep column has its whole column's head, so it pushes hard sideways; a confined full cell in a
/// submerged gap has the head of the body it is part of and passes the push along; and a
/// dry cell's head is its own floor, so water runs into an empty neighbour and off a ledge.
///
/// A push against a **full** neighbour is not refused, it is **displaced**: the water
/// enters the lowest cell with room at or above that neighbour, inside the neighbour's own
/// void run. That is incompressibility, locally — pushing at the bottom of a submerged
/// column lifts its surface — and it is what makes a U-tube level and a roofed passage push
/// the far shaft up without anything ever flowing upward against its own head.
///
/// The flux across one face is `FLOW_PER_SUBSTEP * (head_here - head_there)`, capped three
/// ways: by the room at the destination, by what the giver holds (its proposals are scaled
/// down together if they ask for more), and by the destination's total acceptance (every
/// proposal into one cell is scaled by the same factor when they overfill it together).
/// Both ends of every proposal are read from the **old** water and the whole of it is
/// applied at the end, so no cell's result depends on the order the set was walked in
/// beyond the rounding of the per-cell sums; the rule walks column by column
/// (`cubarium_rules::water`), and on a pool a cell's incoming proposals are summed in
/// whatever order the workers deliver them.
///
/// **The local rule** keeps no momentum or velocity field: a
/// lake no longer levels in one substep, it relaxes at half of its head difference per
/// substep, which is a travelling wave rather than an instant re-level. `FLOW_PER_SUBSTEP`
/// is a placeholder; head passes, the deadband, retention and transfer caps also limit it.
///
/// **`threads`** picks the driver (`design/handoffs/voxel-water-parallel-2026-09-24.md`):
/// `1` runs the per-column rule serially on the calling thread ([`Serial`]); more runs it
/// on a rayon pool of that many workers ([`Parallel`] on
/// [`cubarium_rules::water::host::pool`]) when the `parallel` feature is on. The schedule
/// passes `SimConfig::threads`; small worlds run serially ([`pooled`]). All heights use column masks
/// whatever `threads` says.
pub fn exchange(w: &mut World, threads: usize) {
    #[cfg(feature = "profile")]
    let census = crate::profile::census::before(w, crate::profile::census::Tag::Exchange);
    crate::voxel_phase!(Exchange, { exchange_inner(w, threads) });
    #[cfg(feature = "profile")]
    crate::profile::census::after(w, census);
}

fn exchange_inner(w: &mut World, threads: usize) {
    // The world's own scratch, taken out for the call so it and the world are borrowed
    // apart, and put back after (a few pointer moves).
    let mut held = std::mem::take(&mut w.water_scratch);
    #[cfg(feature = "parallel")]
    if pooled(w.config.width as usize * w.config.depth as usize, threads) {
        held.serial = None;
        if held
            .parallel
            .as_ref()
            .is_none_or(|p| p.threads() != threads)
        {
            held.parallel = Some(Parallel::new(threads));
        }
        let ExchangeScratch { parallel, pipes, .. } = &mut held;
        exchange_run(w, parallel.as_mut().expect("just made"), pipes, threads);
        w.water_scratch = held;
        return;
    }
    #[cfg(feature = "parallel")]
    {
        held.parallel = None;
    }
    let ExchangeScratch { serial, pipes, .. } = &mut held;
    exchange_run(w, serial.get_or_insert_with(Serial::default), pipes, threads);
    w.water_scratch = held;
}

#[cfg(feature = "parallel")]
pub use cubarium_rules::water::host::Parallel;
pub use cubarium_rules::water::host::{ExchangeBackend, Serial};

/// Build the process's water pool of `threads` workers now, if the phases will use one
/// (`threads > 1` and the `parallel` feature). The phases build it on first use anyway;
/// a host calls this first so the workers exist before it pins its own threads, since a
/// thread inherits the affinity of the one that spawns it (`Sim::new` does, beside the
/// compute pool). `threads = 1` builds nothing: every phase runs on the caller.
pub fn prepare_pool(threads: usize) {
    #[cfg(feature = "parallel")]
    if threads > 1 {
        let _ = cubarium_rules::water::host::pool(threads);
    }
    let _ = threads;
}

/// **The exchange through `cubarium_rules::water`** (from the single-source trial,
/// `design/handoffs/voxel-single-source-gpu-trial-2026-09-23.md`): one per-column rule,
/// driven by `backend` — [`Serial`] or [`Parallel`] (what [`exchange`] picks by its thread
/// count), or any other [`ExchangeBackend`] (the trial's GPU driver was one). Column masks cover every height, with one word for short worlds.
///
/// The rule is the one [`exchange_dense`] implements over the ascending wet list,
/// restructured per column: see `cubarium_rules::water`. It agrees with that path to
/// rounding, not to the bit.
pub fn exchange_with(w: &mut World, backend: &mut dyn ExchangeBackend) {
    let mut pipes = std::mem::take(&mut w.water_scratch.pipes);
    exchange_run(w, backend, &mut pipes, 1);
    w.water_scratch.pipes = pipes;
}

/// [`exchange_with`]'s body, with the pipes' buffers and the thread count their passes run
/// on ([`with_exec`]). With [`crate::Pipes::enabled`] (PIPES), one substep is: the spring's
/// share of the tick ([`spring_substep`]); the local exchange, which then owns only the faces
/// that are not between two sky-open cells (caves, cave mouths, and every downward offer);
/// and the virtual pipes over the sky-open faces ([`pipes_phase`]). Sleeping columns see all
/// three as one exchange.
fn exchange_run(
    w: &mut World,
    backend: &mut dyn ExchangeBackend,
    pipes: &mut cubarium_rules::water::pipes::PipeScratch,
    threads: usize,
) {
    ensure_sets(w);
    let pipes_on = w.config.pipes.enabled;
    let spring_cols = crate::voxel_phase!(ExchangeSpring, {
        if pipes_on { spring_substep(w) } else { Vec::new() }
    });
    if w.wet.len() == 0 {
        if pipes_on {
            w.pipe_flow.clear();
        }
        return;
    }
    let (width, depth, height) = (
        w.config.width as usize,
        w.config.depth as usize,
        w.config.height as usize,
    );
    debug_assert_eq!(
        w.wet.columns().map_or(0, <[u128]>::len),
        width * depth * height.div_ceil(MASK_ROWS)
    );
    w.ensure_void_runs();
    let grid = w.config.water_grid();
    let p = cubarium_rules::water::Params {
        min_spread: MIN_SPREAD_DEPTH_M / w.config.voxel_m,
        transfer_cap: w.config.free_transfer_cap,
        deadband: w.config.free_flow_deadband,
        retain_rock: w.config.film_retention_rock_m / w.config.voxel_m,
        retain_soil: w.config.film_retention_soil_m / w.config.voxel_m,
    };
    #[cfg(feature = "profile")]
    census_substep(w);
    // Sleeping columns, when this substep's fall checked them; otherwise every column runs.
    let sleeping = w.config.water_sleep.enabled && std::mem::take(&mut w.water_sleep.checked);
    // An empty exchange above keeps the fall's view for a later delivery. Close the
    // write window only when a pass consumes that view, or the next fall replaces it.
    let written = w.free.take_after_fall();
    if sleeping {
        match written {
            Some(cols) => {
                for col in cols { w.water_sleep.state.include_delivery(grid, col); }
            }
            None => w.water_sleep.state.include_plane(),
        }
    }
    // The pipes first, straight after the fall: they read each column's supported stack, and
    // the fall has just closed every gap in it. The local exchange after them may still draw a
    // cave mouth's cell out from under a standing column; the next fall refills it before the
    // pipes look again (a stack read through such a gap would see the column's water above it
    // as falling, and a shaft over a cave would never level).
    if pipes_on {
        if sleeping {
            for &col in &spring_cols { w.water_sleep.state.include_delivery(grid, col); }
        }
        crate::voxel_phase!(ExchangePipes, { pipes_phase(w, pipes, threads, sleeping) });
        if sleeping {
            for &c in &spring_cols {
                w.water_sleep.state.took(c);
            }
            #[cfg(feature = "profile")]
            crate::profile::add(crate::profile::Count::SleepMarkedByPipes, w.water_sleep.state.marked());
        }
    }
    let wet = w.wet.columns_mut().expect("water sets use column masks");
    let sp = sleep_params(&w.config);
    // The pipes own every face between two sky-open cells; the exchange makes no offer there.
    let sky: &[u32] = if pipes_on { &w.void_runs.sky_floor } else { &[] };
    #[cfg(feature = "profile")]
    let rule_timer = crate::profile::start(crate::profile::Phase::ExchangeRule);
    let delta = if sleeping {
        // The pipes cleared this substep's marks; the exchange adds its own to theirs.
        let mut pass = if pipes_on { w.water_sleep.state.pass_more() } else { w.water_sleep.state.pass() };
        let (free, marks) = w.free.split_mut();
        backend.exchange_marked(
            grid,
            free,
            &w.void_runs.mask,
            &w.void_runs.soil,
            sky,
            wet,
            &p,
            Some(&mut pass),
            marks,
        )
    } else {
        let (free, marks) = w.free.split_mut();
        backend.exchange_marked(grid, free, &w.void_runs.mask, &w.void_runs.soil, sky, wet, &p, None, marks)
    };
    w.wet.adjust(delta);
    #[cfg(feature = "profile")]
    drop(rule_timer);
    if sleeping {
        #[cfg(feature = "profile")]
        crate::profile::add(crate::profile::Count::SleepMarkedAll, w.water_sleep.state.marked());
        #[cfg(feature = "profile")]
        let sleep_timer = crate::profile::start(crate::profile::Phase::ExchangeSleep);
        let masks = w.wet.columns().expect("water sets use column masks");
        let threads = w.water_sleep.threads;
        let (free, void, state) = (&w.free, &w.void_runs.mask, &mut w.water_sleep.state);
        with_exec(grid.plane(), threads, |exec| {
            if grid.mask_words() == 1 {
                state.update(&exec, grid, cubarium_rules::water::One, free, masks, void, &sp);
            } else {
                let layout = cubarium_rules::water::Stride(grid.mask_words());
                state.update(&exec, grid, layout, free, masks, void, &sp);
            }
        });
        #[cfg(feature = "profile")]
        drop(sleep_timer);
        // LAKE-SLEEP: the sleeping pools share what reached them since the last substep.
        if pipes_on {
            let retain = [w.config.film_retention_rock_m / w.config.voxel_m, w.config.film_retention_soil_m / w.config.voxel_m];
            let hold = w.config.film_hold_m / w.config.voxel_m;
            let World {
                free,
                wet,
                void_runs,
                water_sleep,
                ..
            } = w;
            let ground = cubarium_rules::water::sleep::PoolGround {
                sky: &void_runs.sky_floor,
                void: &void_runs.mask,
                soil: &void_runs.soil,
                exchange: &p,
                retain,
                hold,
            };
            let threads = water_sleep.threads;
            let state = &mut water_sleep.state;
            let wet = wet.columns_mut().expect("water sets use column masks");
            let d = crate::voxel_phase!(ExchangeShare, {
                let (free, marks) = free.split_mut();
                with_exec(grid.plane(), threads, |exec| state.share(&exec, grid, free, wet, &ground, &sp, marks))
            });
            w.wet.adjust(d);
        }
    }
}

/// **The virtual pipes' state** (PIPES, [`cubarium_rules::water::pipes`]): every face's
/// discharge per metre of face, m²/s, kept from substep to substep — `x[col]` across the
/// face to the `+x` neighbour (wrapping), `z[col]` to the `+z` one — and the fastest face of
/// the last pipe step, `|u| + sqrt(g h)` m/s, which the next exchange's Courant bound reads.
/// Saved with the world (schema 27): the water's momentum is state, so a loaded world
/// carries on exactly where it stopped. Empty until the first exchange sizes it.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct PipeValues {
    pub(crate) x: Vec<f64>,
    pub(crate) z: Vec<f64>,
    pub(crate) speed: f64,
}

/// The GPU can leave the completed discharge field in a mapped checkpoint. Its
/// reader owns that mapping. CPU water, a save, or a diagnostic materializes it once.
pub(crate) enum PipeFlow {
    Cpu(PipeValues),
    Device(std::sync::LazyLock<PipeValues, Box<dyn FnOnce() -> PipeValues + Send + Sync>>),
}

impl Default for PipeFlow {
    fn default() -> Self { Self::Cpu(PipeValues::default()) }
}

impl std::ops::Deref for PipeFlow {
    type Target = PipeValues;
    fn deref(&self) -> &PipeValues {
        match self {
            Self::Cpu(v) => v,
            Self::Device(v) => v,
        }
    }
}

impl std::ops::DerefMut for PipeFlow {
    fn deref_mut(&mut self) -> &mut PipeValues {
        match self {
            Self::Cpu(v) => v,
            Self::Device(v) => std::sync::LazyLock::force_mut(v),
        }
    }
}

impl Clone for PipeFlow {
    fn clone(&self) -> Self { Self::Cpu((**self).clone()) }
}
impl PartialEq for PipeFlow {
    fn eq(&self, other: &Self) -> bool { **self == **other }
}
impl std::fmt::Debug for PipeFlow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Cpu(v) => v.fmt(f),
            Self::Device(_) => f.write_str("PipeFlow(device checkpoint)"),
        }
    }
}
impl serde::Serialize for PipeFlow {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> { (**self).serialize(s) }
}
impl<'de> serde::Deserialize<'de> for PipeFlow {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        PipeValues::deserialize(d).map(Self::Cpu)
    }
}

impl PipeFlow {
    /// Sized to `plane` columns; a different size starts every face at rest.
    fn ensure(&mut self, plane: usize) {
        if self.x.len() != plane || self.z.len() != plane {
            self.x = vec![0.0; plane];
            self.z = vec![0.0; plane];
            self.speed = 0.0;
        }
    }

    /// Every face at rest.
    fn clear(&mut self) {
        self.x.fill(0.0);
        self.z.fill(0.0);
        self.speed = 0.0;
    }
}

/// The pipes' numbers from the world's config, in the rule's units.
pub(crate) fn pipe_params(c: &Config) -> cubarium_rules::water::pipes::PipeParams {
    cubarium_rules::water::pipes::PipeParams {
        voxel_m: c.voxel_m,
        manning: [c.pipes.manning_rock, c.pipes.manning_soil],
        retain: [c.film_retention_rock_m / c.voxel_m, c.film_retention_soil_m / c.voxel_m],
        cfl: c.pipes.cfl,
        max_steps: c.pipes.max_steps,
        theta: c.pipes.theta,
        froude_max: c.pipes.froude_max,
        damping: c.pipes.damping_per_s,
        damping_depth: c.pipes.damping_depth_m,
        deadband: c.free_flow_deadband,
        hold: c.film_hold_m / c.voxel_m,
        q_stop: c.pipes.stop_m2_per_s,
        still_head: c.water_sleep.still_head_cells,
        still_speed: c.water_sleep.still_speed_m_per_s,
        still_wake: c.water_sleep.wake_factor,
    }
}

/// **The virtual pipes' substep** (PIPES): one hydraulic substep of the tick, `water_dt /
/// water_substeps` seconds, over every face between two sky-open columns, on `threads`
/// ([`with_exec`]; the serial and pooled drivers agree to the bit). With `sleeping`, it
/// reads the substep's sleep view and adds its own movement to the exchange's.
fn pipes_phase(
    w: &mut World,
    scratch: &mut cubarium_rules::water::pipes::PipeScratch,
    threads: usize,
    sleeping: bool,
) {
    let grid = w.config.water_grid();
    let plane = grid.plane();
    w.ensure_void_runs();
    w.pipe_flow.ensure(plane);
    let p = pipe_params(&w.config);
    let dt = w.water_dt() / f64::from(w.config.water_substeps.max(1));
    let speed = w.pipe_flow.speed;
    let World {
        free,
        wet,
        void_runs,
        pipe_flow,
        water_sleep,
        ..
    } = w;
    let (free, marks) = free.split_mut();
    let pipe_flow = &mut **pipe_flow;
    let surface = cubarium_rules::water::pipes::Surface {
        grid,
        free,
        wet: wet.columns_mut().expect("water sets use column masks"),
        soil: &void_runs.soil,
        sky: &void_runs.sky_floor,
        qx: &mut pipe_flow.x,
        qz: &mut pipe_flow.z,
        marks,
    };
    let rep = with_exec(plane, threads, |exec| {
        let mut pass = sleeping.then(|| water_sleep.state.pass());
        cubarium_rules::water::pipes::step(&exec, surface, scratch, &p, dt, speed, pass.as_mut())
    });
    w.wet.adjust(rep.wet);
    w.pipe_flow.speed = rep.speed;
    #[cfg(feature = "profile")]
    crate::profile::add(crate::profile::Count::PipeSteps, u64::from(rep.steps));
    // A column full to the ceiling: what it could not take goes to the nearest room, as a
    // terrain edit's displaced water does. Debited once, upstream, so placed once here.
    let height = w.config.height as usize;
    if sleeping && !rep.unplaced.is_empty() { w.water_sleep.state.include_plane(); }
    for (col, cells) in rep.unplaced {
        let from = (height - 1) * plane + col as usize;
        spill_to_nearest_void(w, from, cells * voxel(w));
    }
}

/// The census's view of one substep of the per-column exchange (profile builds only,
/// and only while a census tick is open): its proposals recomputed serially from the
/// state it starts from, which cells an accepted proposal touched, and the water's runs.
/// The same counts the ascending-list exchange reported from inside itself.
#[cfg(feature = "profile")]
fn census_substep(w: &mut World) {
    use crate::profile::census::{self, BINS, Substep};
    use rustc_hash::{FxHashMap, FxHashSet};
    if !census::open() {
        return;
    }
    let edges = rules_proposals(w);
    let plane = w.config.width as usize * w.config.depth as usize;
    let mut proposed: FxHashMap<usize, f64> = FxHashMap::default();
    for &(_, to, q) in &edges {
        *proposed.entry(to).or_default() += q;
    }
    let mut moved: FxHashSet<usize> = FxHashSet::default();
    let (mut edge_depth, mut edge_depth_unpacked) = ([0u64; BINS], [0u64; BINS]);
    let masks = w.wet.columns().expect("row masks").to_vec();
    for &(from, to, q) in &edges {
        let acc = cubarium_rules::water::accept(proposed[&to], w.free[to]);
        if q * acc > 0.0 {
            moved.insert(from);
            moved.insert(to);
        }
        let b = census::bin(w.free[from]);
        edge_depth[b] += 1;
        let (y, col) = (from / plane, from % plane);
        let words = (w.config.height as usize).div_ceil(MASK_ROWS);
        let above = cubarium_rules::water::has_row(&masks[col * words..(col + 1) * words], y + 1);
        if !cubarium_rules::water::is_full(w.free[from]) && above {
            edge_depth_unpacked[b] += 1;
        }
    }
    let (mut runs, mut columns, mut unpacked) = (0u64, 0u64, 0u64);
    let words = (w.config.height as usize).div_ceil(MASK_ROWS);
    for (col, m) in masks.chunks_exact(words).enumerate() {
        if m.iter().all(|&word| word == 0) {
            continue;
        }
        columns += 1;
        let mut previous = None;
        for y in cubarium_rules::water::mask_rows(m) {
            if previous.is_none_or(|p| y != p + 1) {
                runs += 1;
            }
            if !cubarium_rules::water::is_full(w.free[y * plane + col])
                && cubarium_rules::water::has_row(m, y + 1)
            {
                unpacked += 1;
            }
            previous = Some(y);
        }
    }
    let wet = w.wet.members();
    census::exchange_substep(Substep {
        wet: wet.len() as u64,
        no_edge: wet.iter().filter(|i| !moved.contains(i)).count() as u64,
        runs,
        columns,
        unpacked,
        edge_depth,
        edge_depth_unpacked,
    });
}

/// **The dense reference**, serial and test-only: the exchange's rule over the ascending
/// wet list, with each active column's displacement targets filled by a dense walk of its
/// cached void runs ([`scan_column`]). The same rule as `cubarium_rules::water`'s
/// per-column one, which every world now runs at every height; the tests hold the two to
/// rounding (`the_rules_exchange_follows_the_dense_path_within_rounding`).
#[cfg(test)]
fn exchange_dense(w: &mut World) {
    if w.wet.len() == 0 {
        return;
    }
    let width = w.config.width as usize;
    let depth = w.config.depth as usize;
    let height = w.config.height as usize;
    let plane = width * depth;
    let n = plane * height;
    let transfer_cap = w.config.free_transfer_cap;
    let deadband = w.config.free_flow_deadband;
    // The spreading depth in this world's cell units (package C).
    let min_spread = MIN_SPREAD_DEPTH_M / w.config.voxel_m;
    // The floors' retention depths in cell units (WATER-FILM).
    let retain_rock = w.config.film_retention_rock_m / w.config.voxel_m;
    let retain_soil = w.config.film_retention_soil_m / w.config.voxel_m;
    // The void-run geometry the scan needs is terrain-only, so it is built once per
    // terrain version and not per substep.
    w.ensure_void_runs();
    // The world's own scratch, taken out for the substep so it and the world are borrowed
    // apart, and put back after.
    let mut dense = w.water_scratch.dense.take().unwrap_or_default();
    (|| {
        let sc = &mut *dense;
        #[cfg(feature = "profile")]
        let mut lap = crate::profile::start(crate::profile::Phase::ExchangeSet);
        sc.ensure(n, plane, w.config.wrap());
        sc.next_stamp();
        let stamp = sc.stamp;
        // ---- the active set: the wet cells, ascending, and the columns they and their
        // horizontal neighbours live in. Dry rock and dry air are never looked at.
        w.wet.sorted_into(&mut sc.bits, &mut sc.active);
        rows_of(&sc.active, plane, &mut sc.rows);
        for k in 0..sc.active.len() {
            let col = sc.active[k] - sc.rows[k] as usize * plane;
            sc.col_stamp[col] = stamp;
            for nb in sc.nbr[col] {
                if nb != u32::MAX {
                    sc.col_stamp[nb as usize] = stamp;
                }
            }
        }
        // Collected **ascending** by one pass over the stamp array rather than pushed in
        // walk order: the column scan writes disjoint cells, so its order cannot reach a
        // result, and one pass over `plane` columns is cheaper than a sort.
        sc.columns.clear();
        for col in 0..plane {
            if sc.col_stamp[col] == stamp {
                sc.columns.push(col);
            }
        }
        #[cfg(feature = "profile")]
        {
            crate::profile::add(crate::profile::Count::ExchangeWet, sc.active.len() as u64);
            crate::profile::add(
                crate::profile::Count::ExchangeColumns,
                sc.columns.len() as u64,
            );
        }

        // ---- one pass per active column: heads, and (dense reference only) where a push
        // displaces to.
        #[cfg(feature = "profile")]
        lap.next(crate::profile::Phase::ExchangeScan);
        scan_columns(w, plane, sc);
        #[cfg(feature = "profile")]
        lap.next(crate::profile::Phase::ExchangeHeads);

        // ---- head through submerged water. A full cell has no free surface of its own,
        // so it carries the highest head that reaches it across its horizontal faces: that
        // is how the weight of one column arrives at the foot of another through a flooded
        // passage, which is the whole of the U-tube and the roofed gap. The **driving**
        // head is what a giver pushes with; a receiver still resists with its own surface
        // head, or a push would cancel itself against the pressure it just transmitted.
        //
        // `max` only raises, so the passes converge; two buffers keep the answer off the
        // walk order, and the loop stops as soon as a pass raises nothing.
        // Only a **confined** full cell carries it (SLEEPING-WATER-R2,
        // `cubarium_rules::water::confined_words`): one whose run of full cells is roofed by
        // solid or the world top. A full cell under its own column's surface has that surface
        // as its pressure.
        sc.full.clear();
        for k in 0..sc.active.len() {
            let i = sc.active[k];
            sc.drive[i] = sc.head[i];
            if w.free[i] >= 1.0 - ROOM_EPS {
                let mut up = i + plane;
                while up < n && !w.material[up].is_solid() && w.free[up] >= 1.0 - ROOM_EPS {
                    up += plane;
                }
                if up >= n || w.material[up].is_solid() {
                    sc.full.push(k as u32);
                }
            }
        }
        #[cfg(feature = "profile")]
        let mut passes = 0u64;
        for _ in 0..HEAD_PASSES {
            #[cfg(feature = "profile")]
            {
                passes += 1;
            }
            let mut raised = false;
            for f in 0..sc.full.len() {
                let k = sc.full[f] as usize;
                let (i, y) = (sc.active[k], sc.rows[k] as usize);
                let base = y * plane;
                let mut h = sc.drive[i];
                for nb in sc.nbr[i - base] {
                    if nb == u32::MAX {
                        continue;
                    }
                    let j = base + nb as usize;
                    if w.material[j].is_solid() || w.free[j] <= 0.0 {
                        continue;
                    }
                    if sc.drive[j] > h {
                        h = sc.drive[j];
                    }
                }
                sc.drive_next[i] = h;
            }
            for f in 0..sc.full.len() {
                let i = sc.active[sc.full[f] as usize];
                if sc.drive_next[i] > sc.drive[i] {
                    sc.drive[i] = sc.drive_next[i];
                    raised = true;
                }
            }
            if !raised {
                break;
            }
        }
        #[cfg(feature = "profile")]
        {
            use crate::profile::{Count, add};
            let full = sc.full.len() as u64;
            add(Count::ExchangeFull, full);
            add(Count::HeadPasses, passes);
            add(Count::HeadPassCells, passes * full);
            lap.next(crate::profile::Phase::ExchangeOffers);
        }

        // ---- the proposals, all read from the old water.
        #[cfg(feature = "profile")]
        let census = crate::profile::census::open();
        #[cfg(feature = "profile")]
        // The dense path keeps no row masks, so it counts no unpacked edges.
        let (mut raised, mut edge_depth, edge_depth_unpacked) = (
            0u64,
            [0u64; crate::profile::census::BINS],
            [0u64; crate::profile::census::BINS],
        );
        sc.edges.clear();
        sc.touched.clear();
        sc.offer_list.clear();
        sc.givers.clear();
        sc.stacks.clear();
        for k in 0..sc.active.len() {
            let i = sc.active[k];
            let have = w.free[i];
            if have <= 0.0 {
                continue;
            }
            let y = sc.rows[k] as usize;
            let base = y * plane;
            let col = i - base;
            let here = sc.drive[i];
            // **The stack** (package P): a wet cell continues the stack of the wet cell under
            // it when the two carry the same head — the full cells under a partial top share
            // that top's surface (package H) — and starts a stack of its own otherwise. The
            // set is walked ascending, so the cell below has its stack already.
            let continues = y > 0 && {
                let below = i - plane;
                w.free[below] > 0.0 && sc.head[below] == sc.head[i]
            };
            let stack = if continues {
                sc.stack_of[i - plane] as usize
            } else {
                sc.stacks.push(StackFaces::default());
                sc.stacks.len() - 1
            };
            sc.stack_of[i] = stack as u32;
            sc.offers.clear();
            let start = sc.offer_list.len() as u32;
            let mut placed_by_face = [0.0f64; 4];

            // The four horizontal faces. A push against a **full** neighbour is not
            // refused, it is displaced: the water goes into the lowest cells with room at
            // or above that neighbour, inside the neighbour's own void run, bottom first.
            // That is what lifts a submerged column's surface instead of throttling the
            // flow to the hair of room its floor cell has left.
            //
            // A giver shallower than the spreading depth offers across none of them
            // (package C): it keeps its water, and still offers downward below.
            //
            // And neither does a giver at or under its floor's **retention depth**
            // (WATER-FILM, `cubarium_rules::water::Params::retain`): a cell standing on solid
            // keeps that much against horizontal flow and gives only the excess.
            let keep = if y == 0 || w.material[i - plane].is_solid() {
                if y > 0 && w.material[i - plane] == Material::Soil {
                    retain_soil
                } else {
                    retain_rock
                }
            } else {
                0.0
            };
            let horizontal = if have < min_spread || have <= keep { 0 } else { 4 };
            let have = if horizontal > 0 { have - keep } else { have };
            for face in 0..horizontal {
                let nb = sc.nbr[col][face];
                if nb == u32::MAX {
                    continue;
                }
                let j = base + nb as usize;
                if w.material[j].is_solid() {
                    continue;
                }
                let there = if w.free[j] > 0.0 {
                    sc.head[j]
                } else {
                    y as f64
                };
                let drop = here - there;
                if drop <= deadband {
                    continue;
                }
                let q = cap_flux(transfer_cap, FLOW_PER_SUBSTEP * drop);
                let before = sc.offers.len();
                let placed = offer_up_the_run(w, plane, j, q, sc);
                for &(target, q) in &sc.offers[before..] {
                    sc.offer_list.push((target as u32, q, face as u8));
                }
                if placed > 0.0 {
                    placed_by_face[face] = placed;
                    let st = &mut sc.stacks[stack];
                    st.placed[face] += placed;
                    if placed > st.best[face] {
                        st.best[face] = placed;
                    }
                }
            }

            // And straight down, into the cell's own room below: the same rule, and the
            // reason a film keeps moving when `fall` has already taken what it can.
            let mut down = 0.0;
            if y > 0 {
                let below = i - plane;
                if !w.material[below].is_solid() {
                    let room = (1.0 - w.free[below]).max(0.0);
                    let there = if w.free[below] > 0.0 {
                        sc.head[below]
                    } else {
                        (y - 1) as f64
                    };
                    let drop = here - there;
                    if drop > 0.0 && room > 0.0 {
                        let q = cap_flux(transfer_cap, FLOW_PER_SUBSTEP * drop).min(room);
                        if q > 0.0 {
                            sc.offer_list.push((below as u32, q, 4));
                            down = q;
                            // Only a stack's bottom cell offers *out* of it downward; a
                            // sliver into the stack's own cell below is inside it.
                            if !continues {
                                sc.stacks[stack].down = true;
                            }
                        }
                    }
                }
            }

            // **There is no separate upward push**, and that is a rule and not an
            // omission: a column rises because water *arriving* at it is displaced up its
            // own run (`offer_up_the_run`), which is what lifts the far shaft of a U-tube.
            // Lifting a cell's own water into the cell above it instead only shuffles a
            // column against `fall` — the two fight, and a roofed passage never fills.

            let end = sc.offer_list.len() as u32;
            if end > start {
                sc.givers.push(Giver {
                    i: i as u32,
                    #[cfg(feature = "profile")]
                    y: y as u32,
                    stack: stack as u32,
                    start,
                    end,
                    have,
                    placed: placed_by_face,
                    down,
                });
            }
        }

        // ---- the stack's caps and the Jacobi division, then the edges.
        //
        // **One face, one row's worth** (package P, 2026-09-22). What a stack sends across
        // one horizontal face into one neighbouring column is capped at what the best single
        // row of it would send: its rows share that amount in proportion to their offers.
        // `FLOW_PER_SUBSTEP` is safe for one pair of cells — half a difference levels them
        // exactly — but a stack facing its neighbour over `k` rows used to send `k` halves,
        // so two columns side by side over two full rows swapped levels every substep and
        // never settled (the shimmer on still water). A one-row interface, a film and a
        // lone cell are unchanged.
        //
        // Then the ordinary Jacobi damping, **counted per stack**: every offer is divided by
        // the number of faces the stack offers across — its horizontal faces and, if its
        // bottom cell offers down out of it, that one — so a stack with two low neighbours
        // hands each half of what one would get, and relaxes instead of ringing. Finally a
        // cell cannot give more than it holds: its offers are scaled together if they still
        // ask for more, so no face is ever preferred.
        for gi in 0..sc.givers.len() {
            let g = &sc.givers[gi];
            let (i, have) = (g.i as usize, g.have);
            let st = &sc.stacks[g.stack as usize];
            let mut cap = [1.0f64; 4];
            let mut faces = usize::from(st.down);
            for face in 0..4 {
                if st.placed[face] > 0.0 {
                    faces += 1;
                    if st.placed[face] > st.best[face] {
                        cap[face] = st.best[face] / st.placed[face];
                    }
                }
            }
            let mut total = 0.0;
            for face in 0..4 {
                if g.placed[face] > 0.0 {
                    total += g.placed[face] * cap[face];
                }
            }
            total += g.down;
            if total <= 0.0 {
                continue;
            }
            let share = 1.0 / faces.max(1) as f64;
            let total = total * share;
            let scale = share * if total > have { have / total } else { 1.0 };
            #[cfg(feature = "profile")]
            let (base, edges_before) = (g.y as usize * plane, sc.edges.len());
            for oi in g.start as usize..g.end as usize {
                let (target, q, face) = sc.offer_list[oi];
                let target = target as usize;
                let q = q * if face < 4 {
                    scale * cap[face as usize]
                } else {
                    scale
                };
                if q <= 0.0 {
                    continue;
                }
                #[cfg(feature = "profile")]
                if target >= base + plane {
                    raised += 1;
                }
                sc.edges.push((i as u32, target as u32, q));
                sc.proposed_in[target] += q;
                for cell in [i, target] {
                    if sc.touch_stamp[cell] != stamp {
                        sc.touch_stamp[cell] = stamp;
                        sc.touched.push(cell);
                    }
                }
            }
            #[cfg(feature = "profile")]
            if census {
                let b = crate::profile::census::bin(have);
                edge_depth[b] += (sc.edges.len() - edges_before) as u64;
            }
        }

        #[cfg(feature = "profile")]
        {
            crate::profile::add(crate::profile::Count::ExchangeEdges, sc.edges.len() as u64);
            crate::profile::add(crate::profile::Count::ExchangeRaised, raised);
            lap.next(crate::profile::Phase::ExchangeApply);
        }

        // ---- what each destination can actually take, whoever offered it.
        for ti in 0..sc.touched.len() {
            let cell = sc.touched[ti];
            let proposed = sc.proposed_in[cell];
            let room = (1.0 - w.free[cell]).max(0.0);
            sc.accept[cell] = if proposed > room && proposed > 0.0 {
                room / proposed
            } else {
                1.0
            };
        }

        // ---- apply: one subtraction and one addition per edge, accumulated per cell so
        // that a cell touched by several edges is written once.
        #[cfg(feature = "profile")]
        let (mut moved_edges, mut net_cells) = (0u64, 0u64);
        for ei in 0..sc.edges.len() {
            let (from, to, q) = sc.edges[ei];
            let moved = q * sc.accept[to as usize];
            if moved <= 0.0 {
                continue;
            }
            sc.delta[from as usize] -= moved;
            sc.delta[to as usize] += moved;
            #[cfg(feature = "profile")]
            {
                moved_edges += 1;
                if census {
                    sc.moved_stamp[from as usize] = stamp;
                    sc.moved_stamp[to as usize] = stamp;
                }
            }
        }
        for ti in 0..sc.touched.len() {
            let cell = sc.touched[ti];
            let d = sc.delta[cell];
            sc.delta[cell] = 0.0;
            sc.proposed_in[cell] = 0.0;
            sc.accept[cell] = 0.0;
            if d != 0.0 {
                w.free.set(cell, (w.free[cell] + d).clamp(0.0, 1.0));
                w.wet.set(cell, w.free[cell] > 0.0);
                #[cfg(feature = "profile")]
                {
                    net_cells += 1;
                }
            }
        }
        #[cfg(feature = "profile")]
        {
            crate::profile::add(crate::profile::Count::ExchangeMoved, moved_edges);
            crate::profile::add(crate::profile::Count::ExchangeNet, net_cells);
            drop(lap);
            if census {
                // The substep's shape, for the census only: the active wet cells no
                // accepted edge touched; the wet runs and columns of its masks; and the
                // **unpacked** cells, wet and not full under a wet cell, whose head is
                // their run's top although the water between is not there.
                let no_edge = sc
                    .active
                    .iter()
                    .filter(|&&i| sc.moved_stamp[i] != stamp)
                    .count() as u64;
                // The dense path keeps no row masks, so it reports no run shape.
                let (runs, columns, unpacked) = (0u64, 0u64, 0u64);
                crate::profile::census::exchange_substep(crate::profile::census::Substep {
                    wet: sc.active.len() as u64,
                    no_edge,
                    runs,
                    columns,
                    unpacked,
                    edge_depth,
                    edge_depth_unpacked,
                });
            }
        }
    })();
    w.water_scratch.dense = Some(dense);
}

/// Place `q` into the cells with room at or above world cell `j`, inside that cell's own
/// void run, bottom first, recording each part as an offer. Returns how much of `q`
/// actually found room. The dense reference's lookup.
///
/// This is the displacement rule: pushing against a submerged cell fills the stack above
/// it rather than stopping at whatever room that one cell has left. Without it a nearly
/// full column throttles the flow into it to its own remaining hair of room, and a U-tube
/// crawls toward its level geometrically instead of reaching it.
#[cfg(test)]
fn offer_up_the_run(w: &World, plane: usize, j: usize, q: f64, sc: &mut Scratch) -> f64 {
    let (at, top) = (sc.room_target[j], sc.run_top[j]);
    if at == u32::MAX || top == u32::MAX {
        return 0.0;
    }
    offer_from(w, plane, at as usize, top as usize, q, &mut sc.offers)
}

/// The walk both lookups share: from world cell `at` up to `top`, one row at a time,
/// every positive sliver of room takes what is left of `q`.
#[inline]
#[cfg(test)]
fn offer_from(
    w: &World,
    plane: usize,
    mut at: usize,
    top: usize,
    q: f64,
    offers: &mut Vec<(usize, f64)>,
) -> f64 {
    let mut left = q;
    let mut placed = 0.0;
    while left > 0.0 && at <= top {
        let room = (1.0 - w.free[at]).max(0.0);
        if room > 0.0 {
            let take = left.min(room);
            offers.push((at, take));
            placed += take;
            left -= take;
        }
        at += plane;
    }
    placed
}

/// `free_transfer_cap`, when the config sets one: the most one face may move in one
/// substep, in cell units. Zero leaves the flux uncapped, which is the default.
#[inline]
#[cfg(test)]
fn cap_flux(cap: f64, q: f64) -> f64 {
    if cap > 0.0 { q.min(cap) } else { q }
}

/// The column scan over every active column, serial: the dense walk over the cached void
/// runs, heads and displacement tables together.
#[cfg(test)]
fn scan_columns(w: &World, plane: usize, sc: &mut Scratch) {
    let free = &w.free[..];
    let offset = &w.void_runs.offset[..];
    let runs = &w.void_runs.runs[..];
    for &col in &sc.columns {
        scan_column(
            free,
            plane,
            col,
            &runs[offset[col] as usize..offset[col + 1] as usize],
            &mut sc.head,
            &mut sc.room_target,
            &mut sc.run_top,
        );
    }
}

/// One pass over a column: the head of every wet cell, and the displacement target of
/// every non-solid cell. The dense reference.
///
/// A **void run** is a maximal stack of non-solid cells; the displacement target of a cell
/// is the lowest cell with room at or above it *within its own run*, because a solid
/// ceiling is where a push stops. A **water run** is a maximal stack of wet cells inside a
/// void run; its heads follow `cubarium_rules::water::column_heads`' rule (package H),
/// from the packed full stack.
///
/// The runs themselves are **static geometry**, handed in from [`World::void_runs`], so
/// this pass never rediscovers them from `material`; only the water-dependent values —
/// `room_target`, `run_top` and `head` — are written here, every substep, at the column's
/// own world indices.
#[cfg(test)]
fn scan_column(
    free: &[f64],
    plane: usize,
    col: usize,
    runs: &[VoidRun],
    head: &mut [f64],
    room_target: &mut [u32],
    run_top: &mut [u32],
) {
    for run in runs {
        let y = run.y0 as usize;
        let top = run.top as usize;
        // Displacement targets, from the ceiling down: the lowest cell with room seen so
        // far is the lowest cell with room at or above the cell being written.
        let mut best = u32::MAX;
        let top_cell = (top * plane + col) as u32;
        for k in (y..=top).rev() {
            let i = k * plane + col;
            if free[i] < 1.0 - ROOM_EPS {
                best = i as u32;
            }
            room_target[i] = best;
            run_top[i] = top_cell;
        }
        // Heads, one water run at a time.
        let mut k = y;
        while k <= top {
            let i = k * plane + col;
            if free[i] > 0.0 {
                let mut t = k;
                while t + 1 <= top && free[(t + 1) * plane + col] > 0.0 {
                    t += 1;
                }
                // From the top down: a full cell carries the head above it, a partial
                // cell its own level (package H).
                let mut at = t * plane + col;
                let mut surface = t as f64 + free[at];
                head[at] = surface;
                for m in (k..t).rev() {
                    at -= plane;
                    if free[at] < 1.0 - ROOM_EPS {
                        surface = m as f64 + free[at];
                    }
                    head[at] = surface;
                }
                k = t + 1;
            } else {
                k += 1;
            }
        }
    }
}

/// Free water into the soil bucket under it: each wet cell at the start of the call that
/// stands on the top row of a permeable soil run offers its water to that run's top layer
/// ([`crate::soil`]), at the run material's own flux across the cell face over `dt` (the
/// substep), capped by the layer's room. The top layer is the run's top row with the default
/// layering, so this is the old cell-to-cell infiltration exactly; a saturated top row
/// (inside the water table's zone) has no room. Every transfer is inside one column, so the
/// columns are split across `threads` ([`bucket_columns`]).
pub fn infiltrate(w: &mut World, dt: f64, threads: usize) {
    #[cfg(feature = "profile")]
    let census = crate::profile::census::before(w, crate::profile::census::Tag::Infiltrate);
    crate::voxel_phase!(Infiltrate, {
        ensure_sets(w);
        let flux = MATERIALS.map(|m| pore_flux_m3(m, &w.config, dt));
        // RAISED-LAKES: water standing in a sealed raised lake is never offered to its bed.
        // No sealed lake, no rows, and nothing below changes.
        let seal = if w.config.raised_lakes.is_empty() {
            crate::raised::Seal::default()
        } else {
            std::mem::take(&mut w.raised_seal).ensure(w)
        };
        let sealed: &[(u16, u16)] = &seal.cols;
        let height = w.config.height as usize;
        let delta: isize = bucket_columns(w, threads, |b| {
            let mut delta = 0isize;
            #[cfg(feature = "profile")]
            let mut visits = 0;
            for j in 0..b.chunk.columns() {
                let col = b.chunk.first + j;
                let own = &b.wet[j * b.words..(j + 1) * b.words];
                if own.iter().all(|&word| word == 0) {
                    continue;
                }
                // Soil runs are disjoint and bottom-up. Only the wet cell just above a
                // run can make the transfer, including in a column with several beds.
                for r in b.chunk.runs(j) {
                    let y = usize::from(b.chunk.slots[r].run.hi) + 1;
                    let k = y / MASK_ROWS;
                    if y >= height || b.wet[j * b.words + k] & (1u128 << (y % MASK_ROWS)) == 0 {
                        continue;
                    }
                    #[cfg(feature = "profile")]
                    { visits += 1; }
                    if !sealed.is_empty() && crate::raised::Seal::holds(sealed, col, y) {
                        continue;
                    }
                    let slot = &mut b.chunk.slots[r];
                    let material = slot.run.material;
                    if b.mats.permeability_per_s(material) <= 0.0 {
                        continue;
                    }
                    let i = y * b.plane + col;
                    let f = b.free.get(i);
                    if f <= 0.0 {
                        continue;
                    }
                    let want = (f * b.voxel).min(flux[material as usize]).min(b.geo.room(b.mats, slot, 0));
                    let got = b.geo.add_raw(b.mats, slot, 0, want);
                    if got <= 0.0 {
                        continue;
                    }
                    b.geo.mark(b.mats, slot);
                    b.chunk.mark_layer(&b.geo, j, r, 0);
                    let (after, _) = cubarium_rules::water::empty(f, got, b.voxel);
                    b.free.set(i, after);
                    b.marks.mark(col, y);
                    if after <= 0.0 {
                        b.wet[j * b.words + k] &= !(1u128 << (y % MASK_ROWS));
                        delta -= 1;
                    }
                }
            }
            #[cfg(feature = "profile")]
            crate::profile::add(crate::profile::Count::InfiltrateCells, visits);
            delta
        })
        .into_iter()
        .sum();
        w.wet.adjust(delta);
        if !w.config.raised_lakes.is_empty() {
            w.raised_seal = seal;
        }
    });
    #[cfg(feature = "profile")]
    crate::profile::census::after(w, census);
}

/// What one worker of [`bucket_columns`] is handed: its chunk of soil columns, those
/// columns' wet words, and read access to the rest of the world. `free` is shared by every
/// worker, but each touches only its own columns' cells.
struct BucketCols<'a, 'c> {
    chunk: &'a mut crate::soil::ColChunk<'c>,
    geo: crate::soil::Geo,
    wet: &'a mut [u128],
    words: usize,
    plane: usize,
    voxel: f64,
    free: &'a SharedF64s<'a>,
    /// The free water's change marks ([`crate::water_journal`]); a worker marks only its own
    /// columns.
    marks: cubarium_rules::water::Marks<'a>,
    material: &'a [Material],
    mats: &'a crate::material::Materials,
}

/// A per-cell `f64` array shared by the workers of a column phase: its own memory viewed as
/// `AtomicU64`s holding the floats' bits (`cubarium_rules::water::host`'s pattern). Each
/// worker reads and writes only its own columns' cells, so the relaxed accesses never race;
/// the atomics are what lets safe code say so.
struct SharedF64s<'a>(&'a [std::sync::atomic::AtomicU64]);

impl SharedF64s<'_> {
    #[inline(always)]
    fn get(&self, i: usize) -> f64 {
        f64::from_bits(self.0[i].load(std::sync::atomic::Ordering::Relaxed))
    }
    #[inline(always)]
    fn set(&self, i: usize, v: f64) {
        self.0[i].store(v.to_bits(), std::sync::atomic::Ordering::Relaxed)
    }
}

/// Soil columns per worker task in [`bucket_columns`]: a layout number, not a knob. The
/// chunks are the same whatever the thread count, so the phases' sums come out the same.
const BUCKET_GRAIN: usize = 256;

/// `f` over every chunk of [`BUCKET_GRAIN`] soil columns — on the water pool when
/// [`pooled`], else on the calling thread — and the chunks' results in column order.
fn bucket_columns<R: Send>(w: &mut World, threads: usize, f: impl Fn(&mut BucketCols<'_, '_>) -> R + Sync) -> Vec<R> {
    let plane = w.config.width as usize * w.config.depth as usize;
    let words = (w.config.height as usize).div_ceil(MASK_ROWS);
    let voxel = w.config.voxel_volume();
    let World { soil, wet, free, material, config, .. } = w;
    let mats = &config.materials;
    let material: &[Material] = material;
    let (free, marks) = free.split_mut();
    let free = SharedF64s(std::sync::atomic::AtomicU64::from_mut_slice(bytemuck::cast_slice_mut::<f64, u64>(free)));
    let wet = wet.columns_mut().expect("water sets use column masks");
    let (geo, mut chunks) = soil.column_chunks(BUCKET_GRAIN);
    let mut parts: Vec<(&mut crate::soil::ColChunk<'_>, &mut [u128])> = Vec::with_capacity(chunks.len());
    let mut rest: &mut [u128] = wet;
    for chunk in chunks.iter_mut() {
        let (head, tail) = rest.split_at_mut(chunk.columns() * words);
        parts.push((chunk, head));
        rest = tail;
    }
    let run = |(chunk, wet): (&mut crate::soil::ColChunk<'_>, &mut [u128])| {
        f(&mut BucketCols { chunk, geo, wet, words, plane, voxel, free: &free, marks, material, mats })
    };
    #[cfg(feature = "parallel")]
    if pooled(plane, threads) {
        use rayon::prelude::*;
        let pool = cubarium_rules::water::host::pool(threads);
        return pool.install(|| parts.into_par_iter().map(run).collect());
    }
    let _ = threads;
    parts.into_iter().map(run).collect()
}

/// **Drainage**, bucket by bucket (see the module doc, step 4): water above a layer's field
/// capacity moves down out of it at the run material's flux across one cell face over the
/// water step — into the layer below; out of the run's bottom into the aquifer where it sits
/// on the saturated zone, on bedrock or on the foundation; as a drip into the void it roofs;
/// or into the top of the run of another material under it. A layer whose rows all lie
/// under the water table has nowhere lower to go and is skipped.
///
/// Over the runs holding water above field capacity at the start of the call, column by
/// column, lowest run first, and each run's layers bottom-up, so a layer only gains water
/// from above after its own turn: water moves at most one layer a step, as it moved at most
/// one cell a step before the buckets. With the default layering the top two layers are
/// single rows, so near the surface this is the old cell rule. Every transfer is inside one
/// column, so the columns split across `threads`; what they hand the aquifer is summed in
/// column order.
pub fn drain(w: &mut World, threads: usize) {
    drain_over(w, threads, 1);
}

/// [`drain`] as one step covering `steps` water steps' time (the slow water clock,
/// [`slow_phases`]): each layer passes up to `steps` times its per-step flux.
/// Only pore water present now can drain. This does not recover infiltration refused
/// between drain runs when the pores were full, or replay intervening layer transfers.
pub fn drain_over(w: &mut World, threads: usize, steps: u32) {
    #[cfg(feature = "profile")]
    let census = crate::profile::census::before(w, crate::profile::census::Tag::Drain);
    crate::voxel_phase!(Drain, {
        ensure_sets(w);
        let dt = w.water_dt() * f64::from(steps.max(1));
        let t = Table::new(
            w.config.aquifer_head_m(w.aquifer_m3),
            w.config.voxel_m,
            w.config.height as usize,
        );
        let flux = MATERIALS.map(|m| pore_flux_m3(m, &w.config, dt));
        let results = bucket_columns(w, threads, |b| {
            let (mut gained, mut delta, mut visited) = (0.0, 0isize, 0u64);
            for j in 0..b.chunk.columns() {
                let col = b.chunk.first + j;
                for r in b.chunk.runs(j) {
                    if !b.chunk.slots[r].drainable {
                        continue;
                    }
                    visited += 1;
                    let (g, d) = drain_run(b, &t, &flux, col, j, r);
                    gained += g;
                    delta += d;
                }
            }
            (gained, delta, visited)
        });
        let mut gained = 0.0;
        let mut delta = 0isize;
        #[cfg(feature = "profile")]
        let mut visited = 0u64;
        for (g, d, _v) in results {
            gained += g;
            delta += d;
            #[cfg(feature = "profile")]
            {
                visited += _v;
            }
        }
        #[cfg(feature = "profile")]
        crate::profile::add(crate::profile::Count::DrainCells, visited);
        w.wet.adjust(delta);
        w.aquifer_m3 += gained;
    });
    #[cfg(feature = "profile")]
    crate::profile::census::after(w, census);
}

/// **The dry season's sun dries the topsoil** (ECO-REBALANCE DRY-SOIL): over `steps` water
/// steps' time, each column whose sky-open run holds no free water gives up to
///
/// ```text
/// dry_soil_evaporation_m_per_s · level · air · heat · dt · cell_area
/// ```
///
/// of the pore water in its **surface soil run** — the `Material::Soil` run whose top row is the
/// ground the sky meets — from its rows within `dry_soil_evaporation_depth_m` of the surface
/// (rounded to whole rows), top layer first, each layer giving at most its water above the
/// wilting point in those rows: the sun dries the soil as far as roots can, no further.
/// `level` is the dry season's ([`crate::weather::Climate::dry_season_level`]: 0 in the wet
/// season, easing in over the lead and out over the lag), `air` the closed budget's humidity
/// and warmth ([`crate::weather::evaporation_scale`]; 1 under the open budget) and `heat` the
/// near sun's ([`World::life_heat`]). A column keeps its soil water when free water stands or
/// falls in its sky's run (rain, a puddle, a lake), when its surface is not soil, and when the
/// saturated zone reaches into the drying depth (the shore over the water table): the rows the
/// table holds full are never in a layer.
///
/// What it takes is evaporation: booked in [`crate::Ledger::evaporation_out`], its share in
/// [`crate::Ledger::soil_evaporation_out`], and under the closed budget handed to the
/// atmosphere ([`release`], so `atmosphere_in` carries it to the weather). It reads the free
/// water only, so it runs the same whichever backend stepped the substeps; the changed layers
/// are marked in the pore journal, which the GPU's infiltration rooms follow. Every transfer
/// is inside one column, so the columns split across `threads`; the totals are summed in
/// column order.
pub fn dry_soil(w: &mut World, threads: usize, steps: u32) {
    let c = &w.config.climate;
    let rate = c.dry_soil_evaporation_m_per_s;
    if !(rate > 0.0) {
        return;
    }
    let level = c.dry_season_level(&w.config.day, w.config.seed, w.tick);
    if !(level > 0.0) {
        return;
    }
    let air = if w.config.closed_water_budget {
        crate::weather::evaporation_scale(c, w.rh(), w.weather.temp_c)
    } else {
        1.0
    };
    let depth_m = c.dry_soil_evaporation_depth_m;
    let per_column = rate * level * air * w.life_heat() * w.water_dt() * f64::from(steps.max(1)) * w.config.cell_area();
    let rows = (depth_m / w.config.voxel_m).round();
    if !(per_column > 0.0) || !(rows >= 1.0) {
        return;
    }
    let rows = rows.min(f64::from(u32::MAX)) as u32;
    ensure_sets(w);
    let top = sky_tops_on(w, threads);
    let plane = top.len();
    let height = w.config.height;
    let sat = w.soil.sat_rows();
    // Per column: the ground row whose soil run the sun dries, or `u32::MAX`.
    let surface: Vec<u32> = (0..plane)
        .map(|col| {
            let floor = w.void_runs.sky_floor[col];
            if top[col] != u32::MAX || floor == 0 || floor >= height {
                return u32::MAX;
            }
            let ground = floor - 1;
            let soil = w.material[ground as usize * plane + col] == Material::Soil;
            // The window is rows `floor - rows ..= ground`; the table reaching into it keeps it wet.
            if !soil || u64::from(sat) + u64::from(rows) > u64::from(floor) {
                return u32::MAX;
            }
            ground
        })
        .collect();
    let taken = bucket_columns(w, threads, |b| {
        let mut taken = 0.0;
        for j in 0..b.chunk.columns() {
            let ground = surface[b.chunk.first + j];
            if ground == u32::MAX {
                continue;
            }
            let Some(r) = b.chunk.runs(j).rev().find(|&r| u32::from(b.chunk.slots[r].run.hi) == ground) else {
                continue;
            };
            if b.chunk.slots[r].run.material != Material::Soil {
                continue;
            }
            let window_lo = (ground + 1).saturating_sub(rows);
            let mut left = per_column;
            let layers = b.chunk.slots[r].layers as usize;
            for k in 0..layers {
                if !(left > 0.0) {
                    break;
                }
                let (n, low, high) = b.geo.unsat(b.mats, &b.chunk.slots[r], k);
                if high < window_lo {
                    break;
                }
                if n == 0 {
                    continue;
                }
                let inside = high - low.max(window_lo) + 1;
                // The sun dries the soil to the wilting point, not past it: what roots cannot
                // draw, the air does not take either (the turf's cure line and the fruit's stop
                // both lie above it).
                let slot = &b.chunk.slots[r];
                let floor = b.mats.wilting_point(slot.run.material) * f64::from(n) * b.geo.unit(b.mats, slot);
                let have = (slot.water[k] - floor).max(0.0) * f64::from(inside) / f64::from(n);
                let got = b.geo.take_raw(&mut b.chunk.slots[r], k, left.min(have));
                if got > 0.0 {
                    b.chunk.mark_layer(&b.geo, j, r, k);
                    left -= got;
                    taken += got;
                }
            }
            if left < per_column {
                b.geo.mark(b.mats, &mut b.chunk.slots[r]);
            }
        }
        taken
    });
    let total: f64 = taken.iter().sum();
    if total > 0.0 {
        w.ledger.evaporation_out += total;
        w.ledger.soil_evaporation_out += total;
        release(w, total);
    }
}

/// **The dry season's air is desert-dry; the Core takes the excess** (ECO-REBALANCE DRY-AIR,
/// Wrysk 2026-12-11, card 20261211-rv2zb): over one water step, the vapour above the target
///
/// ```text
/// target = (1 − level · (1 − dry_season_rh)) · C(temperature_c + season_c)
/// ```
///
/// goes `1 − e^(−dt / dry_air_draw_s)` of the way into the Core's reservoir
/// ([`World::reservoir_m3`]), `level` the dry season's ([`crate::weather::Climate::dry_season_level`]:
/// 0 in the wet season, so nothing moves; easing in over the lead and out over the lag) and `C`
/// what the air holds at the season's mean temperature ([`World::moisture`]'s basis, so the draw
/// follows the store, not the hour's warmth: a draw on the hour's capacity would take vapour
/// every night and give none back by day). So no cloud forms and no shower falls in the heart
/// of a dry season however much the drying land gives the air. When the season ends the Core
/// breathes the vapour back into the sky ([`core_return`]), so the wet season opens with rain
/// or storms. The cloud store is not drawn: in air this dry it burns off into vapour
/// ([`crate::weather::Climate::cloud_evaporate_min`]) and this takes that.
///
/// Only under the closed budget and with a Core that pumps the reservoir out (the Core on, the
/// stream fed from the aquifer, a spring cell): otherwise the water would have no way back.
/// `dry_season_rh` 1 or more is off.
/// Booked as [`crate::Ledger::core_drawn`] and `atmosphere_out`, so the sky's and the
/// in-world books close term for term. Scalars only: the same under either water backend.
pub fn core_draw(w: &mut World) {
    let c = &w.config;
    if !(c.closed_water_budget && c.core.enabled && c.reentry_from_aquifer && w.spring_cell.is_some()) {
        return;
    }
    let cl = &c.climate;
    // 1 (or more) is off: the cloud stage's own saturation adjustment rules the sky.
    if !(cl.dry_season_rh < 1.0) {
        return;
    }
    let level = cl.dry_season_level(&c.day, c.seed, w.tick);
    if !(level > 0.0) {
        return;
    }
    let target_rh = cl.dry_air_target(level);
    let cap = cl.capacity_m3(w.ledger.expected_total(), cl.temperature_c + w.weather.season_c);
    let excess = w.atmosphere_m3 - target_rh * cap;
    if !(excess > 0.0) {
        return;
    }
    let share = if cl.dry_air_draw_s > 0.0 { 1.0 - (-w.water_dt() / cl.dry_air_draw_s).exp() } else { 1.0 };
    let drawn = (excess * share).min(w.atmosphere_m3);
    if !(drawn > 0.0) {
        return;
    }
    w.atmosphere_m3 -= drawn;
    w.reservoir_m3 += drawn;
    w.ledger.atmosphere_out += drawn;
    w.ledger.core_drawn += drawn;
}

/// **The wet season opens with the rain the dry air lost** (ECO-REBALANCE WET-BREAK, Wrysk
/// 2026-12-14, card 20261214-s5d48): once the dry season is over (its level
/// [`crate::weather::Climate::dry_season_level`] 0, so [`core_draw`] is idle), the Core breathes
/// back into the sky the vapour it drew and has not yet returned
/// ([`crate::Ledger::core_owed`]): over one water step `1 − e^(−dt / wet_break_s)` of what it
/// owes goes out of its reservoir ([`World::reservoir_m3`]) into the atmosphere store, never more
/// than the reservoir holds over the pump's set point (`Core::reservoir_set_s` of the spring's
/// base rate), the store the spring runs on. A sky past what the air holds condenses into cloud and rains it
/// out (the cloud stage, and over `rh_max` the forced downpour), a fuller sky runs the fair
/// stretch out sooner, and a spell waiting on the sky's water can start
/// ([`crate::weather::Climate::spells`]).
///
/// Under the conditions [`core_draw`] runs under (the closed budget, the Core on, the stream fed
/// from the aquifer, a spring cell, `dry_season_rh` under 1): a world that never draws owes
/// nothing. Booked as [`crate::Ledger::core_returned`] and `atmosphere_in`, so the sky's and the
/// in-world books close term for term. Scalars only: the same under either water backend.
pub fn core_return(w: &mut World) {
    let c = &w.config;
    if !(c.closed_water_budget && c.core.enabled && c.reentry_from_aquifer && w.spring_cell.is_some()) {
        return;
    }
    let cl = &c.climate;
    if !(cl.dry_season_rh < 1.0) {
        return;
    }
    // Paid: a balance of rounding (under 1e-12 of all it ever drew) is nothing owed.
    let owed = w.ledger.core_owed();
    if !(owed > 1e-12 * w.ledger.core_drawn) {
        return;
    }
    if cl.dry_season_level(&c.day, c.seed, w.tick) > 0.0 {
        return;
    }
    let share = if cl.wet_break_s > 0.0 { 1.0 - (-w.water_dt() / cl.wet_break_s).exp() } else { 1.0 };
    // The spring's working store stays: only what the reservoir holds over the pump's set point
    // goes back, so the spring runs on through the wet season. What it cannot give now it owes
    // on, and gives at the next dry season's end (an old save's earlier draws among it).
    let set = c.core.reservoir_set_s * c.reentry_m3_per_s;
    // The relaxation's tail: once what would be left is rounding, the rest goes now.
    let want = if owed * (1.0 - share) <= 1e-12 * w.ledger.core_drawn { owed } else { owed * share };
    let back = want.min(w.reservoir_m3 - set);
    if !(back > 0.0) {
        return;
    }
    w.reservoir_m3 -= back;
    w.atmosphere_m3 += back;
    w.ledger.atmosphere_in += back;
    w.ledger.core_returned += back;
}

/// [`drain`] of one run (local slot `r` of chunk column `j`, world column `col`): what the
/// aquifer gained and the change in wet cells.
fn drain_run(b: &mut BucketCols<'_, '_>, t: &Table, flux: &[f64; MATERIALS.len()], col: usize, j: usize, r: usize) -> (f64, isize) {
    let (geo, mats) = (b.geo, b.mats);
    let run = b.chunk.slots[r].run;
    if mats.permeability_per_s(run.material) <= 0.0 {
        return (0.0, 0);
    }
    let flux = flux[run.material as usize];
    let layers = b.chunk.slots[r].layers as usize;
    let (mut gained, mut delta) = (0.0, 0isize);
    let mut below_run: Option<usize> = None;
    // The run's water before, and the run under it's once it is first fed: compared at the
    // end to mark the layers that changed.
    let before = b.chunk.slots[r].water;
    let mut below_before = None;
    for k in (0..layers).rev() {
        let slot = &b.chunk.slots[r];
        let (n, low, high) = geo.unsat(mats, slot, k);
        if n == 0 || t.submerged(high as usize) {
            continue;
        }
        let excess = geo.excess(mats, slot, k);
        if excess <= 0.0 {
            continue;
        }
        let want = excess.min(flux);
        let below = (k + 1..layers).find(|&q| geo.unsat(mats, slot, q).0 > 0);
        if let Some(q) = below {
            let (_, _, top_q) = geo.unsat(mats, slot, q);
            let slot = &mut b.chunk.slots[r];
            if t.submerged(top_q as usize) {
                // Reaching the water table: what drains recharges the aquifer.
                gained += geo.take_raw(slot, k, want);
            } else {
                let got = geo.add_raw(mats, slot, q, want);
                geo.take_raw(slot, k, got);
            }
            continue;
        }
        // The run's bottom.
        if low > u32::from(run.lo) || low == 0 {
            // On the saturated zone, or on the foundation.
            gained += geo.take_raw(&mut b.chunk.slots[r], k, want);
            continue;
        }
        let y_under = low as usize - 1;
        let under = y_under * b.plane + col;
        let m_under = b.material[under];
        if (t.submerged(y_under) && mats.pore_capacity(m_under) > 0.0) || m_under == Material::Bedrock {
            gained += geo.take_raw(&mut b.chunk.slots[r], k, want);
        } else if !m_under.is_solid() {
            // A drip into the void the run roofs.
            let f = b.free.get(under);
            let v = want.min((1.0 - f).max(0.0) * b.voxel);
            if v > 0.0 {
                let (after, got) = cubarium_rules::water::fill(f, v, b.voxel);
                b.free.set(under, after);
                b.marks.mark(col, y_under);
                if f <= 0.0 && after > 0.0 {
                    b.wet[j * b.words + y_under / MASK_ROWS] |= 1u128 << (y_under % MASK_ROWS);
                    delta += 1;
                }
                geo.take_raw(&mut b.chunk.slots[r], k, got);
            }
        } else if let Some(rb) = b.chunk.runs(j).find(|&q| u32::from(b.chunk.slots[q].run.hi) + 1 == low) {
            // Into the top of the run of another material under it (always a lower slot).
            let (lower, upper) = b.chunk.slots.split_at_mut(r);
            if below_before.is_none() {
                below_before = Some(lower[rb].water);
            }
            let got = geo.add_raw(mats, &mut lower[rb], 0, want);
            geo.take_raw(&mut upper[0], k, got);
            below_run = Some(rb);
        }
    }
    geo.mark(mats, &mut b.chunk.slots[r]);
    if let Some(rb) = below_run {
        geo.mark(mats, &mut b.chunk.slots[rb]);
    }
    for (q, was) in [(r, Some(before)), (below_run.unwrap_or(r), below_before)] {
        let Some(was) = was else { continue };
        let now = b.chunk.slots[q].water;
        for k in 0..crate::soil::MAX_LAYERS {
            if now[k].to_bits() != was[k].to_bits() {
                b.chunk.mark_layer(&geo, j, q, k);
            }
        }
    }
    (gained, delta)
}

/// What comes out of the spring cell: the aquifer's own head-driven seep, and — under the
/// closed cycle — the [`reentry`] stream on top of it.
///
/// One phase, not two, so `cubarium-voxel-sim`'s schedule stays the same chain of public
/// phases as [`step`] without having to learn a new one. They are the same cell and the
/// same emergence rule; only the store they draw on differs.
///
/// **With the virtual pipes** ([`crate::Pipes::enabled`]) both parts are delivered every
/// substep instead, a substep's share at a time, by [`spring_substep`] inside the exchange,
/// and spread over the spring's pool; this phase then only reads the tick's delivery back
/// as the stream's rate.
pub fn spring(w: &mut World) {
    #[cfg(feature = "profile")]
    let census = crate::profile::census::before(w, crate::profile::census::Tag::Spring);
    crate::voxel_phase!(Spring, {
        if w.config.pipes.enabled {
            w.weather.stream_m3_s = std::mem::take(&mut w.spring_tick_m3) / w.water_dt();
        } else {
            aquifer_seep(w, 1.0);
            reentry(w);
            raised_feed(w, 1.0, &mut Vec::new());
        }
    });
    #[cfg(feature = "profile")]
    crate::profile::census::after(w, census);
}

/// **The spring's substep** (PIPES): `1 / water_substeps` of the tick's aquifer seep and
/// stream, delivered now over the spring's pool ([`emerge_pool`]), so the source is a steady
/// inflow the pipes carry away rather than a pulse at the end of the tick. Returns the
/// columns it delivered into (a sleeper among them wakes).
fn spring_substep(w: &mut World) -> Vec<usize> {
    let frac = 1.0 / f64::from(w.config.water_substeps.max(1));
    let mut cols = Vec::new();
    aquifer_seep_into(w, frac, &mut cols);
    let got = reentry_volume(w, frac, &mut cols);
    w.spring_tick_m3 += got;
    raised_feed(w, frac, &mut cols);
    cols
}

/// **The raised lakes' own springs** (RAISED-LAKES, [`crate::raised::RaisedLake::feed_m3_per_s`]):
/// `frac` of a tick's feed for each declared lake, out of the aquifer above the stream's floor
/// ([`crate::Config::reentry_floor_head_m`], the floor the aquifer-fed stream keeps), delivered
/// at the lake's declared cell over its pool as the spring's is. An internal transfer, as the
/// head-driven seep is; what could not be placed stays in the aquifer. The volume placed.
fn raised_feed(w: &mut World, frac: f64, cols: &mut Vec<usize>) -> f64 {
    raised_feed_deliver(w, frac, cols, &mut spring_emerge)
}

/// [`raised_feed`] through `deliver` (GPU-WATER-D: the GPU backend records the wants instead).
///
/// **With the Core's drawdown** ([`crate::Core::drawdown`]) the feeds run with the Core's pump:
/// at [`crate::Core::dry_pump_share`] of their rate in a dry season (none by default, so the
/// tarn's outflow and its fall stop), and down to the drawdown's low-water floor rather than
/// the stream's, so they restart with the pump while the table is still coming back.
fn raised_feed_deliver(w: &mut World, frac: f64, cols: &mut Vec<usize>, deliver: &mut SpringDelivery<'_>) -> f64 {
    let mut placed = 0.0;
    if w.config.raised_lakes.is_empty() {
        return placed;
    }
    let drawdown = Drawdown::of(w);
    let share = match drawdown {
        Some(_) if w.config.climate.in_dry_season(&w.config.day, w.config.seed, w.tick) => w.config.core.dry_pump_share,
        _ => 1.0,
    };
    let floor = drawdown.map_or_else(|| w.config.aquifer_volume_for_head(w.config.reentry_floor_head_m), |d| d.floor_m3);
    for k in 0..w.config.raised_lakes.len() {
        let lake = w.config.raised_lakes[k];
        if !(lake.feed_m3_per_s * share > 0.0) {
            continue;
        }
        let spare = w.aquifer_m3 - floor;
        if !(spare > 0.0) {
            break;
        }
        let want = (lake.feed_m3_per_s * share * w.water_dt() * frac).min(spare);
        let got = deliver(w, lake.cell(), want, cols);
        w.aquifer_m3 -= got;
        placed += got;
    }
    placed
}

/// The head-driven part: water the aquifer pushes up while its table stands over the cell,
/// `frac` of a tick's worth.
fn aquifer_seep(w: &mut World, frac: f64) {
    aquifer_seep_into(w, frac, &mut Vec::new());
}

fn aquifer_seep_into(w: &mut World, frac: f64, cols: &mut Vec<usize>) {
    aquifer_seep_deliver(w, frac, cols, &mut spring_emerge);
}

type SpringDelivery<'a> = dyn FnMut(&mut World, (u32, u32, u32), f64, &mut Vec<usize>) -> f64 + 'a;

fn aquifer_seep_deliver(w: &mut World, frac: f64, cols: &mut Vec<usize>, deliver: &mut SpringDelivery<'_>) -> f64 {
    let Some((x, y, z)) = w.spring_cell else {
        return 0.0;
    };
    if w.aquifer_m3 <= 0.0 || w.config.spring_k_m2_per_s <= 0.0 {
        return 0.0;
    }
    if y >= w.config.height || z >= w.config.depth {
        return 0.0;
    }
    let head = w.config.aquifer_head_m(w.aquifer_m3);
    let h_spring = y as f64 * w.config.voxel_m;
    let drive = (head - h_spring).max(0.0);
    if drive <= 0.0 {
        return 0.0;
    }
    let want = (w.config.spring_k_m2_per_s * drive * w.water_dt() * frac).min(w.aquifer_m3);
    let got = deliver(w, (x, y, z), want, cols);
    w.aquifer_m3 -= got;
    got
}

/// The spring's delivery: into its pool with the pipes ([`emerge_pool`]), else [`emerge`]
/// at the cell. What it actually placed.
fn spring_emerge(w: &mut World, cell: (u32, u32, u32), want: f64, cols: &mut Vec<usize>) -> f64 {
    if w.config.pipes.enabled {
        emerge_pool(w, cell, want, cols)
    } else {
        emerge(w, cell, want)
    }
}

/// **Water pushed out over the spring's pool** (PIPES): when the spring cell lies in its
/// column's sky-open run and that column holds standing water, `want` is shared evenly over
/// the pool — the spring column and the standing water joined to it over a submerged face
/// (both surfaces above the face's sill), nearest first, at most
/// [`crate::Pipes::spring_pool_columns`] columns — each share entering at its column's
/// surface. A dry pool, or a spring under a roof, takes it all at the cell ([`emerge`]).
/// Whatever a column could not take stays with the caller, as [`emerge`]'s does.
fn emerge_pool(w: &mut World, (x, y, z): (u32, u32, u32), want: f64, cols: &mut Vec<usize>) -> f64 {
    if !(want > 0.0) {
        return 0.0;
    }
    w.ensure_void_runs();
    begin(w);
    let grid = w.config.water_grid();
    let (plane, words) = (grid.plane(), grid.mask_words());
    let col = z as usize * grid.width + x as usize;
    let Some(masks) = w.wet.columns() else {
        cols.push(col);
        return emerge(w, (x, y, z), want);
    };
    let sky = &w.void_runs.sky_floor;
    let surface = |c: usize| {
        cubarium_rules::water::pipes::stack(grid, c, sky[c], &masks[c * words..(c + 1) * words], &w.free)
    };
    let standing = surface(col).filter(|&(_, eta)| y >= sky[col] && eta > f64::from(sky[col]));
    let Some((top, eta0)) = standing else {
        cols.push(col);
        return emerge(w, (x, y, z), want);
    };
    let cap = w.config.pipes.spring_pool_columns.max(1) as usize;
    let mut pool: Vec<(usize, u32)> = vec![(col, top)];
    let mut eta = vec![eta0];
    let mut k = 0;
    while k < pool.len() && pool.len() < cap {
        let (c, _) = pool[k];
        for n in grid.neighbours(c) {
            if n == cubarium_rules::water::NONE || pool.len() >= cap || pool.iter().any(|&(p, _)| p == n) {
                continue;
            }
            let Some((t, e)) = surface(n) else { continue };
            let sill = f64::from(sky[c].max(sky[n]));
            if eta[k] > sill && e > sill {
                pool.push((n, t));
                eta.push(e);
            }
        }
        k += 1;
    }
    let share = want / pool.len() as f64;
    let mut got = 0.0;
    for &(c, t) in &pool {
        cols.push(c);
        let (cx, cz) = ((c % grid.width) as u32, (c / grid.width) as u32);
        let _ = plane;
        got += emerge(w, (cx, t.min(w.config.height - 1), cz), share);
    }
    got
}

/// Water pushed out at a named cell, and what it actually took.
///
/// It emerges at the cell and, if that is already brim full, in the cells above it: a
/// spring under standing water still reaches the surface. A **solid roof** over the seep
/// stops it there, and whatever could not be pushed out is not withdrawn — the caller
/// subtracts only the return value, so a blocked spring keeps its water in its store.
fn emerge(w: &mut World, (x, y, z): (u32, u32, u32), want: f64) -> f64 {
    let mut moved = 0.0;
    for at in y..w.config.height {
        let i = w.config.index(x as i64, at, z);
        if w.material[i].is_solid() {
            break;
        }
        moved += add_free(w, i, want - moved);
        if want - moved <= 1e-15 {
            break;
        }
    }
    moved
}

/// **River re-entry**: the closed cycle's second return path.
///
/// Route B lifts water into one lumped store and rains it back as showers. That is a
/// whole ring's weather arriving as weather, and it leaves the top of a tiered landscape
/// with nothing running through it. So the store also feeds a **stream at the spring
/// cell** — Wrysk, 2026-09-21: "water features on other levels, waterfalls possibly even
/// (works well if the only outlet is on the bottom most lake)". The ring is a slice of a
/// wider world: the river that leaves at the bottom lake re-enters at the top.
///
/// It draws [`crate::Config::reentry_m3_per_s`] per second while the store stands **above
/// RH [`crate::weather::STREAM_FLOOR_RH`]** ([`World::stream_floor_m3`]), and never below it,
/// so the stream can never take the whole sky. Booked as
/// [`crate::Ledger::reentry_in`] and `atmosphere_out`, so the conservation identity holds
/// term for term. The aquifer-driven [`spring`] is untouched and adds to it. Nothing here
/// is rain, so `is_raining` does not see it. The open budget has no store and is ignored.
pub fn reentry(w: &mut World) {
    let got = reentry_volume(w, 1.0, &mut Vec::new());
    w.weather.stream_m3_s = got / w.water_dt();
}

/// What [`reentry`] delivers over `frac` of a tick, booked; the volume, m³.
fn reentry_volume(w: &mut World, frac: f64, cols: &mut Vec<usize>) -> f64 {
    reentry_deliver(w, frac, cols, &mut spring_emerge)
}

fn reentry_deliver(w: &mut World, frac: f64, cols: &mut Vec<usize>, deliver: &mut SpringDelivery<'_>) -> f64 {
    {
        if w.config.reentry_m3_per_s <= 0.0 {
            return 0.0;
        }
        let Some((x, y, z)) = w.spring_cell else {
            return 0.0;
        };
        if y >= w.config.height || z >= w.config.depth {
            return 0.0;
        }
        // **Groundwater**, when the world asks for it: the stream is the aquifer emerging,
        // an internal transfer the ledger has nothing to say about, and the weather keeps
        // every drop of its own store. It stops at the floor the world set, so it cannot
        // pump the water table out from under the lake.
        if w.config.reentry_from_aquifer && w.config.core.enabled {
            return core_pump(w, (x, y, z), frac, cols, deliver);
        }
        if w.config.reentry_from_aquifer {
            let floor = w.config.aquifer_volume_for_head(w.config.reentry_floor_head_m);
            let spare = w.aquifer_m3 - floor;
            if spare <= 0.0 {
                return 0.0;
            }
            let want = (stream_m3_per_s(w) * w.water_dt() * frac).min(spare);
            let got = deliver(w, (x, y, z), want, cols);
            w.aquifer_m3 -= got;
            return got;
        }
        if !w.config.closed_water_budget {
            return 0.0;
        }
        let floor = w.stream_floor_m3();
        let spare = w.atmosphere_m3 - floor;
        if spare <= 0.0 {
            return 0.0;
        }
        let want = (stream_m3_per_s(w) * w.water_dt() * frac).min(spare);
        let got = deliver(w, (x, y, z), want, cols);
        if got > 0.0 {
            w.atmosphere_m3 -= got;
            w.ledger.atmosphere_out += got;
            w.ledger.reentry_in += got;
        }
        got
    }
}

/// **The Core** (CORE-SEASON, [`crate::Config::core`]): the aquifer seeps into its
/// reservoir and its pump lifts the stream out at the spring cell.
///
/// The seep runs at `seep_per_pump` base flows while the water table stands above the
/// stream's floor, up to the reservoir's set point outside a dry season (so the wet
/// season's stream is the spring's own, the reservoir a pass-through and a storm buffer)
/// and up to its capacity inside one (the season's draw on the table). The pump runs at the
/// base flow swollen by the storm, plus the return surge while the reservoir stands over its
/// set point, and at `dry_pump_share` of the swollen flow inside a season; never more than
/// the reservoir holds. A blocked spring keeps its water in the reservoir.
///
/// `frac` of a tick's seep and pump (PIPES: every substep's share, delivered over the
/// spring's pool by [`spring_emerge`]); what the pump placed, m³.
fn core_pump(w: &mut World, cell: (u32, u32, u32), frac: f64, cols: &mut Vec<usize>, deliver: &mut SpringDelivery<'_>) -> f64 {
    let core = w.config.core;
    let base = w.config.reentry_m3_per_s;
    let dt = w.water_dt() * frac;
    let season = w.config.climate.in_dry_season(&w.config.day, w.config.seed, w.tick);
    let set = core.reservoir_set_s * base;
    let cap = core.reservoir_cap_s.max(core.reservoir_set_s) * base;
    let drawdown = Drawdown::of(w);

    // The seep. With the drawdown a dry season's is the steady draw down to the low-water
    // floor; otherwise out of the aquifer above the stream's floor, up to the set point (and
    // in a dry season up to the capacity).
    let seep = match drawdown {
        Some(d) if season => (d.draw_m3_per_s * dt).min(w.aquifer_m3 - d.floor_m3),
        _ => {
            let floor = w.config.aquifer_volume_for_head(w.config.reentry_floor_head_m);
            let room = (if season { cap } else { set }) - w.reservoir_m3;
            (core.seep_per_pump * base * dt).min(room).min(w.aquifer_m3 - floor)
        }
    };
    if seep > 0.0 {
        w.aquifer_m3 -= seep;
        w.reservoir_m3 += seep;
        w.ledger.core_seep += seep;
    }

    // The pump.
    let rate = core_pump_rate(w);

    // The drawdown's return: while the pump runs outside a dry season, the store over the
    // set point goes back into the aquifer at a steady rate. Booked as negative seep, so
    // `core_seep` is the net flow into the reservoir and its identity holds.
    if let Some(d) = drawdown
        && !season
        && rate > 0.0
    {
        let back = (d.return_m3_per_s * dt).min(w.reservoir_m3 - set);
        if back > 0.0 {
            w.reservoir_m3 -= back;
            w.aquifer_m3 += back;
            w.ledger.core_seep -= back;
        }
    }

    let want = (rate * dt).min(w.reservoir_m3);
    if !(want > 0.0) {
        return 0.0;
    }
    let got = deliver(w, cell, want, cols);
    w.reservoir_m3 -= got;
    w.ledger.core_pumped += got;
    got
}

/// **The Core's drawdown** in force on this world ([`crate::Core::drawdown`]), its rates in
/// m³/s and its floor as an aquifer volume. `None` where it does not act: the Core or the
/// drawdown off, a stream not fed from the aquifer, or a lake with no datum to measure the
/// floor from.
#[derive(Clone, Copy, Debug)]
struct Drawdown {
    /// The aquifer store at the low-water floor.
    floor_m3: f64,
    /// The dry season's draw.
    draw_m3_per_s: f64,
    /// The return.
    return_m3_per_s: f64,
}

impl Drawdown {
    fn of(w: &World) -> Option<Drawdown> {
        let c = &w.config;
        let core = c.core;
        if !(core.enabled && core.drawdown && c.reentry_from_aquifer) {
            return None;
        }
        let datum = w.lake_datum_y?;
        let per_s = table_m3_per_m(w) / c.day.day_s();
        Some(Drawdown {
            floor_m3: c.aquifer_volume_for_head(f64::from(datum) * c.voxel_m - core.low_water_m),
            draw_m3_per_s: core.dry_draw_m_per_day.max(0.0) * per_s,
            return_m3_per_s: core.return_m_per_day.max(0.0) * per_s,
        })
    }
}

/// The water a metre of the table holds with the lake full: the aquifer's pore space and the
/// lake's area at its datum (every floor cell of [`World::lake_drain`]), m³ per metre.
fn table_m3_per_m(w: &World) -> f64 {
    w.config.aquifer_volume_for_head(1.0) + lake_area_m2(w)
}

fn lake_area_m2(w: &World) -> f64 {
    w.lake_drain.len() as f64 * w.config.cell_area()
}

/// The lake's floor link, m³/s per metre of head: [`crate::Config::lake_drain_m2_per_s`], or
/// with the Core's drawdown at least what keeps the lake within [`crate::Core::lake_lag_m`]
/// of a table moving at the faster of the draw and the return. The link is shared over
/// every floor cell, so a lake standing `lag` over the table passes `k · lag · wet share`,
/// and its wet area falls `wet share · area · rate`: the lag is `area · rate / k`, however
/// much of the bed is dry. No link (zero) stays none.
pub fn lake_link_m2_per_s(w: &World) -> f64 {
    let k = w.config.lake_drain_m2_per_s;
    let core = w.config.core;
    if !(k > 0.0 && core.lake_lag_m > 0.0) || Drawdown::of(w).is_none() {
        return k;
    }
    let rate = core.dry_draw_m_per_day.max(core.return_m_per_day).max(0.0) / w.config.day.day_s();
    k.max(lake_area_m2(w) * rate / core.lake_lag_m)
}

/// The Core's instantaneous pump rate, shared by live delivery and the geometric pour.
fn core_pump_rate(w: &World) -> f64 {
    let core = w.config.core;
    let base = w.config.reentry_m3_per_s;
    let swollen = stream_m3_per_s(w);
    if w.config.climate.in_dry_season(&w.config.day, w.config.seed, w.tick) {
        core.dry_pump_share * swollen
    } else {
        let over = w.reservoir_m3 - core.reservoir_set_s * base;
        let band = core.surge_band_s * base;
        let surge = if over > 0.0 && band > 0.0 { (over / band).min(1.0) } else if over > 0.0 { 1.0 } else { 0.0 };
        swollen + core.surge_per_pump * base * surge
    }
}

/// Charge a geometric founding course with the spring's own supply over `seconds`.
/// No clock or water phase is stepped. The ordinary delivery functions keep their source,
/// floor, Core and ledger rules; only the destination is the caller's course.
pub(crate) fn founding_stream_take(w: &mut World, seconds: f64, budget: f64) -> f64 {
    let mut left = budget;
    let mut collect = |_: &mut World, _: (u32, u32, u32), want: f64, _: &mut Vec<usize>| {
        let got = want.min(left.max(0.0));
        left -= got;
        got
    };
    let frac = seconds / w.water_dt();
    let mut cols = Vec::new();
    let seep = aquifer_seep_deliver(w, frac, &mut cols, &mut collect);
    seep + reentry_deliver(w, frac, &mut cols, &mut collect)
}

/// Instantaneous source rate used to size the founded course. Availability and all actual
/// withdrawals are checked by `founding_stream_take` (a thin source scales the course).
pub(crate) fn founding_stream_rate(w: &World) -> f64 {
    let Some((_, y, z)) = w.spring_cell else {
        return 0.0;
    };
    if y >= w.config.height || z >= w.config.depth {
        return 0.0;
    }
    let c = &w.config;
    let seep = c.spring_k_m2_per_s.max(0.0) * (c.aquifer_head_m(w.aquifer_m3) - f64::from(y) * c.voxel_m).max(0.0);
    let reentry = if c.reentry_from_aquifer {
        let floor = c.aquifer_volume_for_head(c.reentry_floor_head_m);
        if w.aquifer_m3 > floor || (c.core.enabled && w.reservoir_m3 > 0.0) {
            if c.core.enabled {
                core_pump_rate(w)
            } else {
                stream_m3_per_s(w)
            }
        } else {
            0.0
        }
    } else if c.closed_water_budget && w.atmosphere_m3 > w.stream_floor_m3() {
        stream_m3_per_s(w)
    } else {
        0.0
    };
    seep + reentry.max(0.0)
}

/// The stream's asked-for flow: [`crate::Config::reentry_m3_per_s`] swollen by the storm
/// (`crate::weather`, the stream swell).
fn stream_m3_per_s(w: &World) -> f64 {
    w.config.reentry_m3_per_s * (1.0 + w.weather.swell.max(0.0))
}

// The weir's share of a brim-full sill cell per tick is `Config::outlet_weir_per_tick`.

/// **The lake's floor drain**: a lake joined to the aquifer through its bed, at every
/// cell of [`World::lake_drain`]. Water passes whichever way the heads say — down into the
/// aquifer while the lake stands above the water table, up into it while the table stands
/// above the lake — at [`crate::Config::lake_drain_m2_per_s`] per metre of difference,
/// shared across the floor so no one column has to carry it. So the lake is the water
/// table showing, and it rises and falls with it rather than standing at a sill. With the
/// aquifer-fed stream ([`reentry`]) it closes the river's loop underground: out through
/// the lake floor, up at the spring.
///
/// Run inside the outlet phase, so `cubarium-voxel-sim`'s schedule keeps its chain of
/// public phases. Internal both ways, so the ledger has nothing to book.
fn lake_drain(w: &mut World, dt: f64) {
    let n = w.lake_drain.len();
    let k = lake_link_m2_per_s(w);
    if n == 0 || k <= 0.0 {
        return;
    }
    let lake_area = n as f64 * w.config.cell_area();
    let aquifer_storage = w.config.aquifer_volume_for_head(1.0);
    // Moving this many m³ per metre of head closes the gap of a level lake.
    let equilibrium = (lake_area.recip() + aquifer_storage.recip()).recip();
    let step_dt = w.water_dt();
    let steps = (dt / step_dt).round() as u32;
    let conductance = k * step_dt;
    // Group water steps only while the omitted head updates are small. For m steps
    // of size r = dt/tau, 1 - (1-r)^m >= m*r*(1 - (m-1)*r/2). This bound keeps
    // the excess transfer of a group under 2%, including when m is large.
    let group = (1.0 + 0.035 * equilibrium / conductance).min(f64::from(steps)) as u32;
    // If even one water step is stiffer than the relaxation time, settle up
    // to equilibrium. A longer Euler step would reverse the head difference.
    let share = |steps| (conductance * f64::from(steps)).min(equilibrium) / n as f64;
    if group == steps {
        lake_drain_step(w, share(steps), None);
        return;
    }

    // Only the substeps see intermediate fills. The sleep journal and GPU upload see
    // each changed cell once, through the ordinary free-water write path.
    let mut fills = rustc_hash::FxHashMap::default();
    let mut left = steps;
    while left > 0 {
        let count = left.min(group);
        lake_drain_step(w, share(count), Some(&mut fills));
        left -= count;
    }
    for (i, fill) in fills {
        w.free.set(i, fill);
        w.wet.set(i, fill > 0.0);
    }
}

fn lake_drain_step(w: &mut World, share: f64, mut fills: Option<&mut rustc_hash::FxHashMap<usize, f64>>) {
    #[cfg(test)]
    outlet_tests::LAKE_COLUMNS_VISITED.with(|count| count.set(count.get() + w.lake_drain.len()));
    let (h, d, vm) = (w.config.height, w.config.depth, w.config.voxel_m);
    let unit = w.config.voxel_volume();
    let stride = w.config.width as usize * d as usize;
    let table_m = w.config.aquifer_head_m(w.aquifer_m3);
    // Settle the sum of the cell receipts once, so small transfers combine before
    // being rounded against the full aquifer store.
    let mut aquifer_delta = 0.0;
    for c in 0..w.lake_drain.len() {
        let (x, y, z) = w.lake_drain[c];
        if y >= h || z >= d {
            continue;
        }
        let bottom = w.config.index(x as i64, y, z);
        if w.material[bottom].is_solid() {
            continue;
        }
        let at = |yy| bottom + (yy - y) as usize * stride;
        let read = |yy| {
            let i = at(yy);
            fills.as_ref().and_then(|fills| fills.get(&i)).copied().unwrap_or(w.free[i])
        };
        // The surface over this cell: the top of the water standing in its column.
        let mut top = y;
        let mut depth = 0.0;
        let mut fill = read(top);
        while top + 1 < h && fill >= 0.99 && !w.material[at(top + 1)].is_solid() {
            depth += fill;
            top += 1;
            fill = read(top);
        }
        // Count the actual fills, so passing the near-full threshold into an empty
        // cell above cannot jump the head past equilibrium.
        let surface_m = (f64::from(y) + depth + fill.clamp(0.0, 1.0)) * vm;
        let flow = share * (surface_m - table_m);
        if flow > 0.0 {
            // Down: taken off the top of the column.
            let mut moved = 0.0;
            for yy in (y..=top).rev() {
                moved += lake_drain_cell(w, fills.as_deref_mut(), at(yy), unit, moved - flow);
                if flow - moved <= 1e-15 {
                    break;
                }
            }
            aquifer_delta += moved;
        } else if flow < 0.0 {
            // Up: the aquifer pushes into the lake through its floor.
            let want = (-flow).min((w.aquifer_m3 + aquifer_delta).max(0.0));
            let mut moved = 0.0;
            for yy in y..h {
                let i = at(yy);
                if w.material[i].is_solid() {
                    break;
                }
                moved += lake_drain_cell(w, fills.as_deref_mut(), i, unit, want - moved);
                if want - moved <= 1e-15 {
                    break;
                }
            }
            aquifer_delta -= moved;
        }
    }
    w.aquifer_m3 += aquifer_delta;
}

fn lake_drain_cell(
    w: &mut World,
    fills: Option<&mut rustc_hash::FxHashMap<usize, f64>>,
    i: usize,
    unit: f64,
    change: f64,
) -> f64 {
    let Some(fills) = fills else {
        return if change > 0.0 { add_free(w, i, change) } else { take_free(w, i, -change) };
    };
    let before = fills.get(&i).copied().unwrap_or(w.free[i]);
    let (after, moved) = if change > 0.0 {
        cubarium_rules::water::fill(before, change, unit)
    } else {
        cubarium_rules::water::empty(before, -change, unit)
    };
    if moved > 0.0 {
        fills.insert(i, after);
    }
    moved
}

/// Whether `CUBARIUM_OUTLET_TRACE` asked the outlet to say what it takes and what stands
/// around it. Read once: this sits in the tick.
///
/// The outlet is the hardest phase to watch from outside, because it runs **last** and
/// leaves its cell empty — 4000 ticks of the panel's lake draining looked, from any
/// sample taken between ticks, like a sill that never held a drop (T5). This is how T6
/// found out otherwise.
fn outlet_trace() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("CUBARIUM_OUTLET_TRACE").is_some())
}

/// Run the sill weir on this water step and the floor drain on its slow-water phase.
pub fn outlet(w: &mut World) {
    let every = w.slow_water_steps();
    let step = w.tick / u64::from(w.water_every());
    let seepage_due = w.water_due()
        && crate::cadence::on_phase(step, u64::from(every), crate::cadence::LAKE_SEEPAGE);
    let seepage_dt = seepage_due.then(|| w.water_dt() * f64::from(every));
    outlet_with(w, 1, seepage_dt);
}

/// Replay `steps` unbatched outlet water steps on the water currently present (at least one).
/// Recompute the lake/aquifer heads, weir head and rate ceiling after every transfer;
/// scaling a single withdrawal can empty a cell that per-step draws would leave wet.
/// This cannot replay intervening inflow or exchange, so the live schedules call
/// [`outlet`] on the water clock.
pub fn outlet_over(w: &mut World, steps: u32) {
    outlet_with(w, steps.max(1), Some(w.water_dt()));
}

fn outlet_with(w: &mut World, steps: u32, seepage_dt: Option<f64>) {
    #[cfg(feature = "profile")]
    let census = crate::profile::census::before(w, crate::profile::census::Tag::Outlet);
    crate::voxel_phase!(Outlet, {
        for _ in 0..steps {
            if let Some(dt) = seepage_dt {
                lake_drain(w, dt);
            }
            outlet_step(w);
        }
    });
    #[cfg(feature = "profile")]
    crate::profile::census::after(w, census);
}

/// The weir's withdrawal in one water step.
fn outlet_step(w: &mut World) {
    if !w.outlet_open {
        return;
    }
    let Some((x, y, z)) = w.outlet_cell else {
        return;
    };
    if y >= w.config.height || z >= w.config.depth {
        return;
    }
    let i = w.config.index(x as i64, y, z);
    let want = w.config.outlet_m3_per_s * w.water_dt();
    if outlet_trace() && w.free[i] > 0.0 {
        let c = &w.config;
        let plane = c.width as usize * c.depth as usize;
        let at = |j: usize| w.free.get(j).copied().unwrap_or(0.0);
        let solid_below = i >= plane && w.material[i - plane].is_solid();
        eprintln!(
            "TRACE tick {} sill ({x},{y},{z}) free {:.5} floor_solid {solid_below} | \
             below {:.5} above {:.5} x- {:.5} x+ {:.5} z+ {:.5}",
            w.tick,
            w.free[i],
            if i >= plane { at(i - plane) } else { 0.0 },
            at(i + plane),
            at(c.index(x as i64 - 1, y, z)),
            at(c.index(x as i64 + 1, y, z)),
            c.index_at(x as i64, y, i64::from(z) + 1).map_or(0.0, at),
        );
    }
    // **A weir, not a straw.** `outlet_m3_per_s` is a hard 0.05, which on `small` is
    // 1.28 voxels a tick: once any water reaches the sill it empties its own cell and
    // whatever the exchange levels back into it, tick after tick, and the lake goes
    // with it. Measured on the panel's seed: 0.687 m³ exported against 0.012 m³ of
    // stream, and with the stream off — no disturbance to reach the sill at all —
    // nothing left and the lake held 99 % (T6).
    //
    // So the sill passes what a weir passes: a discharge that falls away with the
    // head over it, `free^1.5`, which is a trickle for a film and a real flow for a
    // brim-full cell. `outlet_m3_per_s` stays as the ceiling, so nothing is ever
    // faster than it was. A sill the water does not reach still exports nothing,
    // which is the whole contract.
    let head = w.free[i].clamp(0.0, 1.0);
    // A coarse training water step covers `water_every` ticks.
    let weir = w.config.outlet_weir_per_tick
        * head
        * head.sqrt()
        * w.config.voxel_volume()
        * f64::from(w.water_every());
    let lost = take_free(w, i, want.min(weir));
    w.ledger.outlet_out += lost;
    release(w, lost);
}

#[cfg(test)]
mod outlet_tests {
    use super::*;

    thread_local! {
        pub(super) static LAKE_COLUMNS_VISITED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    fn seepage_lake(every: u32) -> World {
        let mut w = World::empty(Config {
            width: 8,
            height: 5,
            depth: 2,
            voxel_m: 0.5,
            initial_aquifer_head_m: 0.25,
            aquifer_porosity: 0.35,
            lake_drain_m2_per_s: 1e-4,
            rain_m_per_s: 0.0,
            evaporation_m_per_s: 0.0,
            slow_water_every: every,
            water_backend: crate::WaterBackend::Cpu,
            ..Config::default()
        });
        let volume_m3 = w.config.voxel_volume() / 4.0;
        for z in 0..w.config.depth {
            for x in 0..w.config.width {
                w.apply(Command::SetMaterial { x: i64::from(x), y: 1, z, material: Material::Soil });
                w.apply(Command::AddWater { x: i64::from(x), y: 2, z, volume_m3 });
                w.lake_drain.push((x, 2, z));
            }
        }
        w
    }

    #[test]
    fn lake_seepage_covers_elapsed_water_steps_and_marks_only_on_its_phase() {
        let default = Config::default().slow_water_every;
        for (every, coarse) in [(1, 1), (7, 3), (default, 1)] {
            let mut slow = seepage_lake(every);
            slow.set_water_every(coarse);
            let mut each = slow.clone();
            let cols = slow.lake_drain.len();
            let (mut marked_slow, mut marked_each) = (0, 0);
            let ticks = u64::from(every * coarse) * 6;
            for tick in 0..ticks {
                let coarse_due = tick % u64::from(coarse) == 0;
                let due = coarse_due
                    && tick / u64::from(coarse) % u64::from(every) == crate::cadence::LAKE_SEEPAGE % u64::from(every);
                let before = slow.aquifer_m3;
                let surface_m = (2.0 + slow.free[slow.config.index(0, 2, 0)]) * slow.config.voxel_m;
                let head = surface_m - slow.aquifer_head_m();
                assert!(head > 0.0);
                let expected = if due {
                    slow.config.lake_drain_m2_per_s * head * DT * f64::from(every * coarse)
                } else {
                    0.0
                };

                slow.free.log_restart();
                LAKE_COLUMNS_VISITED.with(|count| count.set(0));
                if coarse_due {
                    outlet(&mut slow);
                }
                let visited = LAKE_COLUMNS_VISITED.with(|count| count.get());
                let marks = slow.free.log_take().unwrap().len();
                assert_eq!((visited, marks), if due { (cols, cols) } else { (0, 0) });
                assert!((slow.aquifer_m3 - before - expected).abs() < 1e-14,
                    "tick {tick}, period {every}, coarse stride {coarse}");
                marked_slow += marks;
                slow.advance_tick();

                each.free.log_restart();
                LAKE_COLUMNS_VISITED.with(|count| count.set(0));
                if coarse_due {
                    outlet_over(&mut each, 1);
                }
                let visited = LAKE_COLUMNS_VISITED.with(|count| count.get());
                let marks = each.free.log_take().unwrap().len();
                assert_eq!((visited, marks), if coarse_due { (cols, cols) } else { (0, 0) });
                marked_each += marks;
                each.advance_tick();
            }
            let seconds = ticks as f64 * DT;
            println!("period {every}, coarse stride {coarse}: visits and dirty marks each {:.3}/s -> {:.3}/s",
                marked_each as f64 / seconds, marked_slow as f64 / seconds);
        }
    }

    #[test]
    fn lake_seepage_credits_only_the_water_a_thin_lake_has() {
        let mut w = seepage_lake(8);
        w.tick = crate::cadence::LAKE_SEEPAGE;
        w.config.lake_drain_m2_per_s = 1e16;
        let lake = w.lake_drain.len() as f64 * w.config.voxel_volume() / 4.0;
        let before = w.aquifer_m3;
        outlet(&mut w);
        assert!(w.free.iter().all(|&f| f == 0.0));
        assert_eq!(w.aquifer_m3, before + lake);
        assert!(w.view().total_residual().abs() < 1e-14);
    }

    #[test]
    fn lake_seepage_conserves_through_cpu_water_ticks() {
        let mut w = seepage_lake(20);
        let aquifer = w.aquifer_m3;
        let total = w.view().total_water_m3();
        let mut max_residual = 0.0f64;
        for _ in 0..240 {
            w.step_with(1);
            max_residual = max_residual.max(w.view().total_residual().abs());
        }
        assert!(w.aquifer_m3 > aquifer);
        assert!(max_residual < 1e-12 * total);
        println!("240 CPU ticks: maximum residual {max_residual:.3e} m³");
    }

    #[test]
    fn lake_seepage_substeps_stop_at_equilibrium_and_mark_each_cell_once() {
        let period = 20;
        for table in [1.0, 1.25] {
            let mut w = seepage_lake(period);
            w.config.lake_drain_m2_per_s = 1e3;
            w.tick = crate::cadence::LAKE_SEEPAGE;
            w.aquifer_m3 = w.config.aquifer_volume_for_head(table);
            let total = w.view().stored_m3();
            // The two stores share a surface of 1.125 m and a table at `table`.
            // The common head is their storage-weighted average (4 and 1.4 m³/m).
            let common = (4.0 * 1.125 + 1.4 * table) / 5.4;
            let n = w.lake_drain.len();
            w.free.log_restart();
            LAKE_COLUMNS_VISITED.with(|count| count.set(0));
            outlet(&mut w);
            assert!((w.aquifer_head_m() - common).abs() < 1e-12);
            for &(x, y, z) in &w.lake_drain {
                let fill = w.free[w.config.index(i64::from(x), y, z)];
                assert!(((f64::from(y) + fill) * w.config.voxel_m - common).abs() < 1e-12);
            }
            assert!((w.view().stored_m3() - total).abs() < 1e-12);
            assert_eq!(w.free.log_take().unwrap().len(), n);
            let visited = LAKE_COLUMNS_VISITED.with(|count| count.get());
            assert!(visited > n && visited <= n * period as usize);
        }
    }

    #[test]
    fn outlet_over_replays_each_transfer_with_the_current_heads() {
        for n in [0u32, 1, 8, 20] {
            for every in [1, 3] {
                for open in [false, true] {
                    for head in [0.0, 1.0] {
                        for ceiling in [1e-4, 1.0] {
                            let mut lump = World::empty(Config {
                                width: 1,
                                height: 4,
                                depth: 1,
                                voxel_m: 0.25,
                                initial_aquifer_head_m: head,
                                aquifer_porosity: 1.0,
                                lake_drain_m2_per_s: 0.1,
                                outlet_weir_per_tick: 0.2,
                                outlet_m3_per_s: ceiling,
                                closed_water_budget: true,
                                slow_water_every: 1,
                                ..Config::default()
                            });
                            lump.set_water_every(every);
                            lump.lake_drain = vec![(0, 1, 0)];
                            lump.set_outlet_cell(Some((0, 1, 0)));
                            lump.apply(Command::SetOutlet { open });
                            let v = 0.8 * lump.config.voxel_volume();
                            lump.apply(Command::AddWater {
                                x: 0,
                                y: 1,
                                z: 0,
                                volume_m3: v,
                            });
                            let before = lump.view().stored_m3();
                            let mut each = lump.clone();
                            outlet_over(&mut lump, n);
                            for _ in 0..n.max(1) {
                                outlet(&mut each);
                            }
                            assert!(
                                lump.save() == each.save(),
                                "n={n}, every={every}, open={open}, head={head}, ceiling={ceiling}"
                            );
                            assert!(
                                (lump.view().stored_m3() - before).abs() > 0.0 || !open,
                                "fixture: an open outlet exports water"
                            );
                            assert!(lump.view().total_residual().abs() <= 1e-12);
                        }
                    }
                }
            }
        }
    }
}

// ---------------------------------------------------------------- commands

/// Apply one command, and return the receipt.
///
/// Commands take effect **now**, at the point of the call, whether or not a frontend
/// has the world paused: nothing is queued for the next tick. The receipt is the volume
/// in cubic metres the world actually accepted, signed: positive for water that went in,
/// negative for a `ChargeAquifer` or `WithdrawPore` withdrawal, and capped by what was
/// really there — the room in the cell, the reachable sky-exposed cells, the aquifer's
/// own stock, the pore water in the one voxel. What was asked for and not accepted is
/// the difference between the two, and it is simply refused, never stored elsewhere.
///
/// Non-water commands (`SetMaterial`, `SetOutlet`) always return zero.
///
/// A malformed amount — non-finite, or negative for anything but `ChargeAquifer` — is
/// refused whole: the receipt is zero and nothing at all is booked, so a refused rain
/// pulse or addition never reaches `Ledger::rain_in` or `Ledger::user_in`.
pub fn apply(world: &mut World, command: Command) -> f64 {
    match command {
        Command::RainPulse { volume_m3 } => {
            if !volume_m3.is_finite() || volume_m3 <= 0.0 {
                return 0.0;
            }
            #[cfg(feature = "profile")]
            let census = crate::profile::census::before(world, crate::profile::census::Tag::Rain);
            let got = rain_pulse(world, volume_m3);
            #[cfg(feature = "profile")]
            crate::profile::census::after(world, census);
            got
        }
        Command::AddWater { x, y, z, volume_m3 } => {
            if !volume_m3.is_finite() || volume_m3 < 0.0 {
                return 0.0;
            }
            if y >= world.config.height || z >= world.config.depth {
                return 0.0;
            }
            let i = world.config.index(x, y, z);
            let got = add_free(world, i, volume_m3);
            world.ledger.user_in += got;
            got
        }
        Command::RemoveWater { x, y, z, volume_m3 } => {
            if !volume_m3.is_finite() || volume_m3 < 0.0 {
                return 0.0;
            }
            if y >= world.config.height || z >= world.config.depth {
                return 0.0;
            }
            let i = world.config.index(x, y, z);
            let got = take_free(world, i, volume_m3);
            world.ledger.user_in -= got;
            -got
        }
        Command::WithdrawPore { x, y, z, volume_m3 } => {
            if !volume_m3.is_finite() || volume_m3 < 0.0 {
                return 0.0;
            }
            if y >= world.config.height || z >= world.config.depth {
                return 0.0;
            }
            let i = world.config.index(x, y, z);
            // Capped by the stock in this one voxel: `take_root_water` returns what it
            // moved, which is zero where there is no pore space at all.
            let got = take_root_water(world, i, volume_m3);
            world.ledger.transpiration_out += got;
            release(world, got);
            -got
        }
        Command::SetMaterial { x, y, z, material } => {
            if y >= world.config.height || z >= world.config.depth {
                return 0.0;
            }
            // A batch of one (TERRAIN-EDITS): the record, the versions and the caches.
            world.apply_batch(&[crate::CellEdit { x, y, z, material }]);
            0.0
        }
        Command::AddAtmosphere { volume_m3 } => {
            if !volume_m3.is_finite() || volume_m3 <= 0.0 || !world.config.closed_water_budget {
                return 0.0;
            }
            world.atmosphere_m3 += volume_m3;
            world.ledger.atmosphere_in += volume_m3;
            world.ledger.user_atmosphere_in += volume_m3;
            volume_m3
        }
        Command::ChargeAquifer { volume_m3 } => {
            if !volume_m3.is_finite() {
                return 0.0;
            }
            // A withdrawal can only take what is there.
            let take = volume_m3.max(-world.aquifer_m3);
            world.aquifer_m3 += take;
            world.ledger.user_in += take;
            take
        }
        Command::SetOutlet { open } => {
            world.outlet_open = open;
            0.0
        }
    }
}

/// **Many [`Command::WithdrawPore`]s in one call** ([`World::withdraw_pores`]): each
/// `(cell, volume)` in order, as `apply` takes one — refused whole when the volume is
/// malformed or the cell is outside the world, capped by the pore water in the cell —
/// with what each cell gave pushed onto `gave` (positive, one per entry).
///
/// **The big stores are touched once per batch** (SEEP-LEDGER, 2026-10-19). What the
/// batch drew from the aquifer, and what it gave in all, are summed first (from zero, in
/// entry order) and then debited from the aquifer, booked as `transpiration_out` and
/// handed to the closed budget's atmosphere in one addition each. Adding each cell's
/// receipt to those running totals rounded every one against the total's own ulp: the
/// seep-drinking latticevine's faces make ~10⁴ draws a drink, many of them under half an
/// ulp of a store of tens to hundreds of cubic metres, and every such draw was dropped from
/// whichever total it was too small for (`atmosphere_in` most, being the largest), a
/// one-signed drift in the closed cycle's residual. A plant layer that books the receipts
/// itself sums them the same way to stay bit-identical with `transpiration_out`.
pub(crate) fn withdraw_pores(w: &mut World, cells: &[(usize, f64)], gave: &mut Vec<f64>) {
    gave.clear();
    gave.reserve(cells.len());
    let n = w.config.cells();
    let mut drawn = 0.0;
    let mut total = 0.0;
    for &(i, volume_m3) in cells {
        if !volume_m3.is_finite() || volume_m3 < 0.0 || i >= n {
            gave.push(0.0);
            continue;
        }
        let got = take_root_water_held(w, i, volume_m3, &mut drawn);
        total += got;
        gave.push(got);
    }
    if drawn > 0.0 {
        w.aquifer_m3 = (w.aquifer_m3 - drawn).max(0.0);
    }
    w.ledger.transpiration_out += total;
    release(w, total);
}

/// Entries under which [`withdraw_pores_with`] withdraws on the calling thread: below this
/// the pool's hand-off costs more than the entries (a measured layout number, not a knob).
pub(crate) const WITHDRAW_SERIAL_BELOW: usize = 2048;

/// **[`withdraw_pores`] split by soil column over the water pool** (PAR-START), the same
/// receipts, books and marks to the bit at any thread count.
///
/// A cell's pore water lives in its column's buckets ([`crate::soil`]), and a draw on a
/// layer touches that bucket alone, so entries in different columns never meet: each task
/// owns whole columns and takes its own entries in the batch's order, so every bucket sees
/// the draws it sees serially. What a saturated row gives comes from the shared aquifer,
/// bounded by what the earlier entries drew, and a draw the aquifer cannot fill lowers the
/// saturated zone for every later entry. So the split runs only when no draw can run the
/// aquifer short: no saturated zone, or a batch asking under half the aquifer in all; each
/// saturated entry then gets its whole cap, as serially. Otherwise, and with one thread or
/// a small batch, it is [`withdraw_pores`] itself. The aquifer's draw and the batch's total
/// are summed in entry order on the calling thread, as serially.
pub(crate) fn withdraw_pores_with(w: &mut World, cells: &[(usize, f64)], gave: &mut Vec<f64>, threads: usize) {
    withdraw_pores_below(w, cells, gave, threads, WITHDRAW_SERIAL_BELOW);
}

/// [`withdraw_pores_with`] with its fan-out threshold named, for tests that make a small
/// batch fan out.
pub(crate) fn withdraw_pores_below(w: &mut World, cells: &[(usize, f64)], gave: &mut Vec<f64>, threads: usize, below: usize) {
    #[cfg(feature = "parallel")]
    if threads > 1 && cells.len() >= below.max(1) && withdraw_pores_pooled(w, cells, gave, threads) {
        return;
    }
    let _ = (threads, below);
    withdraw_pores(w, cells, gave);
}

/// The column-split body of [`withdraw_pores_with`]; `false`, touching nothing, when the
/// batch could run the aquifer short.
#[cfg(feature = "parallel")]
fn withdraw_pores_pooled(w: &mut World, cells: &[(usize, f64)], gave: &mut Vec<f64>, threads: usize) -> bool {
    use rayon::prelude::*;
    let valid = |volume_m3: f64, i: usize, n: usize| volume_m3.is_finite() && volume_m3 >= 0.0 && i < n;
    let n = w.config.cells();
    if w.soil.sat_rows > 0 {
        let mut asked = 0.0;
        for &(i, volume_m3) in cells {
            if valid(volume_m3, i, n) {
                asked += volume_m3;
            }
        }
        if !(asked < 0.5 * w.aquifer_m3) {
            return false;
        }
    }
    let plane = w.config.width as usize * w.config.depth as usize;
    let mats = w.config.materials;
    let voxel = w.config.voxel_volume();
    gave.clear();
    gave.resize(cells.len(), 0.0);
    let out = SharedF64s(std::sync::atomic::AtomicU64::from_mut_slice(bytemuck::cast_slice_mut::<f64, u64>(gave)));
    let soil = &mut w.soil;
    let tasks = (2 * threads).min(soil.columns_built()).max(1);
    let (geo, mut chunks) = soil.column_chunks(soil.columns_built().div_ceil(tasks));
    let pool = cubarium_rules::water::host::pool(threads);
    // Each task: its own columns' entries, in the batch's order; the saturated ones' indices.
    let saturated: Vec<Vec<u32>> = pool.install(|| {
        chunks
            .par_iter_mut()
            .map(|chunk| {
                let mut sat = Vec::new();
                let (first, last) = (chunk.first, chunk.first + chunk.columns());
                for (e, &(i, volume_m3)) in cells.iter().enumerate() {
                    if !valid(volume_m3, i, n) || !(volume_m3 > 0.0) {
                        continue;
                    }
                    let col = i % plane;
                    if col < first || col >= last {
                        continue;
                    }
                    let (j, y) = (col - first, (i / plane) as u32);
                    let Some(r) = chunk.runs(j).find(|&r| {
                        let run = chunk.slots[r].run;
                        y <= u32::from(run.hi)
                    }) else {
                        continue;
                    };
                    let run = chunk.slots[r].run;
                    if y < u32::from(run.lo) {
                        continue;
                    }
                    if y < geo.floor(&mats, run) {
                        // Saturated: the whole cap from the aquifer, which the check above
                        // keeps from running short.
                        let unit = mats.pore_capacity(run.material) * voxel;
                        out.set(e, volume_m3.min(unit));
                        sat.push(e as u32);
                        continue;
                    }
                    let k = geo.layer_at(&chunk.slots[r], u32::from(run.hi) - y);
                    let got = geo.take_raw(&mut chunk.slots[r], k, volume_m3);
                    if got > 0.0 {
                        geo.mark(&mats, &mut chunk.slots[r]);
                        chunk.mark_layer(&geo, j, r, k);
                    }
                    out.set(e, 0.0 + got);
                }
                sat
            })
            .collect()
    });
    drop(chunks);
    let mut sat: Vec<u32> = saturated.into_iter().flatten().collect();
    sat.sort_unstable();
    let mut drawn = 0.0;
    for &e in &sat {
        drawn += gave[e as usize];
    }
    let mut total = 0.0;
    for (&(i, volume_m3), &got) in cells.iter().zip(gave.iter()) {
        if valid(volume_m3, i, n) {
            total += got;
        }
    }
    if drawn > 0.0 {
        w.aquifer_m3 = (w.aquifer_m3 - drawn).max(0.0);
    }
    w.ledger.transpiration_out += total;
    release(w, total);
    true
}

/// Spread one pulse over the sky-exposed cells, sharing it evenly and handing what a
/// full cell refuses back to the others.
fn rain_pulse(w: &mut World, volume_m3: f64) -> f64 {
    if volume_m3 <= 0.0 {
        return 0.0;
    }
    let targets = sky_cells(w);
    if targets.is_empty() {
        return 0.0;
    }
    let mut left = volume_m3;
    let mut credited = 0.0;
    for _ in 0..4 {
        let share = left / targets.len() as f64;
        if share <= 0.0 {
            break;
        }
        let mut taken = 0.0;
        for &i in &targets {
            taken += add_free(w, i, share);
        }
        credited += taken;
        left -= taken;
        if taken <= 0.0 || left <= 1e-15 {
            break;
        }
    }
    w.ledger.rain_in += credited;
    credited
}

/// Replace a material, preserving the water volume the cell held.
///
/// The cell's free and pore water are converted to cubic metres *before* the edit, so
/// nothing carries over as a fraction of the wrong capacity. The new material then keeps
/// what fits it: air keeps free water up to its void, soil and rock keep pore water up
/// to their pore capacity, and a solid turned to air hands its pore water over as free
/// water. What does not fit is displaced to the nearest void with room, and only volume
/// with no reachable room at all is booked as [`crate::Ledger::displaced_out`].
pub(crate) fn set_material(w: &mut World, i: usize, material: Material) -> f64 {
    ensure_sets(w);
    let plane = w.config.width as usize * w.config.depth as usize;
    let (col, y) = (i % plane, i / plane);
    let mats = w.config.materials;
    let soil_col = w.soil.soil_col(col);
    // Every row's pore water in this column, before the edit; the edited cell's own comes
    // out of it and travels with the cell.
    let mut rows = Vec::new();
    w.soil.column_water(&mats, soil_col, &mut rows);
    let held = free_m3(w, i) + rows[y];
    rows[y] = 0.0;
    if w.material[i] != material {
        w.free.journal().marks().disturb(col);
        std::sync::Arc::make_mut(&mut w.material)[i] = material;
    }
    // The support-face lookup follows the one cell.
    w.solid.set(&w.config, i, material);
    w.free.set(i, 0.0);
    // This direct write bypasses the store primitives, so update the wet set here too.
    w.wet.remove(i);

    let porous = mats.pore_capacity(material) > 0.0;
    let unit = mats.pore_capacity(material) * w.config.voxel_volume();
    let mut water = held;
    // A permeable cell made inside the saturated zone is full by rule: it keeps what fits of
    // its own water and the aquifer pays the rest — or, if it cannot, the zone falls to this
    // row first and the cell is an ordinary one.
    let in_zone = porous
        && mats.permeability_per_s(material) > 0.0
        && (y as u32) < w.soil.sat_rows;
    let mut full_by_rule = false;
    if in_zone {
        let keep = water.min(unit);
        let need = unit - keep;
        if need <= w.aquifer_m3 {
            w.aquifer_m3 -= need;
            water -= keep;
            full_by_rule = true;
        } else {
            w.soil.lower_sat_rows(&mats, y as u32);
            // The rows the zone left are this column's too: read them again, the edited
            // cell's still travelling with it.
            w.soil.column_water(&mats, soil_col, &mut rows);
            rows[y] = 0.0;
        }
    }
    {
        let World { soil, config, material: terrain, .. } = &mut *w;
        soil.replace_column(config, terrain, soil_col, &rows);
    }
    if water <= 0.0 {
        return held;
    }

    let kept = if porous && !full_by_rule {
        match w.soil.locate(soil_col, y as u32) {
            Some(r) => match w.soil.row_slot(&mats, r, y as u32) {
                crate::soil::RowSlot::Layer { k, .. } => w.soil.add(&mats, r, k, water.min(unit)),
                crate::soil::RowSlot::Saturated => 0.0,
            },
            None => 0.0,
        }
    } else if !material.is_solid() {
        add_free(w, i, water)
    } else {
        0.0
    };
    let mut left = water - kept;
    if left > 1e-15 {
        left -= spill_to_nearest_void(w, i, left);
    }
    if left > 1e-12 {
        w.ledger.displaced_out += left;
    }
    held - left.max(0.0)
}

/// Pour `volume_m3` into the void cells nearest `from`, and return what it placed.
///
/// "Nearest" is the wrapped face-adjacent **void** path distance: the search steps only
/// through void cells, so it never tunnels through a solid to reach space behind it, and
/// it wraps in `x` like everything else. Every cell at the same distance gets an equal
/// share; a cell with no room takes nothing and its share goes back to the others at
/// that same distance; only once a whole shell is full does the next shell get anything.
/// Equal shares are the tie rule — nothing here depends on index order.
///
/// The cells it has reached are kept in a set of their own (WET-STROKE): the search usually
/// ends within a shell or two, and a mark per world cell cost a whole-world allocation —
/// 33.5 MB at 512 × 128 × 512 — for every cell an edit spilled from.
fn spill_to_nearest_void(w: &mut World, from: usize, volume_m3: f64) -> f64 {
    let c = w.config.clone();
    let mut seen: rustc_hash::FxHashSet<usize> = rustc_hash::FxHashSet::default();
    seen.insert(from);
    let mut shell: Vec<usize> = Vec::new();
    for nb in neighbours(&c, from).into_iter().flatten() {
        if !w.material[nb].is_solid() && seen.insert(nb) {
            shell.push(nb);
        }
    }

    let mut left = volume_m3;
    let mut placed = 0.0;
    while !shell.is_empty() && left > 1e-15 {
        let mut open = shell.clone();
        while !open.is_empty() && left > 1e-15 {
            let share = left / open.len() as f64;
            let mut taken = 0.0;
            for &i in &open {
                taken += add_free(w, i, share);
            }
            placed += taken;
            left -= taken;
            if taken <= 1e-15 {
                break;
            }
            open.retain(|&i| free_room_m3(w, i) > 1e-15);
        }
        let mut next: Vec<usize> = Vec::new();
        for &i in &shell {
            for nb in neighbours(&c, i).into_iter().flatten() {
                if !w.material[nb].is_solid() && seen.insert(nb) {
                    next.push(nb);
                }
            }
        }
        shell = next;
    }
    placed
}

/// Every proposal the single-source exchange would make in `w`'s next substep, as
/// `(from, to, q)` world cells in cell units: the rules crate's phases A and B, serially.
/// For the tests that look inside a substep, and the census.
#[cfg(any(test, feature = "profile"))]
pub(crate) fn rules_proposals(w: &mut World) -> Vec<(usize, usize, f64)> {
    use cubarium_rules::water::{
        Field, Params, Stride, column_drive_pass, column_edges, column_heads_words,
    };
    begin(w);
    w.ensure_void_runs();
    let grid = w.config.water_grid();
    let (n, plane) = (grid.cells(), grid.plane());
    let wet = w.wet.columns().expect("row masks").to_vec();
    let words = grid.mask_words();
    // The general layout serves every height; the drivers pick `One` for speed alone.
    let layout = Stride(words);
    let mut full = vec![0u128; plane * words];
    let mut head = vec![0.0; n];
    for col in 0..plane {
        column_heads_words(
            grid,
            layout,
            col,
            grid.column(&wet, col),
            &mut full[col * words..(col + 1) * words],
            &w.free,
            |i, h| head[i] = h,
        );
    }
    let mut confined = vec![0u128; plane * words];
    for col in 0..plane {
        let r = col * words..(col + 1) * words;
        cubarium_rules::water::confined_words(
            grid,
            layout,
            grid.column(&w.void_runs.mask, col),
            &full[r.clone()],
            &mut confined[r],
        );
    }
    let mut drive = head.clone();
    for _ in 0..HEAD_PASSES {
        let src = drive.clone();
        for col in 0..plane {
            if grid.column(&confined, col).iter().any(|&m| m != 0) {
                column_drive_pass(grid, layout, col, &wet, &confined, &src, |i, h| drive[i] = h);
            }
        }
    }
    let field = Field {
        grid,
        layout,
        free: &w.free,
        void: &w.void_runs.mask,
        soil: &w.void_runs.soil,
        sky: &[],
        wet: &wet,
        full: &full,
        head: &head,
        drive: &drive,
    };
    let p = Params {
        min_spread: MIN_SPREAD_DEPTH_M / w.config.voxel_m,
        transfer_cap: w.config.free_transfer_cap,
        deadband: w.config.free_flow_deadband,
        retain_rock: w.config.film_retention_rock_m / w.config.voxel_m,
        retain_soil: w.config.film_retention_soil_m / w.config.voxel_m,
    };
    let mut out = Vec::new();
    for col in 0..plane {
        if grid.column(&wet, col).iter().any(|&m| m != 0) {
            column_edges(&field, &p, col, |from, to_col, to_row, q| {
                out.push((from * plane + col, to_row * plane + to_col, q));
            });
        }
    }
    out
}

#[cfg(test)]
mod unread_tests {
    use super::*;

    fn lake() -> World {
        let cfg = Config {
            width: 32, depth: 16, height: 7, voxel_m: 1.0,
            closed_water_budget: false, evaporation_m_per_s: 0.001,
            initial_aquifer_head_m: 0.0,
            water_sleep: crate::WaterSleep { enabled: true, rest_substeps: 1, ..Default::default() },
            pipes: crate::Pipes { enabled: true, ..Default::default() },
            ..Config::default()
        };
        let mut w = World::empty(cfg);
        for z in 0..16 {
            for x in 0..32 {
                w.apply(Command::SetMaterial { x, y: 1, z, material: Material::Soil });
                w.apply(Command::AddWater { x, y: 2, z, volume_m3: 0.625 });
            }
        }
        w
    }

    fn substep(w: &mut World, threads: usize) {
        fall(w, threads);
        exchange(w, threads);
    }

    // Run the real fall, pipes, rule and sleep in both worlds and compare immediately,
    // including the substeps spent outside the set. Sleep books are absent from the save.
    fn compare_column_step(active: &mut World, plane: &mut World, threads: usize) -> u64 {
        let before = active.water_sleep_work().visits.update;
        substep(active, threads);
        substep(plane, threads);
        assert!(active.save() == plane.save(), "water differs at {threads} threads");
        assert_eq!(active.water_sleep_stats(), plane.water_sleep_stats());
        active.water_sleep_work().visits.update - before
    }

    #[test]
    fn a_sleeping_plane_reenters_after_drying_terrain_edits_and_rain() {
        use crate::Topology;
        for (topology, threads, gap) in [(Topology::Ring, 1, 1), (Topology::Torus, 2, 2),
                                          (Topology::Torus, 8, 12)] {
            let mut initial = lake();
            initial.config.topology = topology;
            initial.config.water_sleep.pool_wake_cells = 0.0;
            let size = u64::from(initial.config.width * initial.config.depth);
            for cause in 0..3 {
                let (mut active, mut plane) = (initial.clone(), initial.clone());
                plane.force_water_plane(true);
                assert_eq!(compare_column_step(&mut active, &mut plane, threads), size);
                for _ in 0..gap {
                    assert_eq!(compare_column_step(&mut active, &mut plane, threads), 0);
                }
                for w in [&mut active, &mut plane] {
                    match cause {
                        0 => { w.apply(Command::RemoveWater { x: 0, y: 2, z: 0, volume_m3: 1.0 }); }
                        1 => { w.apply(Command::SetMaterial { x: 0, y: 2, z: 0, material: Material::Bedrock }); }
                        _ => { w.apply(Command::RainPulse { volume_m3: 0.5 }); }
                    }
                }
                assert!(compare_column_step(&mut active, &mut plane, threads) > 0);
                for _ in 0..3 { compare_column_step(&mut active, &mut plane, threads); }
            }
        }
    }

    #[test]
    fn dry_columns_reenter_after_one_two_or_many_empty_substeps() {
        for (threads, gap) in [(1, 1), (2, 2), (8, 12)] {
            let mut active = lake();
            active.config.water_sleep.pool_wake_cells = 0.0;
            let mut plane = active.clone();
            plane.force_water_plane(true);
            compare_column_step(&mut active, &mut plane, threads);
            // Leave just a held film far from the seam, so exchange still runs on a
            // plane with no moving water. The seam had a nonzero head before draining.
            for w in [&mut active, &mut plane] {
                for z in 0..16 {
                    for x in 0..32 {
                        w.apply(Command::RemoveWater { x, y: 2, z, volume_m3: 1.0 });
                    }
                }
                w.apply(Command::AddWater { x: 16, y: 2, z: 8, volume_m3: 0.000001 });
            }
            compare_column_step(&mut active, &mut plane, threads);
            for _ in 0..gap {
                // The remote film and its four neighbours can remain selected.
                assert!(compare_column_step(&mut active, &mut plane, threads) <= 5);
                assert_eq!(active.free[active.config.index(0, 2, 0)], 0.0);
            }
            for w in [&mut active, &mut plane] {
                w.apply(Command::AddWater { x: 0, y: 2, z: 0, volume_m3: 0.875 });
            }
            assert!(compare_column_step(&mut active, &mut plane, threads) > 0);
            assert!(active.free[active.config.index(31, 2, 0)] > 0.0);
            for _ in 0..3 { compare_column_step(&mut active, &mut plane, threads); }
        }
    }

    #[test]
    fn internal_pipe_steps_extend_the_wet_front_and_retire_a_dry_face() {
        let mut w = World::empty(Config {
            width: 67, depth: 8, height: 6, voxel_m: 1.0, topology: crate::Topology::Torus,
            closed_water_budget: false, initial_aquifer_head_m: 0.0,
            film_retention_rock_m: 0.0, film_retention_soil_m: 0.0, film_hold_m: 0.0,
            free_flow_deadband: 0.0,
            pipes: crate::Pipes { enabled: true, cfl: 0.0001, max_steps: 4, ..Default::default() },
            water_sleep: crate::WaterSleep { enabled: true, ..Default::default() },
            ..Config::default()
        });
        for z in 0..8 {
            for x in 0..67 { w.apply(Command::SetMaterial { x, y: 0, z, material: Material::Bedrock }); }
        }
        w.apply(Command::AddWater { x: 0, y: 1, z: 0, volume_m3: 1.0 });
        w.pipe_flow.ensure(67 * 8);
        w.pipe_flow.x[32] = 1.0; // Loaded momentum in an otherwise dry region.
        let mut reference = w.clone();
        reference.force_water_plane(true);
        compare_column_step(&mut w, &mut reference, 2);
        assert_eq!(w.pipe_flow.x[32], 0.0);
        assert!(w.free[w.config.index(65, 1, 0)] > 0.0, "second neighbour across the seam");
        for _ in 0..3 { compare_column_step(&mut w, &mut reference, 2); }
    }

    fn compare_writer(initial: &World, threads: usize, name: &str, write: impl Fn(&mut World)) {
        let (mut fast, mut reference) = (initial.clone(), initial.clone());
        reference.force_water_written(true);
        for w in [&mut fast, &mut reference] {
            for _ in 0..4 { substep(w, threads); }
            assert!(w.water_column_asleep(0), "{name}: the writer must reach a sleeper");
        }
        assert!(!fast.free.journal().marks().written(0));
        assert!(!fast.free.journal().marks().pool_written(0));
        for w in [&mut fast, &mut reference] {
            write(w);
            // Rendering can seal its own marks at any time between phases.
            w.free.journal().key();
        }
        for n in 0..4 {
            substep(&mut fast, threads);
            substep(&mut reference, threads);
            assert!(fast.save() == reference.save(), "{name}, {threads} threads, substep {n}");
            assert_eq!(fast.water_sleep_stats(), reference.water_sleep_stats(), "{name}");
        }
    }

    #[test]
    fn sky_writers_mark_the_surface_of_clean_sleepers() {
        for threads in [1, 2, 8] {
            let mut w = lake();
            for _ in 0..4 { substep(&mut w, threads); }
            let last = w.config.water_grid().plane() - 1;
            assert!(!w.free.journal().marks().pool_written(last));
            w.config.rain_m_per_s = 0.0001;
            rain(&mut w);
            for col in [0, last] {
                assert!(w.free.journal().marks().written(col));
                assert!(w.free.journal().marks().only_row(col, 2));
            }
            for _ in 0..4 { substep(&mut w, threads); }
            assert!(!w.free.journal().marks().pool_written(last));
            w.config.evaporation_m_per_s = 20.0;
            evaporate_with(&mut w, threads);
            for col in [0, last] {
                assert_eq!(w.free[2 * w.config.water_grid().plane() + col], 0.0);
                assert!(w.free.journal().marks().written(col));
                assert!(w.free.journal().marks().only_row(col, 2));
            }
        }
    }

    #[test]
    fn roof_drip_and_upload_snap_reach_sleeping_columns() {
        let mut w = lake();
        w.apply(Command::SetMaterial { x: 1, y: 4, z: 0, material: Material::Soil });
        let roof = w.config.index(1, 4, 0);
        assert!(w.add_pore_at(roof, 1.0) > 0.0);
        for threads in [1, 2, 8] {
            compare_writer(&w, threads, "roof drip", |w| {
                let under = w.config.index(1, 3, 0);
                let before = w.free[under];
                drain(w, threads);
                assert!(w.free[under] > before);
            });
        }

        let mut w = lake();
        for z in 0..16 {
            for x in 0..32 {
                w.apply(Command::AddWater { x, y: 2, z, volume_m3: 1.0 / 11.0 });
            }
        }
        for threads in [1, 2, 8] {
            compare_writer(&w, threads, "CPU upload quantization", |w| {
                let i = w.config.index(0, 2, 0);
                let before = w.free[i];
                gpu::fills(w);
                assert_ne!(before.to_bits(), w.free[i].to_bits());
            });
        }
    }

    #[test]
    fn idle_and_nearly_full_stacks_match_a_full_read() {
        // Move the surface across a row, including a column whose lower row counts as
        // full to the pipes but cannot be represented by adding an exact one.
        let mut fast = lake();
        let mut reference = fast.clone();
        reference.force_water_written(true);
        for w in [&mut fast, &mut reference] {
            for _ in 0..4 { substep(w, 1); }
        }
        assert_eq!(fast.water_sleep_work().fill_reads[3], 0);
        assert_eq!(fast.water_sleep_work().pools_shared[3], 0);
        assert!(reference.water_sleep_work().fill_reads[3] > 0);
        for w in [&mut fast, &mut reference] {
            for z in 0..16 {
                for x in 0..32 {
                    w.apply(Command::AddWater { x, y: 2, z, volume_m3: 0.375 - 2f64.powi(-42) });
                }
            }
            w.apply(Command::AddWater { x: 0, y: 3, z: 0, volume_m3: 0.0001 });
        }
        for _ in 0..4 {
            substep(&mut fast, 1);
            substep(&mut reference, 1);
            assert!(fast.save() == reference.save());
        }
    }

    #[test]
    fn sleeping_writers_match_a_full_read_at_each_thread_count() {
        let initial = lake();
        for threads in [1, 2, 8] {
            compare_writer(&initial, threads, "uniform evaporation", |w| {
                evaporate_with(w, threads);
                assert!(w.ledger.evaporation_out > 0.0);
            });
            compare_writer(&initial, threads, "lake floor drain", |w| {
                w.config.lake_drain_m2_per_s = 0.1;
                w.lake_drain = vec![(0, 2, 0)];
                let before = w.aquifer_m3;
                lake_drain(w, DT);
                assert!(w.aquifer_m3 > before);
            });
            compare_writer(&initial, threads, "displaced water", |w| {
                w.apply(Command::SetMaterial { x: 0, y: 2, z: 0, material: Material::Bedrock });
                assert_eq!(w.free[w.config.index(0, 2, 0)], 0.0);
            });
            compare_writer(&initial, threads, "sleep reset with a pending edit", |w| {
                w.apply(Command::RemoveWater { x: 0, y: 2, z: 0, volume_m3: 0.002 });
                w.set_water_sleep(w.config.water_sleep);
                assert!(!w.water_column_asleep(0));
            });
            compare_writer(&initial, threads, "rain then uniform evaporation", |w| {
                assert!(w.apply(Command::RainPulse { volume_m3: 0.03125 }) > 0.0);
                evaporate_with(w, threads);
                assert!(w.ledger.evaporation_out > 0.0);
            });
            compare_writer(&initial, threads, "soil contact and root draw", |w| {
                let i = w.config.index(0, 2, 0);
                let before = w.free[i];
                infiltrate(w, DT, threads);
                assert!(w.free[i] < before);
                assert!(w.apply(Command::WithdrawPore { x: 0, y: 1, z: 0, volume_m3: 0.01 }) < 0.0);
            });
            compare_writer(&initial, threads, "saturated ground seeps", |w| {
                // A full water table beneath the partially filled surface cell.
                w.soil.sat_rows = 2;
                let table = Table::new(3.0, 1.0, 7);
                assert!(seep(w, &table, 0.015625, DT) > 0.0);
            });
            compare_writer(&initial, threads, "spring and outlet", |w| {
                assert!(spring_emerge(w, (0, 2, 0), 0.001, &mut Vec::new()) > 0.0);
                w.outlet_cell = Some((0, 2, 0));
                w.outlet_open = true;
                outlet(w);
                assert!(w.ledger.outlet_out > 0.0);
            });
            compare_writer(&initial, threads, "edit", |w| {
                w.apply(Command::RemoveWater { x: 0, y: 2, z: 0, volume_m3: 0.01 });
                w.apply(Command::SetMaterial { x: 1, y: 1, z: 0, material: Material::Air });
            });
            compare_writer(&initial, threads, "returned fills", |w| {
                let i = w.config.index(0, 2, 0);
                // CPU-side mirrors only. Use both receipt shapes, including the banded scatter.
                gpu::Fills::Cells(vec![[i as u32, gpu::ONE / 3]]).scatter(w, threads);
                let mut fills: Vec<_> = w.free.iter().map(|&f| gpu::units(f)).collect();
                fills[i + 1] = gpu::ONE / 4;
                gpu::Fills::All(fills).scatter(w, threads);
            });
            compare_writer(&initial, threads, "clone with a pending change", |w| {
                w.apply(Command::RemoveWater { x: 0, y: 2, z: 0, volume_m3: 0.002 });
                *w = w.clone();
            });
            compare_writer(&initial, threads, "load", |w| {
                let force = w.water_sleep.force_written;
                let asleep = w.water_column_asleep(0);
                *w = World::load(&w.save()).unwrap();
                w.force_water_written(force);
                assert_eq!(w.water_column_asleep(0), asleep);
            });
        }
    }
}

/// Tiny function fixtures for [`fall`] alone: the sparse snapshot must move water exactly
/// as the wet-column walk did, one cell per call, and keep the wet set honest. In-module so
/// the private `wet` set can be checked directly
/// (`design/handoffs/voxel-sparse-fall-2026-09-18.md`).
#[cfg(test)]
mod fall_tests {
    use super::fall;
    use crate::{Command, Config, Material, World};

    /// A one-column world of air over the default bedrock floor, so the floor itself is
    /// the solid boundary unless a fixture clears it.
    fn fixture(height: u32) -> World {
        World::empty(Config {
            width: 1,
            height,
            depth: 1,
            voxel_m: 1.0,
            seed: 7,
            ..Config::default()
        })
    }

    fn add(w: &mut World, x: i64, y: u32, volume_m3: f64) -> f64 {
        w.apply(Command::AddWater {
            x,
            y,
            z: 0,
            volume_m3,
        })
    }

    fn free_at(w: &World, x: i64, y: u32) -> f64 {
        w.view().free_at(x, y, 0)
    }

    fn residual(w: &World) -> f64 {
        w.view().stored_m3() - w.view().ledger.expected_stored()
    }

    /// The wet set is exactly the cells the arrays say hold free water: no stale member
    /// left by a transfer that emptied a cell, none missing after one filled it.
    fn assert_wet_set_is_true(w: &World) {
        let n = w.config.cells();
        let mut member = vec![false; n];
        for i in w.wet.members() {
            member[i] = true;
        }
        for (i, (&member, &free)) in member.iter().zip(w.free.iter()).enumerate() {
            assert_eq!(
                member,
                free > 0.0,
                "wet-set membership disagrees with free water at cell {i} (free {free})"
            );
        }
    }

    /// A falling droplet: one call moves it exactly one cell, not to the floor.
    #[test]
    fn fall_moves_a_droplet_one_cell() {
        let mut w = fixture(5);
        add(&mut w, 0, 3, 1.0);
        fall(&mut w, 1);
        assert_eq!(free_at(&w, 0, 2), 1.0);
        assert_eq!(free_at(&w, 0, 1), 0.0, "the arrival fell a second cell");
        assert!(residual(&w).abs() < 1e-12);
        assert_wet_set_is_true(&w);
    }

    /// A stacked wet column shifts down by one cell, which needs the bottom-up visit:
    /// each cell meets the space the cell below just vacated.
    #[test]
    fn fall_shifts_a_stacked_column_one_cell() {
        let mut w = fixture(6);
        // Clear the bedrock floor so the column has somewhere to go.
        w.apply(Command::SetMaterial {
            x: 0,
            y: 0,
            z: 0,
            material: Material::Air,
        });
        for y in 1..=3 {
            add(&mut w, 0, y, 1.0);
        }
        fall(&mut w, 1);
        for y in 0..=2 {
            assert_eq!(free_at(&w, 0, y), 1.0, "floor of the shift at {y}");
        }
        for y in 3..6 {
            assert_eq!(free_at(&w, 0, y), 0.0, "left behind at {y}");
        }
        assert!(residual(&w).abs() < 1e-12);
        assert_wet_set_is_true(&w);
    }

    /// A partly full receiver on the solid floor takes only its room; the donor keeps the
    /// rest and does not overfill it.
    #[test]
    fn fall_fills_a_partly_full_receiver_only_to_its_room() {
        let mut w = fixture(5);
        add(&mut w, 0, 1, 0.5); // receiver on the bedrock floor, half full
        add(&mut w, 0, 2, 1.0); // donor directly above
        fall(&mut w, 1);
        assert!((free_at(&w, 0, 1) - 1.0).abs() < 1e-12, "receiver");
        assert!((free_at(&w, 0, 2) - 0.5).abs() < 1e-12, "donor");
        assert!(free_at(&w, 0, 0) == 0.0, "water entered the bedrock");
        assert!(residual(&w).abs() < 1e-12);
        assert_wet_set_is_true(&w);
    }

    /// A solid floor refuses the transfer and the water stays put.
    #[test]
    fn fall_stops_on_a_solid_floor() {
        let mut w = fixture(4);
        add(&mut w, 0, 1, 1.0);
        fall(&mut w, 1);
        assert_eq!(free_at(&w, 0, 1), 1.0);
        assert_eq!(free_at(&w, 0, 0), 0.0);
        assert!(residual(&w).abs() < 1e-12);
        assert_wet_set_is_true(&w);
    }

    /// The bottom row is skipped rather than indexed below the world: a wet cell at
    /// `y = 0` is untouched and no subtraction underflows.
    #[test]
    fn fall_skips_the_bottom_row() {
        let mut w = fixture(4);
        w.apply(Command::SetMaterial {
            x: 0,
            y: 0,
            z: 0,
            material: Material::Air,
        });
        add(&mut w, 0, 0, 1.0);
        fall(&mut w, 1);
        assert_eq!(free_at(&w, 0, 0), 1.0);
        assert!(residual(&w).abs() < 1e-12);
        assert_wet_set_is_true(&w);
    }

    /// An empty world falls through with nothing to do.
    #[test]
    fn fall_over_an_empty_world_does_nothing() {
        let mut w = fixture(4);
        fall(&mut w, 1);
        assert_eq!(w.wet.len(), 0);
        assert!(residual(&w).abs() < 1e-12);
    }

    /// A densely wet world: several columns, partial cells at every level, repeated
    /// calls. Conservation and wet-set membership hold every call.
    #[test]
    fn fall_keeps_conservation_and_the_wet_set_in_a_dense_world() {
        let mut w = World::empty(Config {
            width: 8,
            height: 8,
            depth: 1,
            voxel_m: 1.0,
            seed: 7,
            ..Config::default()
        });
        for x in 0..8 {
            for y in 1..7 {
                // A varying partial fill so cells have room and the order matters.
                add(&mut w, x, y, 0.4 + 0.05 * ((x + y as i64) % 4) as f64);
            }
        }
        assert_wet_set_is_true(&w);
        let before = w.view().stored_m3();
        for _ in 0..6 {
            fall(&mut w, 1);
            assert_wet_set_is_true(&w);
            assert!((w.view().stored_m3() - before).abs() < 1e-9);
            assert!(residual(&w).abs() < 1e-9);
        }
        // Water reached the floor everywhere it could fall to.
        for x in 0..8 {
            assert!(free_at(&w, x, 1) > 0.0, "column {x} floor is dry");
        }
    }
}

/// The void-run geometry cache (`design/handoffs/voxel-exchange-geometry-2026-09-18.md`):
/// the cached scan must compute exactly what the old material walk did, the cache must
/// rebuild on a terrain edit and not on a water change, and it must belong to the world
/// rather than to the thread.
#[cfg(test)]
mod exchange_geometry_tests {
    use super::{
        MASK_ROWS, ROOM_EPS, Scratch, exchange, exchange_dense, offer_up_the_run, scan_column,
    };
    use crate::{Command, Config, Material, World};

    fn cfg(width: u32, height: u32) -> Config {
        Config {
            width,
            height,
            depth: 1,
            voxel_m: 1.0,
            seed: 7,
            // The local exchange alone (the exchange's geometry against its dense reference): it still moves every face the
            // virtual pipes do not own (caves), and these pin its rule face by face (PIPES).
            pipes: crate::Pipes { enabled: false, ..crate::Pipes::default() },
            ..Config::default()
        }
    }

    /// Three columns of different shape: an open run, a column split by a roof, and a
    /// column with a floor and a roof; water in an open run, a lower cavity and an upper
    /// run.
    fn varied_fixture() -> World {
        let mut w = World::empty(cfg(3, 6));
        w.apply(Command::SetMaterial {
            x: 1,
            y: 3,
            z: 0,
            material: Material::Rock,
        });
        w.apply(Command::SetMaterial {
            x: 2,
            y: 1,
            z: 0,
            material: Material::Rock,
        });
        w.apply(Command::SetMaterial {
            x: 2,
            y: 4,
            z: 0,
            material: Material::Rock,
        });
        for (x, y, volume_m3) in [(0, 1, 1.0), (1, 1, 0.5), (2, 5, 0.3)] {
            w.apply(Command::AddWater {
                x,
                y,
                z: 0,
                volume_m3,
            });
        }
        w
    }

    fn free_at(w: &World, x: i64, y: u32) -> f64 {
        w.view().free_at(x, y, 0)
    }

    fn residual(w: &World) -> f64 {
        w.view().stored_m3() - w.view().ledger.expected_stored()
    }

    /// The scan as it was before the cache: rediscover the runs from `material` every
    /// call, then write the same three arrays.
    fn uncached_scan(
        material: &[Material],
        free: &[f64],
        height: usize,
        plane: usize,
        col: usize,
    ) -> (Vec<f64>, Vec<usize>, Vec<usize>) {
        let mut head = vec![0.0; height];
        let mut room_target = vec![usize::MAX; height];
        let mut run_top = vec![usize::MAX; height];
        let mut y = 0usize;
        while y < height {
            if material[y * plane + col].is_solid() {
                y += 1;
                continue;
            }
            let mut top = y;
            while top + 1 < height && !material[(top + 1) * plane + col].is_solid() {
                top += 1;
            }
            let mut best = usize::MAX;
            let top_cell = top * plane + col;
            for k in (y..=top).rev() {
                let i = k * plane + col;
                if free[i] < 1.0 - ROOM_EPS {
                    best = i;
                }
                room_target[k] = best;
                run_top[k] = top_cell;
            }
            let mut k = y;
            while k <= top {
                let i = k * plane + col;
                if free[i] > 0.0 {
                    let mut t = k;
                    while t + 1 <= top && free[(t + 1) * plane + col] > 0.0 {
                        t += 1;
                    }
                    // Package H: from the top down, a full cell carries the head above
                    // it and a partial cell its own level.
                    let mut surface = t as f64 + free[t * plane + col];
                    head[t] = surface;
                    for m in (k..t).rev() {
                        let f = free[m * plane + col];
                        if f < 1.0 - ROOM_EPS {
                            surface = m as f64 + f;
                        }
                        head[m] = surface;
                    }
                    k = t + 1;
                } else {
                    k += 1;
                }
            }
            y = top + 1;
        }
        (head, room_target, run_top)
    }

    fn cached_scan(w: &World, col: usize) -> (Vec<f64>, Vec<usize>, Vec<usize>) {
        let plane = w.config.width as usize * w.config.depth as usize;
        let height = w.config.height as usize;
        let n = plane * height;
        let offset = &w.void_runs.offset;
        let runs = &w.void_runs.runs;
        let mut head = vec![0.0; n];
        let mut room_target = vec![u32::MAX; n];
        let mut run_top = vec![u32::MAX; n];
        scan_column(
            &w.free,
            plane,
            col,
            &runs[offset[col] as usize..offset[col + 1] as usize],
            &mut head,
            &mut room_target,
            &mut run_top,
        );
        // The scan writes the column at its world indices; read that column back out.
        let widen = |v: u32| {
            if v == u32::MAX {
                usize::MAX
            } else {
                v as usize
            }
        };
        let at = |y: usize| y * plane + col;
        (
            (0..height).map(|y| head[at(y)]).collect(),
            (0..height).map(|y| widen(room_target[at(y)])).collect(),
            (0..height).map(|y| widen(run_top[at(y)])).collect(),
        )
    }

    /// The cached scan is the uncached walk to the bit on a fixture with stacked cavities.
    #[test]
    fn cached_scan_matches_the_uncached_walk() {
        let mut w = varied_fixture();
        w.ensure_void_runs();
        let plane = w.config.width as usize * w.config.depth as usize;
        let height = w.config.height as usize;
        for col in 0..plane {
            let (head, room_target, run_top) = cached_scan(&w, col);
            let (rh, rr, rt) = uncached_scan(&w.material, &w.free, height, plane, col);
            assert_eq!(head, rh, "head, column {col}");
            assert_eq!(room_target, rr, "room_target, column {col}");
            assert_eq!(run_top, rt, "run_top, column {col}");
        }
    }

    /// A water change with no terrain edit must move the recomputed heads: only the void
    /// runs are cached, not the wet runs.
    #[test]
    fn water_changes_recompute_heads_without_a_terrain_edit() {
        let mut w = varied_fixture();
        w.ensure_void_runs();
        let version = w.terrain_version();
        let before = cached_scan(&w, 1).0[1];
        // Fill the lower cavity's last half-cell: its one-cell water run goes full.
        w.apply(Command::AddWater {
            x: 1,
            y: 1,
            z: 0,
            volume_m3: 0.5,
        });
        assert_eq!(
            w.terrain_version(),
            version,
            "adding water moved the terrain version"
        );
        let after = cached_scan(&w, 1).0[1];
        assert!(after > before, "head stayed {before} after the water rose");
    }

    /// Opening a roofed passage rebuilds the geometry, and the exchange then moves water
    /// through it; before the edit the roof holds the water up.
    #[test]
    fn a_terrain_edit_rebuilds_the_geometry_and_opens_the_passage() {
        let mut w = World::empty(cfg(1, 4));
        w.apply(Command::SetMaterial {
            x: 0,
            y: 2,
            z: 0,
            material: Material::Rock,
        });
        w.apply(Command::AddWater {
            x: 0,
            y: 3,
            z: 0,
            volume_m3: 1.0,
        });
        exchange(&mut w, 1);
        assert_eq!(free_at(&w, 0, 3), 1.0, "the roof did not hold the water");
        assert_eq!(free_at(&w, 0, 2), 0.0, "water crossed the solid roof");

        let before = w.terrain_version();
        w.apply(Command::SetMaterial {
            x: 0,
            y: 2,
            z: 0,
            material: Material::Air,
        });
        assert!(
            w.terrain_version() > before,
            "the edit did not bump the version"
        );
        exchange(&mut w, 1);
        assert!(
            free_at(&w, 0, 2) > 0.0,
            "the rebuilt geometry missed the new void"
        );
        assert_eq!(
            w.void_runs.runs.len(),
            1,
            "the roof still splits the column"
        );
        assert!(residual(&w).abs() < 1e-12);

        // Closing it again rebuilds too: the one run becomes two.
        w.apply(Command::SetMaterial {
            x: 0,
            y: 2,
            z: 0,
            material: Material::Rock,
        });
        w.ensure_void_runs();
        assert_eq!(
            w.void_runs.runs.len(),
            2,
            "closing the passage did not rebuild the geometry"
        );
    }

    /// Two worlds of the same size and terrain version have different floors. The cache
    /// belongs to the world, so neither borrows the other's runs (`SCRATCH`'s dimensions
    /// and version are not a valid key).
    #[test]
    fn two_worlds_with_one_terrain_version_do_not_share_geometry() {
        let mut a = World::empty(cfg(2, 5));
        let mut b = World::empty(cfg(2, 5));
        a.apply(Command::SetMaterial {
            x: 0,
            y: 2,
            z: 0,
            material: Material::Rock,
        });
        b.apply(Command::SetMaterial {
            x: 1,
            y: 2,
            z: 0,
            material: Material::Rock,
        });
        assert_eq!(a.terrain_version(), b.terrain_version());
        a.ensure_void_runs();
        b.ensure_void_runs();
        assert_ne!(
            a.void_runs.runs, b.void_runs.runs,
            "the two floors share a cache"
        );
        for w in [&mut a, &mut b] {
            w.apply(Command::AddWater {
                x: 0,
                y: 3,
                z: 0,
                volume_m3: 1.0,
            });
        }
        exchange(&mut a, 1);
        exchange(&mut b, 1);
        assert_ne!(
            a.free, b.free,
            "one world's water answered to the other's floor"
        );
    }

    /// A clone keeps the built geometry and behaves identically; a snapshot round trip
    /// comes back without it and rebuilds it to the same runs.
    #[test]
    fn clone_reuses_geometry_and_load_rebuilds_it() {
        let mut w = varied_fixture();
        w.ensure_void_runs();
        let snapshot = w.save();

        let mut cloned = w.clone();
        assert_eq!(
            cloned.void_runs.runs, w.void_runs.runs,
            "the clone dropped it"
        );

        let mut loaded = World::load(&snapshot).expect("the world round-trips");
        loaded.ensure_void_runs();
        assert_eq!(
            loaded.void_runs.runs, w.void_runs.runs,
            "the decoded world rebuilt different geometry"
        );

        for _ in 0..3 {
            exchange(&mut w, 1);
            exchange(&mut cloned, 1);
            exchange(&mut loaded, 1);
        }
        assert_eq!(w.free, cloned.free, "the clone diverged");
        assert_eq!(w.free, loaded.free, "the loaded world diverged");
        assert!(residual(&w).abs() < 1e-12);
    }

    fn mask_fixture(height: u32) -> World {
        let mut w = World::empty(cfg(4, height));
        for (x, y) in [(0, 17), (1, 9), (1, 31), (2, 22), (3, height - 2)] {
            w.apply(Command::SetMaterial {
                x,
                y,
                z: 0,
                material: Material::Rock,
            });
        }
        for (x, y, amount) in [
            (0, 1, 1.0),
            (0, 2, 1.0),
            (0, 3, 0.8),
            (1, 1, 0.5),
            // Effectively full: initial room lookup skips it, but the continuation from
            // the real room below must still accept its positive sliver.
            (1, 2, 1.0 - ROOM_EPS / 2.0),
            (1, 3, 0.4),
            (2, 23, 0.75),
            (2, 24, 1.0),
            (3, height - 1, 0.3),
        ] {
            w.apply(Command::AddWater {
                x,
                y,
                z: 0,
                volume_m3: amount,
            });
        }
        w
    }

    /// A world `depth` 3 deep and `height` tall, with water and roofs on both sides of
    /// row 64 — where the old one-word mask ended — and runs that cross it, so the wide
    /// mask's upper half, the `z` faces and the displacement walk all carry water.
    fn tall_fixture(height: u32) -> World {
        let mut w = World::empty(Config {
            depth: 3,
            ..cfg(5, height)
        });
        let rock = |w: &mut World, x: i64, y: u32, z: u32| {
            w.apply(Command::SetMaterial {
                x,
                y,
                z,
                material: Material::Rock,
            });
        };
        // A floor at y = 60 under every column but one, so water pools on both sides of
        // the word boundary and drains through the gap at (4, 1).
        for z in 0..3 {
            for x in 0..5 {
                if (x, z) != (4, 1) {
                    rock(&mut w, x, 60, z);
                }
            }
        }
        // A roof over one column just above the boundary and a pillar under the top row.
        rock(&mut w, 1, 66, 1);
        rock(&mut w, 3, height - 2, 2);
        rock(&mut w, 0, 17, 0);
        for (x, y, z, amount) in [
            // A run crossing rows 63 and 64, full below and partial on top.
            (0, 61, 0, 1.0),
            (0, 62, 0, 1.0),
            (0, 63, 0, 1.0),
            (0, 64, 0, 1.0),
            (0, 65, 0, 0.6),
            // Trapped under the roof, full, so a push against it displaces.
            (1, 61, 1, 1.0),
            (1, 62, 1, 1.0),
            (1, 63, 1, 1.0),
            (1, 64, 1, 1.0),
            (1, 65, 1, 1.0 - ROOM_EPS / 2.0),
            (2, 64, 2, 0.4),
            (3, height - 1, 2, 0.3),
            (4, 70, 1, 0.9),
            (2, 3, 0, 0.5),
        ] {
            w.apply(Command::AddWater {
                x,
                y,
                z,
                volume_m3: amount,
            });
        }
        w
    }

    /// The per-column exchange (`cubarium_rules::water`, what [`exchange`] runs up to
    /// [`MASK_ROWS`] rows) against the dense path taller worlds keep, through terrain edits
    /// and a snapshot reload, on both sides of row 64 and a full 128-row word: the same
    /// trajectory to rounding. Not to the bit — the per-column restructure sums what a cell
    /// receives as `Σq × accept` and in column order. This replaced the mask path's own
    /// bit-for-bit comparisons with the dense walk when that path was removed.
    #[test]
    fn the_rules_exchange_follows_the_dense_path_within_rounding() {
        for height in [64u32, 72, 128] {
            let mut rules = if height == 64 {
                mask_fixture(64)
            } else {
                tall_fixture(height)
            };
            let mut reference = rules.clone();
            let mut peak = 0.0f64;
            for step in 0..150 {
                if step == 40 || step == 100 {
                    let (x, y, z) = if height == 64 { (2, 30, 0) } else { (1, 66, 1) };
                    // The 64-row fixture gains a rock and loses it; the tall one opens its
                    // roof and closes it again.
                    let material = if (step == 40) == (height == 64) {
                        Material::Rock
                    } else {
                        Material::Air
                    };
                    for w in [&mut rules, &mut reference] {
                        w.apply(Command::SetMaterial { x, y, z, material });
                    }
                }
                if step == 80 {
                    rules = World::load(&rules.save()).expect("a snapshot reloads");
                    reference = World::load(&reference.save()).expect("a snapshot reloads");
                }
                exchange(&mut rules, 1);
                exchange_dense(&mut reference);
                let worst = rules
                    .free
                    .iter()
                    .zip(reference.free.iter())
                    .map(|(a, b)| (a - b).abs())
                    .fold(0.0, f64::max);
                peak = peak.max(worst);
                assert!(
                    worst <= 1e-9,
                    "height {height} step {step}: the paths differ by {worst}"
                );
                assert!(
                    residual(&rules).abs() < 1e-12,
                    "height {height} step {step}: ledger"
                );
            }
            eprintln!("height {height}: largest difference {peak:e}");
            if height > 64 {
                assert!(
                    rules.free[..]
                        .iter()
                        .enumerate()
                        .any(|(i, &f)| f > 0.0 && i / (rules.config.width as usize * 3) >= 64),
                    "no water above row 64 at height {height}: the upper half went unexercised"
                );
            }
        }
    }

    /// The wet set's per-column row masks, which the per-column exchange reads, follow the
    /// water through exchanges, falls and a terrain edit.
    #[test]
    fn the_wet_columns_follow_the_water() {
        let mut w = tall_fixture(128);
        for step in 0..60 {
            if step == 20 {
                w.apply(Command::SetMaterial {
                    x: 1,
                    y: 66,
                    z: 1,
                    material: Material::Air,
                });
            }
            super::fall(&mut w, 1);
            exchange(&mut w, 1);
            let plane = w.config.width as usize * w.config.depth as usize;
            let mut masks = vec![0u128; plane];
            for (i, &f) in w.free.iter().enumerate() {
                if f > 0.0 {
                    masks[i % plane] |= 1u128 << (i / plane);
                }
            }
            assert_eq!(w.wet.columns(), Some(&masks[..]), "step {step}");
        }
    }

    /// The same rule on a rayon pool: agrees with the serial driver to rounding, and
    /// conserves.
    #[test]
    fn the_parallel_rules_exchange_agrees_with_the_serial_one() {
        use super::{Parallel, Serial, exchange_with, fall};
        let mut a = tall_fixture(72);
        let mut b = a.clone();
        let (mut serial, mut parallel) = (Serial::default(), Parallel::new(4));
        for step in 0..150 {
            fall(&mut a, 1);
            exchange_with(&mut a, &mut serial);
            fall(&mut b, 1);
            exchange_with(&mut b, &mut parallel);
            let worst = a
                .free
                .iter()
                .zip(b.free.iter())
                .map(|(x, y)| (x - y).abs())
                .fold(0.0, f64::max);
            assert!(
                worst <= 1e-9,
                "step {step}: serial and parallel differ by {worst}"
            );
            assert!(residual(&b).abs() < 1e-12, "step {step}: ledger");
            assert_eq!(a.wet, b.wet, "step {step}: wet sets");
        }
    }

    /// Tall columns use several words and agree with the dense reference.
    #[test]
    fn tall_column_masks_match_the_dense_exchange() {
        for height in [129, 138, 168, 256, 259] {
            let mut selected = tall_fixture(height);
            for y in [126, 127, 128, 129, 254, 255, 256] {
                if y < height {
                    selected.apply(Command::AddWater {
                        x: 0,
                        y,
                        z: 0,
                        volume_m3: 1.0,
                    });
                    selected.apply(Command::AddWater {
                        x: 1,
                        y,
                        z: 0,
                        volume_m3: 0.3,
                    });
                }
            }

            let mut parallel = selected.clone();
            let mut reference = selected.clone();
            let mut backend = super::Parallel::new(4);
            for step in 0..4 {
                exchange(&mut selected, 1);
                super::exchange_with(&mut parallel, &mut backend);
                exchange_dense(&mut reference);
                for w in [&selected, &parallel] {
                    let worst = w
                        .free
                        .iter()
                        .zip(reference.free.iter())
                        .map(|(a, b)| (a - b).abs())
                        .fold(0.0, f64::max);
                    assert!(worst <= 1e-9, "height {height}, step {step}: {worst}");
                    assert!(residual(w).abs() < 1e-12);
                    let mut true_set = w.clone();
                    true_set.rebuild_active_sets();
                    assert_eq!(w.wet, true_set.wet);
                }
                let apart = selected
                    .free
                    .iter()
                    .zip(parallel.free.iter())
                    .map(|(a, b)| (a - b).abs())
                    .fold(0.0, f64::max);
                assert!(
                    apart <= 1e-9,
                    "height {height}, step {step}: serial and parallel differ by {apart}"
                );
            }
            selected.ensure_void_runs();
            let plane = selected.config.width as usize * selected.config.depth as usize;
            assert_eq!(
                selected.void_runs.mask.len(),
                plane * (height as usize).div_ceil(MASK_ROWS)
            );
        }
    }

    /// A neighbour's push displaced up a full run that crosses the 128-row word boundary
    /// lands in the room above it: the walk skips the full rows of both words. Checked
    /// against the dense reference, serially and on a pool.
    #[test]
    fn a_push_crosses_a_full_run_over_the_word_boundary() {
        let height = 138;
        let mut w = World::empty(cfg(2, height));
        // Column 0 full to row 136; column 1 full to row 130 with room from row 131.
        for (x, top) in [(0, 136), (1, 130)] {
            for y in 1..=top {
                w.apply(Command::AddWater {
                    x,
                    y,
                    z: 0,
                    volume_m3: 1.0,
                });
            }
        }
        let plane = 2;
        let crossing = super::rules_proposals(&mut w.clone())
            .iter()
            .any(|&(from, to, q)| {
                q > 0.0 && from % plane == 0 && from / plane < MASK_ROWS && to == 131 * plane + 1
            });
        assert!(
            crossing,
            "no push from the lower word reached the room above the boundary"
        );

        let mut parallel = w.clone();
        let mut reference = w.clone();
        let mut backend = super::Parallel::new(4);
        for step in 0..20 {
            exchange(&mut w, 1);
            super::exchange_with(&mut parallel, &mut backend);
            exchange_dense(&mut reference);
            for got in [&w, &parallel] {
                let worst = got
                    .free
                    .iter()
                    .zip(reference.free.iter())
                    .map(|(a, b)| (a - b).abs())
                    .fold(0.0, f64::max);
                assert!(worst <= 1e-9, "step {step}: {worst}");
                assert!(residual(got).abs() < 1e-12, "step {step}: ledger");
            }
        }
        assert!(
            w.free[131 * plane + 1] > 0.0,
            "the room above the run took nothing"
        );
    }

    #[test]
    fn masks_cover_one_row_full_words_and_a_partial_final_word() {
        for height in [1, 64, MASK_ROWS as u32, 129, 138, 168, 256, 259] {
            let mut w = World::empty(cfg(1, height));
            w.apply(Command::SetMaterial {
                x: 0,
                y: 0,
                z: 0,
                material: Material::Air,
            });
            for y in 0..height {
                w.apply(Command::AddWater {
                    x: 0,
                    y,
                    z: 0,
                    volume_m3: if y + 1 == height { 0.25 } else { 1.0 },
                });
            }
            w.ensure_void_runs();
            let grid = cubarium_rules::water::Grid {
                width: 1,
                depth: 1,
                height: height as usize,
                wrap_z: false,
            };
            let mut expected_mask = vec![0u128; grid.mask_words()];
            for y in 0..height as usize {
                expected_mask[y / MASK_ROWS] |= 1u128 << (y % MASK_ROWS);
            }
            assert_eq!(w.void_runs.mask, expected_mask);
            let mut head = vec![0.0; height as usize];
            // Every row full but the top one; the wet run crosses each word boundary.
            let mut full = expected_mask.clone();
            let last = height as usize - 1;
            full[last / MASK_ROWS] &= !(1u128 << (last % MASK_ROWS));
            let mut found = vec![0u128; grid.mask_words()];
            cubarium_rules::water::column_heads_words(
                grid,
                cubarium_rules::water::Stride(grid.mask_words()),
                0,
                &expected_mask,
                &mut found,
                &w.free,
                |i, h| {
                    head[i] = h;
                },
            );
            assert_eq!(found, full, "the full mask at height {height}");
            assert!(
                head.iter().all(|&h| h == f64::from(height - 1) + 0.25),
                "wrong head at height {height}: {head:?}"
            );
            if height >= 64 {
                let last = height as usize - 1;
                w.free.replace(vec![1.0; w.free.len()]);
                for y in [0, 63, 127, 128, 255, 256, last] {
                    if y < height as usize {
                        assert_offer_paths_match(&w, y, 0.75);
                    }
                }
                w.free.set(0, 0.5);
                assert_offer_paths_match(&w, 0, 0.75);
                w.free.set(0, 1.0);
                w.free.set(last, 0.5);
                assert_offer_paths_match(&w, 0, 0.75);
                assert_offer_paths_match(&w, 63, 0.75);
                assert_offer_paths_match(&w, last, 0.75);
            }
        }
    }

    /// One column, `cfg(1, 8)`, with `fills` poured from row 1 up and rock at `roof`:
    /// its heads by the per-column rule and by the dense walk, for the wet rows only.
    fn heads_both_ways(fills: &[f64], roof: Option<u32>) -> (Vec<f64>, Vec<f64>) {
        let mut w = World::empty(cfg(1, 8));
        if let Some(y) = roof {
            w.apply(Command::SetMaterial {
                x: 0,
                y,
                z: 0,
                material: Material::Rock,
            });
        }
        for (k, &volume_m3) in fills.iter().enumerate() {
            w.apply(Command::AddWater {
                x: 0,
                y: 1 + k as u32,
                z: 0,
                volume_m3,
            });
        }
        w.ensure_void_runs();
        // One column, so a world index is a row. The masks as the exchange builds them.
        let (mut wet, mut full) = (0u128, 0u128);
        for (y, &f) in w.free.iter().enumerate() {
            if f > 0.0 {
                wet |= 1 << y;
                if f >= 1.0 - ROOM_EPS {
                    full |= 1 << y;
                }
            }
        }
        let mut masked = vec![0.0; w.free.len()];
        let grid = cubarium_rules::water::Grid {
            width: 1,
            depth: 1,
            height: 8,
            wrap_z: false,
        };
        let found = cubarium_rules::water::column_heads(grid, 0, wet, &w.free, |i, h| {
            masked[i] = h;
        });
        assert_eq!(found, full, "the full mask");
        let dense = cached_scan(&w, 0).0;
        let rows = 1..=fills.len();
        (masked[rows.clone()].to_vec(), dense[rows].to_vec())
    }

    /// **Head from the packed full stack** (package H). A wet cell's head is the surface
    /// of the full stack it sits at the foot of — `s + free[s]` for the first row `s` at
    /// or above it that is not full — so a partial cell is its own level and a full
    /// stack takes the partial cell capping it. A stack capped by a roof (or a dry cell,
    /// or the world top) keeps its top cell's own surface, the old answer. Masks and the
    /// dense walk agree on every column.
    #[test]
    fn a_wet_cell_takes_the_head_of_the_full_stack_it_is_under() {
        for (fills, roof, expected) in [
            // Hollow: films under a half cell. Each is its own level.
            (
                vec![1e-10, 1e-10, 0.5],
                None,
                vec![1.0 + 1e-10, 2.0 + 1e-10, 3.5],
            ),
            // Packed: the old run-top answer, unchanged.
            (vec![1.0, 1.0, 0.5], None, vec![3.5, 3.5, 3.5]),
            // Full to a roof at row 4: the roof row.
            (vec![1.0, 1.0, 1.0], Some(4), vec![4.0, 4.0, 4.0]),
            // Unpacked: a partial cell under a full stack capped by a partial one.
            (vec![0.3, 1.0, 1.0, 0.2], None, vec![1.3, 4.2, 4.2, 4.2]),
        ] {
            let (masked, dense) = heads_both_ways(&fills, roof);
            assert_eq!(masked, expected, "mask scan of {fills:?}");
            assert_eq!(dense, expected, "dense walk of {fills:?}");
        }
    }

    /// The defect the census found (382ef3a): the bottom film of a hollow stack used to
    /// push with the stack top's head and displace slivers up a dry neighbour's column.
    /// Now it offers only across its own row. Read off the proposals the exchange made.
    #[test]
    fn a_hollow_stack_does_not_push_its_bottom_film_up_a_dry_neighbour() {
        // Column 0 holds the stack, column 1 is dry, column 2 is rock to the top so the
        // stack has exactly one horizontal neighbour. No film retention (WATER-FILM): its
        // 2 mm would hold this 1 m fixture's millimetre bottom film by itself.
        let mut w = World::empty(Config {
            film_retention_rock_m: 0.0,
            film_retention_soil_m: 0.0,
            ..cfg(3, 8)
        });
        for y in 1..8 {
            w.apply(Command::SetMaterial {
                x: 2,
                y,
                z: 0,
                material: Material::Rock,
            });
        }
        // Films deeper than the spreading depth (package C), so the bottom one still
        // offers sideways and the test is about its head.
        for (y, volume_m3) in [(1, 1e-3), (2, 1e-3), (3, 0.5)] {
            w.apply(Command::AddWater {
                x: 0,
                y,
                z: 0,
                volume_m3,
            });
        }
        let plane = 3;
        let bottom = plane; // (0, 1)
        // What the single-source exchange proposes from this state, then the exchange.
        let from_bottom: Vec<(usize, usize, f64)> = super::rules_proposals(&mut w)
            .into_iter()
            .filter(|&(from, _, _)| from == bottom)
            .collect();
        exchange(&mut w, 1);
        assert!(
            from_bottom.iter().any(|&(_, to, _)| to == bottom + 1),
            "the bottom film offered nothing across its own row: {from_bottom:?}"
        );
        let raised: Vec<_> = from_bottom
            .iter()
            .filter(|&&(_, to, _)| to >= 2 * plane)
            .collect();
        assert!(
            raised.is_empty(),
            "the bottom film pushed up the neighbour's column: {raised:?}"
        );
        assert!(residual(&w).abs() < 1e-12);
    }

    fn assert_offer_paths_match(w: &World, y: usize, q: f64) {
        let height = w.config.height as usize;
        let mut reference = Scratch::default();
        reference.ensure(height, 1, cubarium_rules::wrap::Wrap::ring(1, 1));
        scan_column(
            &w.free,
            1,
            0,
            &w.void_runs.runs,
            &mut reference.head,
            &mut reference.room_target,
            &mut reference.run_top,
        );
        // One column, so its world index is its row.
        let reference_placed = offer_up_the_run(w, 1, y, q, &mut reference);

        // The per-column rule's displacement walk over the same column.
        let mut full = vec![0u128; height.div_ceil(MASK_ROWS)];
        for row in 0..height {
            if w.free[row] >= 1.0 - ROOM_EPS {
                full[row / MASK_ROWS] |= 1u128 << (row % MASK_ROWS);
            }
        }
        let wet = vec![0u128; height.div_ceil(MASK_ROWS)];
        let field = cubarium_rules::water::Field {
            grid: cubarium_rules::water::Grid {
                width: 1,
                depth: 1,
                height,
                wrap_z: false,
            },
            layout: cubarium_rules::water::Stride(height.div_ceil(MASK_ROWS)),
            free: &w.free,
            void: &w.void_runs.mask,
            soil: &[],
            sky: &[],
            wet: &wet,
            full: &full,
            head: &[],
            drive: &[],
        };
        let mut offers = Vec::new();
        let placed = cubarium_rules::water::walk(&field, 0, y, q, |row, t| offers.push((row, t)));
        assert_eq!(placed, reference_placed, "placed from y={y}");
        assert_eq!(offers, reference.offers, "offers from y={y}");
        if height <= MASK_ROWS {
            // The one-word layout the drivers pick for a short world walks the same way.
            let one = cubarium_rules::water::Field {
                grid: field.grid,
                layout: cubarium_rules::water::One,
                free: field.free,
                void: field.void,
                soil: field.soil,
                sky: field.sky,
                wet: field.wet,
                full: field.full,
                head: field.head,
                drive: field.drive,
            };
            let mut one_offers = Vec::new();
            let one_placed =
                cubarium_rules::water::walk(&one, 0, y, q, |row, t| one_offers.push((row, t)));
            assert_eq!(one_placed, placed, "one-word placed from y={y}");
            assert_eq!(one_offers, offers, "one-word offers from y={y}");
        }
    }
}
#[cfg(test)]
mod settle_tests {
    use super::{exchange, fall};
    use crate::{Command, Config, Material, World};

    fn cfg(width: u32, height: u32) -> Config {
        Config {
            width,
            height,
            depth: 1,
            voxel_m: 1.0,
            seed: 7,
            // These pin the exchange's own relaxation to the last bit, below what sleeping
            // columns (SLEEPING-WATER) resolve; sleeping has tests of its own. And below the
            // deadband (SLEEPING-WATER-R2), which stops a pool within a millionth of a cell a
            // face of level instead of letting it relax to the last bit.
            water_sleep: crate::WaterSleep {
                enabled: false,
                ..crate::WaterSleep::default()
            },
            free_flow_deadband: 0.0,
            // The local exchange alone (the exchange's own settling): it still moves every face the
            // virtual pipes do not own (caves), and these pin its rule face by face (PIPES).
            pipes: crate::Pipes { enabled: false, ..crate::Pipes::default() },
            ..Config::default()
        }
    }

    fn rock_column(w: &mut World, x: i64) {
        for y in 1..w.config.height {
            w.apply(Command::SetMaterial {
                x,
                y,
                z: 0,
                material: Material::Rock,
            });
        }
    }

    /// Pour `units` into column `x` from the floor up, as settled water.
    fn pour(w: &mut World, x: i64, mut units: f64) {
        for y in 1..w.config.height {
            if units <= 0.0 {
                break;
            }
            let got = w.apply(Command::AddWater {
                x,
                y,
                z: 0,
                volume_m3: units.min(1.0),
            });
            units -= got;
        }
    }

    fn column(w: &World, x: i64) -> f64 {
        (1..w.config.height)
            .map(|y| w.view().free_at(x, y, 0))
            .sum()
    }

    fn residual(w: &World) -> f64 {
        w.view().stored_m3() - w.view().ledger.expected_stored()
    }

    /// Two columns side by side on a bedrock floor, walled on their other sides, with
    /// `k` full rows each under a partial top: 0.8 on the left, 0.2 on the right. They
    /// face each other across `k + 1` wet rows. The level is `k + 0.5` above the floor.
    fn pair(k: u32) -> World {
        let mut w = World::empty(cfg(4, k + 4));
        rock_column(&mut w, 2);
        rock_column(&mut w, 3);
        pour(&mut w, 0, f64::from(k) + 0.8);
        pour(&mut w, 1, f64::from(k) + 0.2);
        w
    }

    /// The two-column cycle the C tests found: joined over one row or four, the high
    /// column only ever loses water, the heads never cross, and the pair levels and stops.
    #[test]
    fn two_columns_joined_over_several_rows_level_without_swapping() {
        for k in [1, 2, 4] {
            let mut w = pair(k);
            let mut last = column(&w, 0);
            let mut still = None;
            for substep in 0..400 {
                fall(&mut w, 1);
                exchange(&mut w, 1);
                let (a, b) = (column(&w, 0), column(&w, 1));
                assert!(
                    a - b >= -1e-12,
                    "k = {k}: the heads crossed at substep {substep}: {a} against {b}"
                );
                let change = a - last;
                assert!(
                    change <= 1e-15,
                    "k = {k}: the high column gained {change} at substep {substep}"
                );
                if change.abs() < 1e-12 {
                    still.get_or_insert(substep);
                } else {
                    still = None;
                }
                last = a;
            }
            let (a, b) = (column(&w, 0), column(&w, 1));
            assert!((a - b).abs() < 1e-9, "k = {k}: not level: {a} against {b}");
            assert!(
                (a - (f64::from(k) + 0.5)).abs() < 1e-9,
                "k = {k}: level {a}, not {}",
                f64::from(k) + 0.5
            );
            let still = still.expect("still moving at the end");
            assert!(still < 100, "k = {k}: still only from substep {still}");
            assert!(residual(&w).abs() < 1e-12);
        }
    }

    /// A pool six columns wide, two rows deep with a heap in one column, and nothing
    /// forcing it: it spreads, levels, and then the exchange proposes nothing at all,
    /// substep after substep. The slowest mode of a six-column pool relaxes by about 6 %
    /// a substep, so the columns agree to the last bit after roughly 550 substeps (under
    /// half a minute of world time); before package P two full rows swapped forever.
    #[test]
    fn a_pool_at_rest_proposes_nothing() {
        let mut w = World::empty(cfg(8, 6));
        rock_column(&mut w, 6);
        rock_column(&mut w, 7);
        for x in 0..6 {
            pour(&mut w, x, if x == 0 { 3.5 } else { 2.0 });
        }
        let mut quiet_from = None;
        for substep in 0..900 {
            fall(&mut w, 1);
            let edges = super::rules_proposals(&mut w).len();
            exchange(&mut w, 1);
            if edges == 0 {
                quiet_from.get_or_insert(substep);
            } else {
                assert!(
                    substep < 700,
                    "{edges} proposals at substep {substep}, after the pool should be still"
                );
                quiet_from = None;
            }
        }
        assert!(
            quiet_from.is_some_and(|s| s < 700),
            "never still: {quiet_from:?}"
        );
        let level = column(&w, 0);
        for x in 1..6 {
            assert!((column(&w, x) - level).abs() < 1e-9, "column {x}");
        }
        assert!(residual(&w).abs() < 1e-12);
    }
}

/// **Minimum spreading depth** (package C): a giver whose own free water is shallower than
/// [`MIN_SPREAD_DEPTH_M`] makes no horizontal offer. Everything else it does is unchanged,
/// and nothing is deleted. The fixtures are 1 m cells, so the threshold in cell units is
/// the constant itself.
#[cfg(test)]
mod spread_tests {
    use super::{MIN_SPREAD_DEPTH_M, evaporate, exchange, fall, infiltrate};
    use crate::{Command, Config, DT, Material, World};

    fn cfg(width: u32, height: u32) -> Config {
        Config {
            width,
            height,
            depth: 1,
            voxel_m: 1.0,
            seed: 7,
            // Package C alone: the deadband (SLEEPING-WATER-R2, a millionth of a cell) would
            // hold back films just above this 1 m fixture's spreading depth by itself, and
            // so would the floors' film retention (WATER-FILM, millimetres).
            free_flow_deadband: 0.0,
            film_retention_rock_m: 0.0,
            film_retention_soil_m: 0.0,
            // The local exchange alone (the exchange's spreading depth): it still moves every face the
            // virtual pipes do not own (caves), and these pin its rule face by face (PIPES).
            pipes: crate::Pipes { enabled: false, ..crate::Pipes::default() },
            ..Config::default()
        }
    }

    /// The threshold in cell units on a 1 m fixture.
    fn threshold() -> f64 {
        MIN_SPREAD_DEPTH_M / 1.0
    }

    fn rock(w: &mut World, x: i64, y: u32, material: Material) {
        w.apply(Command::SetMaterial {
            x,
            y,
            z: 0,
            material,
        });
    }

    fn add(w: &mut World, x: i64, y: u32, volume_m3: f64) {
        w.apply(Command::AddWater {
            x,
            y,
            z: 0,
            volume_m3,
        });
    }

    fn free_at(w: &World, x: i64, y: u32) -> f64 {
        w.view().free_at(x, y, 0)
    }

    fn residual(w: &World) -> f64 {
        w.view().stored_m3() - w.view().ledger.expected_stored()
    }

    /// A film on the bedrock of column 0; column 1 is dry and column 2 is rock, so the
    /// film has exactly one horizontal neighbour and nothing below it to fall into.
    fn film_beside_a_dry_cell(film: f64) -> World {
        let mut w = World::empty(cfg(3, 4));
        for y in 1..4 {
            rock(&mut w, 2, y, Material::Rock);
        }
        add(&mut w, 0, 1, film);
        w
    }

    #[test]
    fn a_film_below_the_threshold_stays_beside_a_dry_cell() {
        let film = 0.5 * threshold();
        let mut w = film_beside_a_dry_cell(film);
        assert_eq!(free_at(&w, 0, 1), film);
        exchange(&mut w, 1);
        assert_eq!(free_at(&w, 0, 1), film, "the film moved");
        assert_eq!(free_at(&w, 1, 1), 0.0, "the dry neighbour got water");
    }

    #[test]
    fn a_film_just_above_the_threshold_spreads_as_before() {
        let film = 1.01 * threshold();
        let mut w = film_beside_a_dry_cell(film);
        exchange(&mut w, 1);
        assert!(free_at(&w, 1, 1) > 0.0, "the film did not spread");
        assert!(free_at(&w, 0, 1) < film);
        assert!(residual(&w).abs() < 1e-15);
    }

    #[test]
    fn a_film_below_the_threshold_still_soaks_in_evaporates_and_falls() {
        let film = 0.5 * threshold();

        // Soaks in: the film on a soil cell.
        let mut w = World::empty(cfg(1, 4));
        rock(&mut w, 0, 1, Material::Soil);
        add(&mut w, 0, 2, film);
        infiltrate(&mut w, DT / 4.0, 1);
        assert!(free_at(&w, 0, 2) < film, "the film did not soak in");

        // Evaporates: on the bedrock of an open column.
        let mut w = World::empty(Config {
            evaporation_m_per_s: 1e-6,
            ..cfg(1, 4)
        });
        add(&mut w, 0, 1, film);
        evaporate(&mut w);
        assert!(free_at(&w, 0, 1) < film, "the film did not evaporate");

        // Falls, and offers downward in the exchange: the film in the air over an empty
        // cell.
        let mut w = World::empty(cfg(1, 5));
        add(&mut w, 0, 3, film);
        fall(&mut w, 1);
        assert_eq!(free_at(&w, 0, 2), film, "the film did not fall");
        exchange(&mut w, 1);
        assert_eq!(free_at(&w, 0, 1), film, "the exchange did not move it down");
        assert_eq!(free_at(&w, 0, 2), 0.0);
    }

    /// The thin top cell of a lake does not hold back the full cells under it: they push by
    /// their own `free`, and the lake levels against a lower pool.
    ///
    /// The lake and the pool are joined by a one-row passage, as the U-tube fixtures are.
    /// Two columns side by side over two or more full rows would not do: each row pushes
    /// half of the same head difference, so two rows move the whole of it and the pair
    /// swaps back and forth every substep — a 2-cycle the exchange has with or without the
    /// spreading depth, which this test is not about.
    #[test]
    fn a_lake_with_a_thin_surface_cell_still_levels_against_a_lower_pool() {
        // Column 0 is the lake shaft, column 1 a dry passage along row 1, column 2 the
        // pool's shaft and column 3 rock.
        let mut w = World::empty(cfg(4, 7));
        for y in 1..7 {
            rock(&mut w, 3, y, Material::Rock);
            if y >= 2 {
                rock(&mut w, 1, y, Material::Rock);
            }
        }
        for y in 1..4 {
            add(&mut w, 0, y, 1.0);
        }
        add(&mut w, 0, 4, 0.5 * threshold());
        add(&mut w, 2, 1, 0.5);
        exchange(&mut w, 1);
        assert!(
            free_at(&w, 1, 1) > 0.0,
            "the lake's full cells did not push into the passage"
        );
        for _ in 0..200 {
            w.step();
        }
        let column = |x: i64| (1..7).map(|y| free_at(&w, x, y)).sum::<f64>();
        assert!(
            (free_at(&w, 1, 1) - 1.0).abs() < 1e-9,
            "the passage is not full"
        );
        assert!(
            (column(0) - column(2)).abs() < 1e-3,
            "not level: {} against {}",
            column(0),
            column(2)
        );
        assert!(residual(&w).abs() < 1e-12);
    }

    /// Rain in films on a staircase of rock, soil and bare bedrock steps — much of it
    /// shallower than the threshold, some of it deeper — conserves water.
    ///
    /// The bedrock steps are WATER-TABLE (b)'s: rock and soil take a sub-threshold film in
    /// the substep it lands, so before the buckets the only films left under the threshold
    /// at the end were rounding residues of infiltration (a cell left at 1e-18 after giving
    /// its water), which the buckets no longer leave. A film on bedrock has nowhere to soak
    /// to and stays, so the rule is exercised by real films.
    #[test]
    fn a_shower_of_films_conserves_water() {
        let mut w = World::empty(Config {
            evaporation_m_per_s: 1e-7,
            ..cfg(8, 6)
        });
        for x in 0..8i64 {
            for y in 1..=(x as u32 % 4) {
                let material = if x % 4 == 3 && y == x as u32 % 4 {
                    Material::Bedrock
                } else if y == 1 {
                    Material::Soil
                } else {
                    Material::Rock
                };
                rock(&mut w, x, y, material);
            }
        }
        let mut thin_seen = 0;
        for tick in 0..200 {
            let per_column = if tick % 5 == 0 { 30.0 } else { 0.3 } * threshold();
            w.apply(Command::RainPulse {
                volume_m3: 8.0 * per_column,
            });
            w.step();
            thin_seen += w
                .free
                .iter()
                .filter(|&&f| f > 0.0 && f < threshold())
                .count();
        }
        assert!(
            thin_seen > 0,
            "no film under the threshold: the rule went unexercised"
        );
        assert!(residual(&w).abs() < 1e-12, "residual {}", residual(&w));
    }
}

/// The cached sky (package PA): the per-column sky floor from the terrain cache plus the
/// wet set give the same cells the ceiling-down walk found, on every kind of column and
/// across terrain edits; and a real shower on the shipped `small` ring conserves water.
#[cfg(test)]
mod sky_tests {
    use super::{open_water_at, open_water_cell_walk, sky_cell_at, sky_cell_walk, sky_tops};
    use crate::{Command, Config, Material, Preset, World};

    /// Every column's cached answers against the walk, and the sky floor against a walk of
    /// its own: the lowest row with nothing solid between it and the ceiling.
    fn assert_matches_the_walk(w: &mut World, when: &str) {
        let top = sky_tops(w);
        let (width, depth, height) = (w.config.width, w.config.depth, w.config.height);
        for z in 0..depth {
            for x in 0..width {
                let col = (z * width + x) as usize;
                let floor = (0..height)
                    .rev()
                    .take_while(|&y| !w.view().material_at(x as i64, y, z).is_solid())
                    .last()
                    .unwrap_or(height);
                assert_eq!(
                    w.void_runs.sky_floor[col], floor,
                    "sky floor of ({x}, {z}) {when}"
                );
                assert_eq!(
                    sky_cell_at(w, col, top[col]),
                    sky_cell_walk(w, x as i64, z),
                    "sky cell of ({x}, {z}) {when}"
                );
                assert_eq!(
                    open_water_at(w, col, top[col]),
                    open_water_cell_walk(w, x as i64, z),
                    "open water of ({x}, {z}) {when}"
                );
            }
        }
    }

    fn set(w: &mut World, x: i64, y: u32, z: u32, material: Material) {
        w.apply(Command::SetMaterial { x, y, z, material });
    }

    fn water(w: &mut World, x: i64, y: u32, z: u32, volume_m3: f64) {
        w.apply(Command::AddWater { x, y, z, volume_m3 });
    }

    #[test]
    fn tall_sky_and_evaporation_use_the_highest_open_word() {
        for height in [129, 138, 168, 256, 259] {
            let mut w = World::empty(Config {
                width: 3,
                depth: 1,
                height,
                voxel_m: 1.0,
                evaporation_m_per_s: 0.01,
                ..Config::default()
            });
            water(&mut w, 0, 127, 0, 0.5);
            water(&mut w, 1, 128, 0, 0.5);
            water(&mut w, 2, height - 1, 0, 0.5);
            assert_matches_the_walk(&mut w, "before evaporation");
            assert_eq!(sky_tops(&mut w), [127, 128, height - 1]);
            let before = w.free.clone();
            super::evaporate(&mut w);
            for (col, y) in [(0, 127usize), (1, 128), (2, height as usize - 1)] {
                let i = y * 3 + col;
                assert!(
                    w.free[i] < before[i],
                    "height {height}, row {y}: no evaporation"
                );
            }
            // Water below a roof in a later word cannot become the sky's wet cell.
            if height > 129 {
                set(&mut w, 1, 129, 0, Material::Rock);
                assert_matches_the_walk(&mut w, "after a roof at row 129");
                assert_eq!(sky_tops(&mut w)[1], u32::MAX);
            }
        }
    }

    /// Row `z = 0`, one column each: sky-open ground with a film; a roofed column with
    /// water under the roof; a grotto with water in the pocket and on the roof; a column
    /// packed to the ceiling; a brim-full cell with dry air over it; a brim-full top row.
    /// Row `z = 1` is dry air to the floor.
    fn columns() -> World {
        let mut w = World::empty(Config {
            width: 6,
            height: 10,
            depth: 2,
            voxel_m: 1.0,
            seed: 3,
            ..Config::default()
        });
        for y in 0..3 {
            set(&mut w, 0, y, 0, Material::Rock);
        }
        water(&mut w, 0, 3, 0, 0.3);
        set(&mut w, 1, 7, 0, Material::Rock);
        water(&mut w, 1, 0, 0, 1.0);
        water(&mut w, 1, 1, 0, 0.5);
        for y in [0, 1, 5] {
            set(&mut w, 2, y, 0, Material::Soil);
        }
        water(&mut w, 2, 2, 0, 0.7);
        water(&mut w, 2, 6, 0, 0.2);
        set(&mut w, 3, 9, 0, Material::Rock);
        water(&mut w, 3, 4, 0, 0.4);
        for y in 0..4 {
            set(&mut w, 4, y, 0, Material::Rock);
        }
        water(&mut w, 4, 4, 0, 1.0);
        for y in 0..9 {
            set(&mut w, 5, y, 0, Material::Rock);
        }
        water(&mut w, 5, 9, 0, 1.0);
        w
    }

    #[test]
    fn the_cached_sky_equals_the_walk_on_open_roofed_and_grotto_columns() {
        let mut w = columns();
        assert_matches_the_walk(&mut w, "as built");
        // The fixture really has the cases: open water on the ground, none under a roof,
        // the grotto's roof-top film seen and its pocket not, a packed column refused.
        let top = sky_tops(&mut w);
        assert!(open_water_at(&w, 0, top[0]).is_some());
        assert_eq!(
            open_water_at(&w, 1, top[1]),
            None,
            "roofed water is not open"
        );
        assert_eq!(
            sky_cell_at(&w, 3, top[3]),
            None,
            "a packed column has no sky"
        );
        assert_eq!(
            sky_cell_at(&w, 5, top[5]),
            None,
            "a full top row has no room"
        );
    }

    #[test]
    fn a_terrain_edit_that_opens_or_closes_a_column_moves_the_sky_floor() {
        let mut w = columns();
        assert_matches_the_walk(&mut w, "before the edits");
        // Open: the roofed column loses its roof, and its water is under the sky.
        set(&mut w, 1, 7, 0, Material::Air);
        assert_matches_the_walk(&mut w, "after opening the roof");
        let top = sky_tops(&mut w);
        assert!(open_water_at(&w, 1, top[1]).is_some());
        // Close: a lid over the open ground column and a ceiling cell over dry air.
        set(&mut w, 0, 8, 0, Material::Rock);
        set(&mut w, 0, 9, 1, Material::Rock);
        assert_matches_the_walk(&mut w, "after closing two columns");
        let top = sky_tops(&mut w);
        assert_eq!(open_water_at(&w, 0, top[0]), None);
        assert_eq!(sky_cell_at(&w, 6, top[6]), None);
        // And the water moving under a fixed terrain is read fresh every time.
        for tick in 0..20 {
            w.step();
            assert_matches_the_walk(&mut w, &format!("after tick {tick}"));
        }
    }

    /// A shower on the shipped `small` ring: it starts, it rains, the cached sky is the
    /// walk on the real landform every tick, and the ledger closes.
    #[test]
    fn a_shower_on_the_small_ring_conserves_water() {
        let preset = Preset::find("small").expect("small is a shipped preset");
        let mut w = World::new(Config {
            seed: 1,
            ..preset.config()
        });
        assert!(w.config.closed_water_budget);
        let events = w.ledger.rain_events;
        let rain_before = w.ledger.rain_in;
        assert!(
            w.open_with_rain(),
            "a closed world with water aloft can rain"
        );
        for tick in 0..40 {
            if tick % 10 == 0 {
                assert_matches_the_walk(&mut w, &format!("at shower tick {tick}"));
            }
            w.step();
            let v = w.view();
            let residual = v.stored_m3() - v.ledger.expected_stored();
            assert!(
                residual.abs() < 1e-9,
                "residual {residual:e} m3 at shower tick {tick}"
            );
        }
        // The shipped ring starts with more aloft than its air holds, so the shower may
        // turn into a forced downpour at once; either way it rains throughout.
        assert!(w.ledger.rain_events > events, "the shower did not start");
        assert!(w.ledger.rain_in > rain_before, "the shower placed no rain");
        assert_ne!(
            w.weather.mode,
            crate::weather::RainMode::Clear,
            "an opening shower ended in two seconds"
        );
    }
}

/// The closed water budget: nothing leaves but `displaced_out`, and the arithmetic says
/// so. Every assertion here is conservation, never a pinned number
/// (`design/handoffs/voxel-water-cycle-2026-09-20.md`).
#[cfg(test)]
mod closed_budget_tests {
    use super::*;
    use crate::{Command, Config, Material};

    const TICKS: u32 = 200;

    fn config(closed: bool) -> Config {
        Config {
            width: 8,
            height: 8,
            depth: 2,
            voxel_m: 0.25,
            rain_m_per_s: 0.002,
            evaporation_m_per_s: 0.0004,
            outlet_m3_per_s: 0.001,
            closed_water_budget: closed,
            initial_atmosphere_m3: if closed { 0.2 } else { 0.0 },
            // A sky that holds twice the world's water: RH under 0.4, so the puddle
            // evaporates and nothing is forced.
            climate: crate::weather::Climate {
                capacity_share: 2.0,
                ..crate::weather::Climate::tropical_jungle()
            },
            ..Config::default()
        }
    }

    /// A climate with every hazard at zero: the only rain is a forced downpour.
    fn no_natural_rain() -> crate::weather::Climate {
        let mut c = crate::weather::Climate::tropical_jungle();
        for m in [&mut c.drizzle, &mut c.shower, &mut c.downpour] {
            m.lambda_max_per_h = 0.0;
        }
        c
    }

    /// Bedrock floor, one soil row on it, a puddle above that, and the outlet at the
    /// puddle's own row so the export has something to take.
    fn fixture(closed: bool) -> World {
        let c = config(closed);
        let (width, depth) = (c.width as i64, c.depth);
        let mut w = World::empty(c);
        for x in 0..width {
            for z in 0..depth {
                w.apply(Command::SetMaterial {
                    x,
                    y: 1,
                    z,
                    material: Material::Soil,
                });
            }
        }
        for x in 0..width {
            for z in 0..depth {
                w.apply(Command::AddWater {
                    x,
                    y: 2,
                    z,
                    volume_m3: 0.004,
                });
            }
        }
        w.set_outlet_cell(Some((0, 2, 0)));
        w.apply(Command::SetOutlet { open: true });
        w
    }

    fn run(w: &mut World, ticks: u32) {
        for t in 0..ticks {
            // One plant-sized withdrawal part way in, so transpiration is in the books
            // too and not only evaporation and the outlet.
            if t == ticks / 2 {
                w.apply(Command::WithdrawPore {
                    x: 3,
                    y: 1,
                    z: 0,
                    volume_m3: 0.001,
                });
            }
            w.step_with(1);
        }
    }

    #[test]
    fn a_closed_world_keeps_every_drop_it_started_with() {
        let mut w = fixture(true);
        let before = w.view().total_water_m3();
        run(&mut w, TICKS);
        let v = w.view();
        assert!(
            v.water_residual().abs() < 1e-9,
            "in-world residual {:e}",
            v.water_residual()
        );
        assert!(
            v.atmosphere_residual().abs() < 1e-9,
            "atmosphere residual {:e}",
            v.atmosphere_residual()
        );
        assert!(
            v.total_residual().abs() < 1e-9,
            "total residual {:e}",
            v.total_residual()
        );
        assert_eq!(v.ledger.displaced_out, 0.0, "nothing was displaced");
        assert!(
            (v.total_water_m3() - before).abs() < 1e-9,
            "a closed world with no user input holds what it held: {before} then {}",
            v.total_water_m3()
        );
    }

    /// The three loss terms are the store's income, to the drop. This is what makes
    /// `evaporation_out`, `transpiration_out` and `outlet_out` mean "into the store"
    /// rather than "out of the world".
    #[test]
    fn the_losses_are_the_stores_income() {
        let mut w = fixture(true);
        run(&mut w, TICKS);
        let l = w.view().ledger.clone();
        assert!(l.evaporation_out > 0.0, "the puddle must evaporate");
        assert!(l.outlet_out > 0.0, "the outlet must export");
        assert!(l.transpiration_out > 0.0, "the withdrawal must be booked");
        let deposited = l.evaporation_out + l.transpiration_out + l.outlet_out;
        assert!(
            (l.atmosphere_in - deposited).abs() < 1e-9,
            "atmosphere_in {} is not the three losses {deposited}",
            l.atmosphere_in
        );
        assert_eq!(l.user_atmosphere_in, 0.0, "no lever was pulled");
    }

    /// Rain in a closed world is the store spending itself: never more than the store
    /// ever held, and every drop of it withdrawn before it fell.
    #[test]
    fn rain_only_ever_comes_out_of_the_store() {
        let mut w = fixture(true);
        assert!(w.open_with_rain());
        run(&mut w, TICKS);
        let l = w.view().ledger.clone();
        assert!(l.rain_events > 0, "the shower never started");
        assert!(
            l.rain_in > 0.0 && (l.rain_in - l.atmosphere_out).abs() < 1e-9,
            "rain {} is not what the store paid out {}",
            l.rain_in,
            l.atmosphere_out
        );
        assert!(
            l.atmosphere_out <= l.initial_atmosphere + l.atmosphere_in + 1e-9,
            "the store paid out {} of the {} it ever held",
            l.atmosphere_out,
            l.initial_atmosphere + l.atmosphere_in
        );
    }

    // ---- river re-entry ---------------------------------------------------------------

    /// A slab with a named spring cell on open ground and a charged sky.
    fn stream_slab(atmosphere_m3: f64, rate: f64, roofed: bool) -> World {
        let c = Config {
            width: 8,
            height: 8,
            depth: 2,
            voxel_m: 0.25,
            rain_m_per_s: 3.5e-5,
            evaporation_m_per_s: 0.0,
            closed_water_budget: true,
            initial_atmosphere_m3: atmosphere_m3,
            // Rain would muddy the arithmetic: no hazards, and a sky big enough that the
            // store stands at RH 0.5, far from a forced downpour.
            climate: crate::weather::Climate {
                capacity_share: 2.0,
                ..no_natural_rain()
            },
            reentry_m3_per_s: rate,
            ..Config::default()
        };
        let mut w = World::empty(c.clone());
        for x in 0..c.width as i64 {
            for z in 0..c.depth {
                w.apply(Command::SetMaterial {
                    x,
                    y: 1,
                    z,
                    material: Material::Soil,
                });
            }
        }
        if roofed {
            // The seep's own cell is rock: `emerge` stops at the first solid, so there is
            // nowhere for the stream to come out and nothing is withdrawn.
            w.apply(Command::SetMaterial {
                x: 3,
                y: 2,
                z: 0,
                material: Material::Rock,
            });
        }
        w.set_spring_cell(Some((3, 2, 0)));
        w
    }

    /// The stream moves water out of the sky and into the world, and the books hold it
    /// term for term. It stops at its floor — it may never take the whole sky — and a
    /// rate of zero is no stream at all.
    #[test]
    fn reentry_moves_store_to_spring_and_conserves() {
        let rate = 0.002;
        let mut w = stream_slab(0.5, rate, false);
        let before = w.atmosphere_m3();
        run(&mut w, 100);
        let v = w.view();
        let want = 100.0 * rate * DT;
        assert!(
            (v.ledger.reentry_in - want).abs() <= 1e-9 * want,
            "a hundred ticks of stream: {} against {want}",
            v.ledger.reentry_in
        );
        // The sky paid exactly that out. Its *net* change is smaller, because the
        // harness's one plant-sized withdrawal transpires back into it part way through —
        // which is the point of booking the two directions apart.
        assert!(
            (v.ledger.atmosphere_out - want).abs() <= 1e-9 * want,
            "the sky paid for every drop: out {} against {want}",
            v.ledger.atmosphere_out
        );
        assert!(
            (before - w.atmosphere_m3() - (want - v.ledger.transpiration_out)).abs() <= 1e-9,
            "and its net change is what it paid less what came back: {} -> {}, ledger {:?}",
            before,
            w.atmosphere_m3(),
            v.ledger
        );
        assert!(v.total_residual().abs() < 1e-9, "{}", v.total_residual());
        assert_eq!(v.ledger.rain_events, 0, "no rain muddied this window");

        // At the floor the stream stops.
        let mut starved = stream_slab(0.0, rate, false);
        run(&mut starved, 100);
        assert_eq!(starved.view().ledger.reentry_in, 0.0);

        // And no rate is no stream.
        let mut off = stream_slab(0.5, 0.0, false);
        run(&mut off, 100);
        assert_eq!(off.view().ledger.reentry_in, 0.0);
        assert_eq!(off.atmosphere_m3(), 0.5);
    }

    /// A spring under rock pushes nothing out, and keeps what it could not push.
    #[test]
    fn a_roofed_spring_keeps_the_store() {
        let mut w = stream_slab(0.5, 0.002, true);
        run(&mut w, 100);
        let v = w.view();
        assert_eq!(v.ledger.reentry_in, 0.0, "the roof stopped it");
        assert_eq!(w.atmosphere_m3(), 0.5, "and nothing was withdrawn");
        assert!(v.total_residual().abs() < 1e-9);
    }

    /// The open budget has no store to draw on, so there is nothing to return.
    #[test]
    fn the_open_budget_ignores_reentry() {
        let mut w = World::empty(Config {
            closed_water_budget: false,
            reentry_m3_per_s: 0.002,
            ..config(false)
        });
        w.set_spring_cell(Some((3, 2, 0)));
        run(&mut w, 100);
        assert_eq!(w.view().ledger.reentry_in, 0.0);
        assert_eq!(w.atmosphere_m3(), 0.0);
    }

    // ---- rain is an event ----------------------------------------------------------------
    /// **Rain is an event falling, not a rate in the config.** Under the closed cycle
    /// `rain_m_per_s` is R₀, the rate a shower falls *at*, and is always positive, so
    /// reading it as "is it raining" drew streaks on the panel every tick of a world that
    /// rained one minute in ten (Wrysk, 2026-09-21).
    #[test]
    fn closed_cycle_rain_is_only_an_event() {
        let mut w = World::empty(Config {
            climate: crate::weather::Climate {
                capacity_share: 2.0,
                ..no_natural_rain()
            },
            ..config(true)
        });
        assert!(w.config().rain_m_per_s > 0.0);
        w.step();
        assert!(!w.view().is_raining(), "a clear sky is not raining");
        assert!(w.open_with_rain());
        w.step();
        assert!(w.view().is_raining(), "the shower fell");
        assert!(w.view().weather.rain_m_per_s > 0.0);
        // An opening shower rains a minute before its stop humidity may end it.
        for _ in 0..1300 {
            w.step();
            if !w.view().is_raining() {
                break;
            }
        }
        assert!(
            !w.view().is_raining(),
            "and it stopped at its stop humidity"
        );
        assert_eq!(w.view().weather.rain_m_per_s, 0.0);

        // The open budget is unchanged: its rain really is prescribed, every tick.
        let mut open = World::empty(Config {
            rain_m_per_s: 0.002,
            ..Config::default()
        });
        open.step();
        assert!(open.view().is_raining());
    }

    /// An empty sky never rains, however high its hazards.
    #[test]
    fn an_empty_sky_never_rains() {
        let mut w = World::empty(Config {
            initial_atmosphere_m3: 0.0,
            climate: {
                let mut c = crate::weather::Climate::tropical_jungle();
                c.dry_gap_min_s = 0.0;
                c.dry_gap_max_s = 0.0;
                for m in [&mut c.drizzle, &mut c.shower, &mut c.downpour] {
                    m.lambda_max_per_h = f64::INFINITY;
                }
                c
            },
            ..config(true)
        });
        w.apply(Command::AddWater {
            x: 0,
            y: 2,
            z: 0,
            volume_m3: 0.004,
        });
        run(&mut w, TICKS);
        let v = w.view();
        assert!(v.ledger.evaporation_out > 0.0, "the puddle lifts");
        assert!(v.total_residual().abs() < 1e-9);
        // What rose, and only that, may come back down.
        assert!(v.ledger.rain_in <= v.ledger.evaporation_out + 1e-12);
    }

    /// The open budget is untouched: water still leaves, the store stays empty, and the
    /// one residual every existing fixture checks is still zero.
    #[test]
    fn the_open_budget_still_flows_through() {
        let mut w = fixture(false);
        let before = w.view().total_water_m3();
        run(&mut w, TICKS);
        let v = w.view();
        assert_eq!(v.atmosphere_m3, 0.0, "an open world holds nothing aloft");
        assert_eq!(v.ledger.atmosphere_in, 0.0);
        assert_eq!(v.ledger.atmosphere_out, 0.0);
        assert_eq!(v.ledger.rain_events, 0);
        assert!(v.ledger.evaporation_out > 0.0 && v.ledger.outlet_out > 0.0);
        assert!(v.ledger.rain_in > 0.0, "the prescribed rain must fall");
        assert!(v.water_residual().abs() < 1e-9);
        // Flow-through, stated as arithmetic: the rain came from outside the stores
        // (nothing was drawn) and the losses went outside them (nothing was deposited),
        // and the change in the world's water is exactly those fluxes.
        let l = v.ledger;
        let flowed = l.rain_in - l.evaporation_out - l.outlet_out - l.transpiration_out;
        assert!(
            (v.total_water_m3() - before - flowed).abs() < 1e-9,
            "an open world's water is {before} plus the through-flow {flowed}, not {}",
            v.total_water_m3()
        );
    }

    /// The user's lever: water aloft, the store's residual still zero, and the world's
    /// total up by exactly what the lever gave it. An open world refuses it.
    #[test]
    fn the_lever_puts_water_aloft_and_an_open_world_refuses_it() {
        let mut w = fixture(true);
        let before = w.view().total_water_m3();
        let took = w.apply(Command::AddAtmosphere { volume_m3: 0.5 });
        assert_eq!(took, 0.5);
        assert_eq!(w.apply(Command::AddAtmosphere { volume_m3: -1.0 }), 0.0);
        assert_eq!(
            w.apply(Command::AddAtmosphere {
                volume_m3: f64::NAN
            }),
            0.0
        );
        run(&mut w, TICKS);
        let v = w.view();
        assert_eq!(v.ledger.user_atmosphere_in, 0.5);
        assert!(v.atmosphere_residual().abs() < 1e-9);
        assert!(v.total_residual().abs() < 1e-9);
        assert!(
            (v.total_water_m3() - before - 0.5).abs() < 1e-9,
            "the lever added 0.5 to {before}, giving {}",
            v.total_water_m3()
        );

        let mut open = fixture(false);
        assert_eq!(open.apply(Command::AddAtmosphere { volume_m3: 0.5 }), 0.0);
        assert_eq!(open.view().ledger.atmosphere_in, 0.0);
    }

    /// The store is state, so it is saved; and a world claiming an atmosphere without
    /// the closed budget is not a world.
    #[test]
    fn the_store_survives_a_round_trip_and_an_open_world_may_not_hold_one() {
        let mut w = fixture(true);
        run(&mut w, TICKS / 2);
        let back = World::load(&w.save()).expect("a closed world round-trips");
        assert_eq!(back.atmosphere_m3(), w.atmosphere_m3());
        assert_eq!(back.view().ledger, w.view().ledger);
        // The weather is state too: the event, the gap, the temperature, the counts.
        assert_eq!(back.weather(), w.weather());

        // And the stream's own books: `reentry_in` is an inflow like any other, so a
        // resumed world's conservation identity has to carry it.
        let mut stream = stream_slab(0.5, 0.002, false);
        run(&mut stream, 50);
        assert!(stream.view().ledger.reentry_in > 0.0);
        let back = World::load(&stream.save()).expect("a streaming world round-trips");
        assert_eq!(back.view().ledger, stream.view().ledger);
        assert!(back.view().total_residual().abs() < 1e-9);

        let mut bad = fixture(false);
        bad.atmosphere_m3 = 1.0;
        let err = World::load(&bad.save()).expect_err("an open world holds no atmosphere");
        assert!(format!("{err:#}").contains("no atmosphere"), "{err:#}");
    }
}

/// Package 1c's loud deterministic check, at the level of the rate expression itself:
/// the world's stores round-trip a volume through a cell fraction, so an end-to-end
/// measurement can only be right to a couple of ulps (`tests/water_units.rs` pins that
/// half). Here the arithmetic is compared directly, bit for bit.
#[cfg(test)]
mod units_tests {
    use super::{Config, DT, Material, pore_flux_m3};
    use crate::material::REFERENCE_VOXEL_M;

    /// What the solver computed before package 1c: a fraction of a cell per tick.
    fn pre_1c(m: Material, c: &Config, dt: f64) -> f64 {
        c.materials.permeability_per_s(m) * dt * c.materials.pore_capacity(m) * c.voxel_volume()
    }

    fn grid(voxel_m: f64) -> Config {
        Config {
            voxel_m,
            ..Config::default()
        }
    }

    /// On the 0.25 m reference grid the new expression is the old one **bit for bit**,
    /// for every material and for a substep's `dt` as well as a tick's. Nothing on the
    /// reference grid is retuned by this package, and the check is exact rather than
    /// approximate so a reassociation can never creep in unnoticed.
    #[test]
    fn the_reference_grid_is_identical_bit_for_bit() {
        let c = grid(REFERENCE_VOXEL_M);
        for m in [
            Material::Air,
            Material::Bedrock,
            Material::Rock,
            Material::Soil,
        ] {
            for dt in [DT, DT / 4.0, DT / 3.0] {
                let (got, want) = (pore_flux_m3(m, &c, dt), pre_1c(m, &c, dt));
                assert_eq!(
                    got.to_bits(),
                    want.to_bits(),
                    "{m:?} at dt {dt}: {got} is not the pre-1c {want}"
                );
            }
        }
    }

    /// And off the reference grid it is the *conductivity* form — `K · A · dt` — to
    /// within two ulps, which is the whole point: the flux per unit area no longer
    /// depends on the cell. Two and not zero because the two orderings round
    /// `permeability · dt · pore_capacity` and `(permeability · pore_capacity) · dt`
    /// differently; see `pore_flux_m3` for why this side is the one that gives.
    #[test]
    fn the_helper_is_the_conductivity_form() {
        for voxel_m in [0.25, 0.125, 0.5, 1.0, 0.1] {
            let c = grid(voxel_m);
            for m in [Material::Rock, Material::Soil] {
                let got = pore_flux_m3(m, &c, DT);
                let want = c.materials.conductivity_m_per_s(m) * c.cell_area() * DT;
                assert!(
                    (got - want).abs() <= 2.0 * f64::EPSILON * want,
                    "{m:?} on {voxel_m} m cells: {got} against K·A·dt = {want}"
                );
            }
        }
    }

    /// The physical claim, stated on its own: the flux **per square metre** is the same
    /// on every grid, where before it was proportional to the cell.
    #[test]
    fn the_flux_per_unit_area_no_longer_depends_on_the_cell() {
        let m = Material::Soil;
        let reference = pore_flux_m3(m, &grid(0.25), DT) / grid(0.25).cell_area();
        for voxel_m in [0.125, 0.5, 1.0, 0.1] {
            let c = grid(voxel_m);
            let per_area = pore_flux_m3(m, &c, DT) / c.cell_area();
            assert!(
                (per_area - reference).abs() <= 1e-18,
                "{voxel_m} m cells pass {per_area} m per tick against {reference}"
            );
            // The bug this replaces, stated so it cannot come back silently.
            let pre = pre_1c(m, &c, DT) / c.cell_area();
            assert!(
                (pre - reference * (voxel_m / 0.25)).abs() <= 1e-18,
                "the pre-1c form was not proportional to the cell after all"
            );
        }
    }
}

/// **The water phases on a pool** (`design/handoffs/voxel-water-parallel-2026-09-24.md`):
/// a tick split across the process's pool follows the same tick on one thread to rounding,
/// conserves, and keeps the three active sets true to the arrays; and a world too tall for
/// a row mask runs the same per-column rules over several words. Tolerances, never bits.
#[cfg(test)]
mod pool_tests {
    use crate::{Command, Config, Material, Preset, World};

    /// The shipped `small` ring with a shower starting now.
    fn showering(seed: u64) -> World {
        let preset = Preset::find("small").expect("small is a shipped preset");
        let mut w = World::new(Config {
            seed,
            ..preset.config()
        });
        w.open_with_rain();
        w
    }

    fn residual(w: &World) -> f64 {
        let v = w.view();
        v.stored_m3() - v.ledger.expected_stored()
    }

    fn worst(a: &[f64], b: &[f64]) -> f64 {
        a.iter()
            .zip(b)
            .map(|(x, y)| (x - y).abs())
            .fold(0.0, f64::max)
    }

    /// Free water, pore water and the aquifer, m³.
    fn totals(w: &World) -> [f64; 3] {
        let v = w.config.voxel_volume();
        let free = w.free.iter().sum::<f64>() * v;
        let pore = w.soil.total_m3(&w.config.materials);
        [free, pore, w.aquifer_m3]
    }

    /// The wet set holds exactly the cells the free array says it should, and the soil's
    /// drainable runs exactly the runs over their field capacity.
    fn assert_sets_are_true(w: &World, when: &str) {
        let n = w.config.cells();
        let wet: Vec<usize> = (0..n)
            .filter(|&i| !w.material[i].is_solid() && w.free[i] > 0.0)
            .collect();
        assert_eq!(w.wet.members(), wet, "wet set {when}");
        assert_eq!(w.wet.len(), wet.len(), "wet count {when}");
        assert!(w.soil.drainable_is_true(&w.config.materials), "drainable runs {when}");
    }

    /// Every phase split across four workers — the exchange, fall, infiltration, drainage
    /// and the water table — holds the same water as the one-thread tick through the start
    /// of a shower (free, pore and aquifer totals, and the wet cells), with the ledger
    /// closed and the sets true.
    #[test]
    fn the_water_phases_on_a_pool_follow_one_thread_through_a_shower() {
        let mut one = showering(1);
        let mut pooled = one.clone();
        let rain_before = one.ledger.rain_in;
        for tick in 0..60 {
            one.step_with(1);
            pooled.step_with(4);
            for w in [&one, &pooled] {
                let r = residual(w);
                assert!(r.abs() < 1e-9, "tick {tick}: residual {r:e} m3");
            }
            // Statistics, not cells: a shower's falling films part at the last bit within
            // a few ticks and the per-cell difference grows from there, as it would
            // between any two orders of summation. What the water adds up to does not.
            let (a, b) = (totals(&one), totals(&pooled));
            for k in 0..3 {
                assert!(
                    (a[k] - b[k]).abs() <= 1e-9 * a[k].abs().max(1.0),
                    "tick {tick}: total {k} {} against {}",
                    a[k],
                    b[k]
                );
            }
            let (wa, wb) = (one.wet.len() as f64, pooled.wet.len() as f64);
            assert!(
                (wa - wb).abs() <= 0.01 * wa,
                "tick {tick}: wet cells {wa} against {wb}"
            );
            if tick % 20 == 19 {
                assert_sets_are_true(&one, &format!("on one thread, tick {tick}"));
                assert_sets_are_true(&pooled, &format!("on the pool, tick {tick}"));
            }
        }
        assert!(
            one.ledger.rain_in > rain_before,
            "the shower placed no rain"
        );
        assert!(one.wet.columns().is_some(), "a 72-row ring keeps row masks");
    }

    /// Soil over bedrock with an air pocket under it, a water table, and rain: `height`
    /// rows, the ground and the water all in the lowest ten.
    fn ground(height: u32) -> World {
        let mut w = World::empty(Config {
            width: 6,
            height,
            depth: 2,
            voxel_m: 0.25,
            seed: 7,
            rain_m_per_s: 2e-4,
            initial_aquifer_head_m: 0.5,
            ..Config::default()
        });
        for z in 0..2 {
            for x in 0..6i64 {
                for y in 1..=4 {
                    let material = if x >= 4 && y <= 3 {
                        Material::Rock
                    } else {
                        Material::Soil
                    };
                    w.apply(Command::SetMaterial { x, y, z, material });
                }
            }
            w.apply(Command::SetMaterial {
                x: 2,
                y: 2,
                z,
                material: Material::Air,
            });
        }
        for x in 0..3 {
            w.apply(Command::AddWater {
                x,
                y: 6,
                z: 0,
                volume_m3: 0.01,
            });
        }
        w
    }

    /// A tall world runs the mask-backed per-column phases: the same water as the same
    /// ground in a 128-row world, where the sets are row masks.
    #[test]
    fn a_tall_world_runs_the_column_phases_over_masks() {
        let mut tall = ground(131);
        let mut short = ground(128);
        for tick in 0..150 {
            tall.step_with(4);
            short.step_with(4);
            let r = residual(&tall);
            assert!(r.abs() < 1e-12, "tick {tick}: residual {r:e} m3");
            let rows = short.config.cells();
            assert!(
                worst(&tall.free[..rows], &short.free) <= 1e-9,
                "tick {tick}: free"
            );
            let (pt, ps): (Vec<f64>, Vec<f64>) =
                (0..rows).map(|i| (tall.view().pore(i), short.view().pore(i))).unzip();
            assert!(worst(&pt, &ps) <= 1e-9, "tick {tick}: pore");
            assert!((tall.aquifer_m3 - short.aquifer_m3).abs() <= 1e-12);
        }
        assert!(tall.wet.columns().is_some(), "131 rows use column masks");
        assert_sets_are_true(&tall, "after 150 ticks");
        // The rain soaked in, drained, and reached the aquifer.
        assert!(tall.soil.drainable_runs().count() > 0, "nothing is draining");
        assert!(
            (0..tall.config.cells()).any(|i| tall.view().pore(i) > 0.5),
            "the soil never wetted"
        );
    }
}

#[cfg(test)]
mod scratch_tests {
    use super::{exchange, pooled};
    use crate::{Command, Config, World};

    /// A flat floor with a mound of water on it, `width × depth` columns.
    fn puddle(width: u32, depth: u32) -> World {
        let mut w = World::empty(Config {
            width,
            height: 8,
            depth,
            voxel_m: 0.25,
            seed: 3,
            ..Config::default()
        });
        w.apply(Command::AddWater {
            x: 1,
            y: 1,
            z: 1,
            volume_m3: 0.05,
        });
        w
    }

    /// **The exchange's buffers belong to the world** (terrain-first package): a world
    /// stepped on a thread that has since ended still holds its own; a second world on the
    /// same thread starts with none and builds its own; a clone starts with none; and
    /// they are the world's fields, so they go when it drops. Both drivers: the serial
    /// one and the pooled one (`pooled`: enough columns and more than one thread).
    #[test]
    fn the_water_scratch_belongs_to_the_world_and_goes_with_it() {
        for (width, depth, threads) in [(8u32, 4u32, 1usize), (32, 16, 2)] {
            assert_eq!(
                pooled((width * depth) as usize, threads),
                threads > 1,
                "the fixture picks its driver"
            );
            let stepped_elsewhere = std::thread::spawn(move || {
                let mut a = puddle(width, depth);
                assert_eq!(a.water_scratch_bytes(), 0, "a fresh world has no scratch");
                exchange(&mut a, threads);
                a
            })
            .join()
            .expect("the stepping thread");
            assert!(
                stepped_elsewhere.water_scratch_bytes() > 0,
                "its scratch outlived the thread that built it"
            );
            assert_eq!(
                stepped_elsewhere.clone().water_scratch_bytes(),
                0,
                "a clone copies none"
            );

            let mut b = puddle(width, depth);
            assert_eq!(
                b.water_scratch_bytes(),
                0,
                "no thread's scratch is handed to another world"
            );
            exchange(&mut b, threads);
            assert!(b.water_scratch_bytes() > 0);
            drop(stepped_elsewhere);
            assert!(
                b.water_scratch_bytes() > 0,
                "dropping one world leaves another's alone"
            );
        }
    }

    /// Switching drivers keeps only the one in use.
    #[test]
    fn a_world_keeps_only_the_driver_it_steps_with() {
        let mut w = puddle(32, 16);
        exchange(&mut w, 2);
        assert!(w.water_scratch.parallel.is_some() && w.water_scratch.serial.is_none());
        exchange(&mut w, 1);
        assert!(
            w.water_scratch.parallel.is_none() && w.water_scratch.serial.is_some(),
            "the pooled driver's buffers went"
        );
        exchange(&mut w, 2);
        assert!(
            w.water_scratch.parallel.is_some() && w.water_scratch.serial.is_none(),
            "and the serial one's"
        );
    }
}

#[cfg(test)]
#[path = "water_seep_record_tests.rs"]
mod seep_record_tests;

/// WATER-FILM (independent tests): the dense reference exchange and the per-column rules
/// exchange apply the same film retention — films just under, at and just over the rock
/// and soil depths, on bedrock, rock and soil floors — to rounding.
#[cfg(test)]
mod film_tests {
    use super::{exchange, exchange_dense};
    use crate::{Command, Config, Material, World};

    /// Rock 1/16, soil 1/8: films around both depths are a few 1/128 steps apart.
    fn cfg(height: u32) -> Config {
        Config {
            width: 24,
            depth: 2,
            height,
            voxel_m: 1.0,
            seed: 7,
            free_flow_deadband: 1.0 / (1u64 << 20) as f64,
            free_transfer_cap: 0.0,
            film_retention_rock_m: 0.0625,
            film_retention_soil_m: 0.125,
            water_sleep: crate::WaterSleep {
                enabled: false,
                ..crate::WaterSleep::default()
            },
            // The local exchange alone (the dense and per-column exchanges' film retention): it still moves every face the
            // virtual pipes do not own (caves), and these pin its rule face by face (PIPES).
            pipes: crate::Pipes { enabled: false, ..crate::Pipes::default() },
            ..Config::default()
        }
    }

    /// Floors at `base + (x % 3)` (bedrock when that is row 0), soil on even columns and
    /// rock on odd ones; films from 1/128 under rock's depth to 1/128 over soil's, and a
    /// deep column every 8 that feeds the films beside it.
    fn films(height: u32, base: u32) -> World {
        let mut w = World::empty(cfg(height));
        let step = 1.0 / 128.0;
        let amounts: [f64; 8] = [
            0.0625 - step,
            0.0625,
            0.0625 + step,
            0.125 - step,
            0.125,
            0.125 + step,
            0.0,
            2.5,
        ];
        for z in 0..2u32 {
            for x in 0..24i64 {
                let floor = base + (x % 3) as u32;
                for y in 1..=floor {
                    let m = if y == floor && x % 2 == 0 {
                        Material::Soil
                    } else {
                        Material::Rock
                    };
                    w.apply(Command::SetMaterial {
                        x,
                        y,
                        z,
                        material: m,
                    });
                }
                let mut left = amounts[(x as usize + 3 * z as usize) % 8];
                let mut y = floor + 1;
                while left > 0.0 {
                    let got = w.apply(Command::AddWater {
                        x,
                        y,
                        z,
                        volume_m3: left.min(1.0),
                    });
                    left -= got;
                    y += 1;
                }
            }
        }
        w
    }

    /// The two exchanges stay within 1e-9 of each other for 150 substeps (the precedent's
    /// rounding bound, `the_rules_exchange_follows_the_dense_path_within_rounding`), in a
    /// one-word world and in one 136 rows tall with the floors at rows 126–128, so films and
    /// their floors straddle the word boundary; and the films really traded (the comparison
    /// is not between two still worlds).
    #[test]
    fn the_dense_and_rules_exchanges_retain_films_alike() {
        for (height, base) in [(8u32, 0u32), (136, 126)] {
            let mut rules = films(height, base);
            let mut reference = rules.clone();
            let start = rules.free.clone();
            for step in 0..150 {
                exchange(&mut rules, 1);
                exchange_dense(&mut reference);
                let worst = rules
                    .free
                    .iter()
                    .zip(reference.free.iter())
                    .map(|(a, b)| (a - b).abs())
                    .fold(0.0, f64::max);
                assert!(
                    worst <= 1e-9,
                    "height {height} step {step}: the paths differ by {worst}"
                );
            }
            let moved = rules
                .free
                .iter()
                .zip(start.iter())
                .filter(|(a, b)| a != b)
                .count();
            assert!(moved > 20, "height {height}: only {moved} cells changed");
        }
    }
}

#[cfg(test)]
#[path = "pipes_testpass_tests.rs"]
mod pipes_testpass_tests;

#[cfg(test)]
#[path = "lake_sleep_testpass_tests.rs"]
mod lake_sleep_testpass_tests;

#[cfg(test)]
#[path = "water_columns_indep_tests.rs"]
mod water_columns_indep_tests;

#[cfg(test)]
#[path = "water_journal_flood_tick_indep_tests.rs"]
mod water_journal_flood_tick_indep_tests;

#[cfg(test)]
#[path = "water_active_indep_tests.rs"]
mod water_active_indep_tests;
#[cfg(test)]
#[path = "water_unread_indep_tests.rs"]
mod water_unread_indep_tests;

/// Retained allocation capacities; observation only.
impl crate::memory::HeapBytes for PipeFlow {
    fn heap_bytes(&self, r: &mut crate::memory::Report, p: &str) {
        use crate::memory::child;
        let v = match self {
            Self::Cpu(v) => v,
            Self::Device(lazy) => {
                let Some(v) = std::sync::LazyLock::get(lazy) else { return };
                v
            }
        };
        r.vec(&child(p, "x"), &v.x);
        r.vec(&child(p, "z"), &v.z);
    }
}

/// Retained allocation capacities; observation only.
impl crate::memory::HeapBytes for SeepSites {
    fn heap_bytes(&self, r: &mut crate::memory::Report, p: &str) {
        use crate::memory::child;
        r.vec(&child(p, "cells"), &self.cells);
    }
}

impl crate::memory::HeapBytes for ExchangeScratch {
    /// The driver's dense buffers each as its own row (with its address range for a
    /// resident reading); proposal lists and the pipes' column buffers as `other`.
    fn heap_bytes(&self, r: &mut crate::memory::Report, p: &str) {
        use crate::memory::child;
        let mut spans = Vec::new();
        if let Some(s) = &self.serial {
            spans.extend(s.scratch_spans());
        }
        #[cfg(feature = "parallel")]
        if let Some(s) = &self.parallel {
            spans.extend(s.scratch_spans());
        }
        let mut named = 0;
        for (name, start, bytes) in spans {
            if bytes > 0 {
                r.record(&child(p, name), bytes, bytes);
                r.span_at(&child(p, name), start, bytes);
                named += bytes;
            }
        }
        let other = self.bytes().saturating_sub(named);
        r.record(&child(p, "other"), other, other);
    }
}
impl crate::memory::HeapBytes for SleepCache {
    fn heap_bytes(&self, r: &mut crate::memory::Report, p: &str) {
        for (field, capacity, used) in self.state.heap_usage() {
            r.record(&crate::memory::child(p, field), capacity, used);
        }
    }
}

/// **The sky passes by column bands** (WATER-COLUMNS): the rain's credit and the
/// evaporation's draw split into [`SKY_BAND`]s across a pool give the water, the wet set,
/// the sleeping columns' anchors and the ledger the one loop over every column gave, bit for
/// bit, at every thread count. The oracles below are those loops as they stood.
#[cfg(test)]
mod sky_band_tests {
    use super::*;
    use crate::{Command, Config, Preset};

    /// The water's bits, the wet set's members and count, and the ledger's bits.
    fn same(a: &World, b: &World, what: &str) {
        let bits = |w: &World| w.free.iter().map(|v| v.to_bits()).collect::<Vec<u64>>();
        assert!(bits(a) == bits(b), "{what}: the free water differs");
        assert_eq!(a.wet.members(), b.wet.members(), "{what}: the wet set differs");
        assert_eq!(a.wet.len(), b.wet.len(), "{what}: the wet set's count differs");
        assert_eq!(format!("{:?}", a.ledger), format!("{:?}", b.ledger), "{what}: the ledger differs");
        assert_eq!(a.atmosphere_m3.to_bits(), b.atmosphere_m3.to_bits(), "{what}: the atmosphere differs");
        assert!(a == b, "{what}: the worlds differ");
    }

    /// The wet set holds exactly the cells with water.
    fn wet_set_true(w: &World, what: &str) {
        let wet: Vec<usize> = (0..w.free.len()).filter(|&i| w.free[i] > 0.0).collect();
        assert_eq!(w.wet.members(), wet, "{what}: the wet set is not the wet cells");
        assert_eq!(w.wet.len(), wet.len(), "{what}: the wet set's count is off");
    }

    /// The one loop the banded credit replaced.
    fn credit_one_loop(w: &mut World, vol: f64) -> f64 {
        let mut taken = 0.0;
        for i in sky_cells(w) {
            taken += add_free(w, i, vol);
        }
        taken
    }

    /// The one loop the banded evaporation replaced, booked as [`evaporate`] books it.
    fn evaporate_one_loop(w: &mut World) {
        let air = if w.config.closed_water_budget {
            crate::weather::evaporation_scale(&w.config.climate, w.rh(), w.weather.temp_c)
        } else {
            1.0
        };
        // A near sun dries harder under either budget (SEASONS-YEAR, `World::life_heat`: 1 at
        // a heat effect of 0).
        let scale = air * w.life_heat();
        let per_column = w.config.evaporation_m_per_s * DT * w.config.cell_area() * scale;
        if per_column <= 0.0 {
            return;
        }
        let top = sky_tops(w);
        let mut debited = 0.0;
        let sleeping = w.config.water_sleep.enabled && w.water_sleep.state.any_asleep();
        let mut drawn: Vec<(f64, bool)> = if sleeping { vec![(0.0, false); top.len()] } else { Vec::new() };
        for col in 0..top.len() {
            if let Some(i) = open_water_at(w, col, top[col]) {
                let before = w.free[i];
                debited += take_free(w, i, per_column);
                if sleeping {
                    drawn[col] = (before - w.free[i], w.free[i] > 0.0);
                }
            }
        }
        if sleeping {
            uniform_draw(w, &drawn);
        }
        w.ledger.evaporation_out += debited;
        release(w, debited);
    }

    /// The shipped `small` ring (3,072 columns: two bands, the second short) after a
    /// downpour has wet it and its lakes have gone to sleep.
    fn wet_small_ring() -> World {
        let preset = Preset::find("small").expect("small is a shipped preset");
        let mut w = World::new(Config { seed: 1, ..preset.config() });
        let mut sleep = w.config.water_sleep;
        sleep.enabled = true;
        w.set_water_sleep(sleep);
        assert!(w.force_rain(crate::weather::RainMode::Downpour) || w.weather.mode != crate::weather::RainMode::Clear);
        for _ in 0..60 {
            w.step_with(4);
        }
        let plane = w.config.width as usize * w.config.depth as usize;
        assert!(plane > SKY_BAND && pooled(plane, 2), "the ring must span bands and the pool");
        assert!(w.water_sleep.state.any_asleep(), "nothing slept: the sleeping draw went unexercised");
        w
    }

    #[test]
    fn the_banded_rain_credit_equals_the_one_loop_at_every_thread_count() {
        let w = wet_small_ring();
        let full_cells = w.free.iter().filter(|&&v| v >= 1.0).count();
        assert!(full_cells > 0, "no brim-full cell: the sky cell above one went unexercised");
        // A share small enough to land everywhere, and one big enough that cells refuse.
        for vol in [1e-4 * voxel(&w), 0.7 * voxel(&w)] {
            let mut oracle = w.clone();
            let want = credit_one_loop(&mut oracle, vol);
            for threads in [1, 2, 8] {
                let mut got = w.clone();
                let targets = sky_cell_bands(&mut got, threads);
                let flat: Vec<usize> = targets.iter().flatten().copied().collect();
                assert_eq!(flat, sky_cells(&mut w.clone()), "the bands' targets are the sky cells in order");
                let taken = credit_sky(&mut got, &targets, vol, threads);
                assert_eq!(taken.to_bits(), want.to_bits(), "{threads} threads: the credit's sum");
                same(&got, &oracle, &format!("credit {vol} on {threads} threads"));
                wet_set_true(&got, "after the credit");
            }
        }
    }

    /// The sleeping columns' anchors, if any column sleeps.
    fn anchors(w: &World) -> Option<Vec<u64>> {
        let p = sleep_params(&w.config);
        w.water_sleep.state.fall_view(&p).map(|v| v.anchor.iter().map(|a| a.to_bits()).collect())
    }

    #[test]
    fn the_banded_evaporation_equals_the_one_loop_at_every_thread_count() {
        let w = wet_small_ring();
        let scale = crate::weather::evaporation_scale(&w.config.climate, w.rh(), w.weather.temp_c);
        assert!(scale > 0.0, "saturated air: nothing would evaporate");
        // A draw of a thousandth of a cell, which a sleeping lake's surface gives whole (its
        // anchor moves), and one of 0.3 cells, which empties the thinnest films (wet cells
        // leave the set).
        let (mut discounted, mut dried) = (false, false);
        for cells in [1e-3, 0.3] {
            let mut w = w.clone();
            w.config.evaporation_m_per_s = cells * voxel(&w) / (DT * w.config.cell_area() * scale);
            let mut oracle = w.clone();
            evaporate_one_loop(&mut oracle);
            assert!(oracle.ledger.evaporation_out > w.ledger.evaporation_out, "nothing evaporated");
            discounted |= anchors(&oracle) != anchors(&w);
            dried |= oracle.wet.len() < w.wet.len();
            for threads in [1, 2, 8] {
                let mut got = w.clone();
                evaporate_with(&mut got, threads);
                let what = format!("evaporation of {cells} cells on {threads} threads");
                same(&got, &oracle, &what);
                assert!(anchors(&got) == anchors(&oracle), "{what}: the sleeping anchors differ");
                wet_set_true(&got, &what);
            }
        }
        assert!(discounted, "no sleeping anchor moved: the uniform draw went unexercised");
        assert!(dried, "no film dried: the set's removal went unexercised");
    }

    /// A whole tick of rain under the closed budget (the reservation, the rounds, the
    /// refund) through [`rain_with`], then the evaporation: the same world on 1, 2 and 8
    /// threads, tick after tick.
    #[test]
    fn rain_and_evaporation_ticks_are_the_same_on_every_thread_count() {
        let w = wet_small_ring();
        assert!(w.config.closed_water_budget);
        let mut worlds: Vec<World> = (0..3).map(|_| w.clone()).collect();
        for tick in 0..5 {
            for (w, threads) in worlds.iter_mut().zip([1, 2, 8]) {
                rain_with(w, threads);
                evaporate_with(w, threads);
            }
            same(&worlds[1], &worlds[0], &format!("tick {tick}, 2 threads"));
            same(&worlds[2], &worlds[0], &format!("tick {tick}, 8 threads"));
        }
        assert!(worlds[0].ledger.rain_in > w.ledger.rain_in, "no rain fell");
    }

    /// Two mask words a column (rows past 127), roofs, a packed column and brim-full top
    /// rows, on a plane of three bands under the open budget's prescribed rain.
    #[test]
    fn tall_banded_columns_equal_the_one_loop() {
        let (width, depth, height) = (96u32, 48u32, 140u32);
        let mut w = World::empty(Config {
            width,
            depth,
            height,
            voxel_m: 1.0,
            rain_m_per_s: 0.05,
            evaporation_m_per_s: 0.01,
            seed: 9,
            ..Config::default()
        });
        assert!(!w.config.closed_water_budget);
        let plane = (width * depth) as usize;
        assert!(plane > 2 * SKY_BAND, "three bands");
        let mut cmds = Vec::new();
        for k in 0..400u32 {
            let col = ((k + 1).wrapping_mul(2_654_435_761) >> 7) as usize % plane;
            let (x, z) = ((col % width as usize) as i64, (col / width as usize) as u32);
            let y = (k * 37) % height;
            match k % 5 {
                0 => cmds.push(Command::AddWater { x, y, z, volume_m3: 0.4 }),
                1 => cmds.push(Command::AddWater { x, y: height - 1, z, volume_m3: 1.0 }),
                2 => {
                    cmds.push(Command::SetMaterial { x, y: y.max(1), z, material: Material::Rock });
                    cmds.push(Command::AddWater { x, y: y.max(1) - 1, z, volume_m3: 0.6 });
                }
                3 => cmds.push(Command::AddWater { x, y: 128.min(height - 1), z, volume_m3: 1.0 }),
                _ => cmds.push(Command::AddWater { x, y: 127, z, volume_m3: 0.05 }),
            }
        }
        for c in cmds {
            w.apply(c);
        }
        let mut oracle = w.clone();
        let want = credit_one_loop(&mut oracle, w.config.rain_m_per_s * DT * w.config.cell_area());
        oracle.ledger.rain_in += want;
        evaporate_one_loop(&mut oracle);
        for threads in [1, 2, 8] {
            let mut got = w.clone();
            prescribed_rain(&mut got, threads);
            evaporate_with(&mut got, threads);
            same(&got, &oracle, &format!("tall world on {threads} threads"));
            wet_set_true(&got, "tall world");
        }
    }
}

#[cfg(test)]
#[path = "lake_seepage_indep_tests.rs"]
mod lake_seepage_indep_tests;

#[cfg(test)]
#[path = "lake_drawdown_tests.rs"]
mod lake_drawdown_tests;

#[cfg(test)]
#[path = "dry_soil_tests.rs"]
mod dry_soil_tests;

#[cfg(test)]
#[path = "dry_soil_indep_tests.rs"]
mod dry_soil_indep_tests;

#[cfg(test)]
#[path = "dry_air_tests.rs"]
mod dry_air_tests;

#[cfg(test)]
#[path = "dry_air_indep_tests.rs"]
mod dry_air_indep_tests;

#[cfg(test)]
#[path = "wet_break_tests.rs"]
mod wet_break_tests;

#[cfg(test)]
#[path = "wet_break_hold_indep_tests.rs"]
mod wet_break_hold_indep_tests;

#[cfg(test)]
#[path = "lake_drawdown_indep_tests.rs"]
mod lake_drawdown_indep_tests;

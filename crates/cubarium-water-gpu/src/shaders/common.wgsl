// GPU-WATER-D: what every water kernel shares. The host concatenates this file with
// surface.wgsl, fall.wgsl, pipes.wgsl, local.wgsl and readback.wgsl into one module
// (`src/lib.rs`).
//
// **Fixed point.** A cell's free water is a u32 count of units, `ONE = 2^30` units to the
// full cell (resolution 9.3e-10 of a cell, 1,000x under the rules' smallest threshold, 1e-6).
// Every transfer is an integer debited and credited identically, so the total is conserved
// exactly. Volumes that can exceed a cell (a pipe face's step, a column's stack) are 64-bit,
// kept as `W64` u32 halves (int64.wgsl; no native u64 anywhere): a face can move up to its
// whole stack over the sill in one step, which at 2^30 a cell overflows u32 past 4 cells. Heads are built **relative**: an exact integer difference of
// (row, fill) pairs, then f32 — never an absolute f32 height (the PA failure, scoping §3).
// The local rule's heads are exact 64-bit `W64`s, `row * ONE + fill`.
//
// Layout: a cell is `y * plane + col`, a column `z * width + x` (the world's index order).
// Per-column row masks are `words` u32s each (32 rows a word), column-major: `col * words + y / 32`.
//
// Buffers are packed so a pipeline binds at most 12 storage buffers (11 here, the args buffer
// in group 1 for the two kernels that write it): see the binding comments for each region.

struct Params {
    plane: u32,
    width: u32,
    depth: u32,
    height: u32,
    wrap_z: u32,
    words: u32,
    // Dense workgroups over columns: ceil(plane / 64).
    groups: u32,
    // Capacity of the delta list, entries.
    cap: u32,
    // The pipes' hydraulic substep, s (`water_dt / water_substeps`).
    dt: f32,
    voxel_m: f32,
    cfl: f32,
    theta: f32,
    manning_rock: f32,
    manning_soil: f32,
    // Retention depth, cells, by floor: rock (and bedrock and the world floor), soil.
    retain_rock: f32,
    retain_soil: f32,
    retain_units_rock: u32,
    retain_units_soil: u32,
    froude_max: f32,
    damping: f32,
    damping_depth: f32,
    deadband: f32,
    hold: f32,
    q_stop: f32,
    max_steps: u32,
    // Pipe steps recorded per substep (<= max_steps); a plan wanting more counts an overflow.
    recorded: u32,
    // ---- the local rule (`cubarium_rules::water`)
    // `Params::min_spread`, units (rounded up: a giver at or over it spreads).
    min_spread_units: u32,
    // `Params::transfer_cap`, cells per face per substep; 0 is uncapped.
    transfer_cap: f32,
    // Slots for confined cells' driving heads, and for the cells a substep's proposals touch.
    ccap: u32,
    tcap: u32,
    // ---- `io` regions (u32 offsets) and their capacities
    io_unplaced: u32,  // (col, lo, hi) x ucap
    ucap: u32,
    io_writes: u32,    // (cell, units) x n_writes, this tick
    n_writes: u32,
    io_infil_off: u32, // per column: first entry; plane + 1 words
    io_infil: u32,     // per entry: row, flux units a substep
    n_infil: u32,
    io_spring: u32,    // per substep: n_sources x (x, y, z, want lo, want hi, placed lo, placed hi, 0)
    n_sources: u32,
    pool_cap: u32,     // `Pipes::spring_pool_columns`
    // ---- this tick's sky
    rain_lo: u32,      // the closed budget's reserved rain, units (u64)
    rain_hi: u32,
    rain_open: u32,    // the open budget's rain, units a sky cell
    evap: u32,         // evaporation, units a sky-open surface
    substeps: u32,
    io_room: u32,      // per entry: room units this tick
    io_got: u32,       // per entry: got units this tick
    io_q_dirty: u32, // per column: remaining checkpoints to update; zero offset disables
}

const ONE: u32 = 1073741824u;
const INV_ONE: f32 = 9.313225746154785e-10;
const GRAVITY: f32 = 9.80665;
const NONE: u32 = 0xffffffffu;
const WG: u32 = 64u;
// `cubarium_rules::water::FLOW_PER_SUBSTEP`.
const FLOW: f32 = 0.5;
// Proposals into one cell are summed in units of 2^-26 of a cell (each rounded up), so the
// sum holds 64 cells' worth before it wraps (it never comes near: every proposal is at most
// the cell's room).
const P_SHIFT: u32 = 4u;

// Slots of `glob`.
const G_DEEPEST: u32 = 0u;     // f32 bits: the deepest active column's depth, cells (first scan)
const G_SPEED: u32 = 1u;       // f32 bits: the fastest face of this call, |u| + sqrt(g h)
const G_STEPS: u32 = 2u;       // this substep's pipe steps
const G_SUB: u32 = 3u;         // f32 bits: this substep's pipe step, s
const G_DELTAS: u32 = 4u;      // entries in the delta list this tick
const G_UNPLACED_LO: u32 = 5u; // units the unplaced list had no room for (u64)
const G_UNPLACED_HI: u32 = 6u;
const G_STEPS_TOTAL: u32 = 7u; // pipe steps this tick
const G_OVERFLOW: u32 = 8u;    // substeps whose plan wanted more steps than were recorded
const G_UNPL_N: u32 = 9u;      // entries in the unplaced list
const G_SUBIDX: u32 = 10u;     // the spring's substep counter
const G_SHORT_LO: u32 = 11u;   // units a take could not find (never expected; a conservation break)
const G_SHORT_HI: u32 = 12u;
const G_RAIN_N: u32 = 13u;     // sky cells rain lands on
const G_RAIN_LEFT_LO: u32 = 14u;
const G_RAIN_LEFT_HI: u32 = 15u;
const G_RAIN_GOT_LO: u32 = 16u; // credited rain, units (u64)
const G_RAIN_GOT_HI: u32 = 17u;
const G_RAIN_TAKEN_LO: u32 = 18u; // this round's
const G_RAIN_TAKEN_HI: u32 = 19u;
const G_RAIN_SHARE: u32 = 20u;  // this round's share a sky cell, units
const G_RAIN_ROUND: u32 = 21u;
const G_EVAP_LO: u32 = 22u;     // evaporated, units (u64)
const G_EVAP_HI: u32 = 23u;
const G_INFIL_LO: u32 = 24u;    // infiltrated, units (u64)
const G_INFIL_HI: u32 = 25u;
const G_CCOUNT: u32 = 26u;      // confined slots asked for this substep
const G_TCOUNT: u32 = 27u;      // touched slots asked for this substep
const G_COVER: u32 = 28u;       // substeps whose confined cells outgrew their slots
const G_TOVER: u32 = 29u;       // substeps whose touched cells outgrew their slots
const G_PWRAP: u32 = 30u;       // proposal sums that wrapped (never expected)
const G_LR_MOVED_LO: u32 = 31u; // the local rule's moved units this tick (diagnostic)
const G_LR_MOVED_HI: u32 = 32u;
const G_LR_EDGES: u32 = 33u;    // the local rule's proposals this tick (diagnostic)
const G_CMAX: u32 = 34u;        // most confined slots a substep wanted
const G_TMAX: u32 = 35u;        // most touched slots a substep wanted
// The audit (`Options::audit`, readback.wgsl): the device's water now and at the last book, u64.
const G_AUDIT_T_LO: u32 = 36u;
const G_AUDIT_T_HI: u32 = 37u;
const G_AUDIT_PREV_LO: u32 = 38u;
const G_AUDIT_PREV_HI: u32 = 39u;
const G_AUDIT_START_LO: u32 = 40u; // at the tick's start
const G_AUDIT_START_HI: u32 = 41u;
const G_AUDIT_PHASES: u32 = 42u;   // 8 phases' changes, u64 each (wrapping: read as i64), to 57
const G_SLOTS: u32 = 64u;

@group(0) @binding(0) var<uniform> P: Params;
@group(0) @binding(1) var<storage, read_write> free: array<u32>;
@group(0) @binding(2) var<storage, read_write> wet: array<u32>;
// The static geometry: solid rows at 0, soil rows at `plane * words`.
@group(0) @binding(3) var<storage, read> geo: array<u32>;
// Per column: the sky-open run's floor row (bits 0..16; `height`: none) and its floor's
// material (bit 16: 1 soil, 0 rock / bedrock / the world floor).
@group(0) @binding(4) var<storage, read> colinfo: array<u32>;
// The faces' discharge per metre of face, m^2/s: x to the +x neighbour, y to the +z one.
@group(0) @binding(5) var<storage, read_write> q: array<vec2<f32>>;
// Per column: this pipe step's unlimited discharges (x, y), its limiter (z), and the rain's
// sky cell row (w, bits; NONE: none).
@group(0) @binding(6) var<storage, read_write> cf: array<vec4<f32>>;
// Per column, 12 words: the scan (surface row | on << 16, the surface cell's fill), the
// confined slot base, the touched slot base, and the column's outflow volume over its four
// faces this step as u64 (lo, hi) pairs, {0: +x, 1: +z, 2: -x, 3: -z}, written by the
// upstream column only.
@group(0) @binding(7) var<storage, read_write> colu: array<u32>;
// Per-column row masks: rows this tick's kernels wrote (the readback's delta source) at 0, the
// local rule's full rows at `plane * words`, its confined rows at `2 * plane * words`.
@group(0) @binding(8) var<storage, read_write> masks: array<u32>;
@group(0) @binding(9) var<storage, read_write> glob: array<atomic<u32>, 64>;
// The delta list (cell, fill) at 0 (`cap` entries), then the regions `P.io_*` name.
@group(0) @binding(10) var<storage, read_write> io: array<u32>;
// The local rule's atomics: the touched rows (per-column masks) at 0, then the touched slots'
// (proposed, net) pairs from `plane * words`, then the two driving-head buffers (u64 as lo,
// hi) of `ccap` slots each.
@group(0) @binding(11) var<storage, read_write> acc: array<atomic<u32>>;

// --------------------------------------------------------------- geometry

fn east(c: u32) -> u32 {
    let x = c % P.width;
    if x + 1u == P.width {
        return c + 1u - P.width;
    }
    return c + 1u;
}

fn west(c: u32) -> u32 {
    let x = c % P.width;
    if x == 0u {
        return c + P.width - 1u;
    }
    return c - 1u;
}

fn north(c: u32) -> u32 {
    if c + P.width < P.plane {
        return c + P.width;
    }
    if P.wrap_z != 0u {
        return c + P.width - P.plane;
    }
    return NONE;
}

fn south(c: u32) -> u32 {
    if c >= P.width {
        return c - P.width;
    }
    if P.wrap_z != 0u {
        return c + P.plane - P.width;
    }
    return NONE;
}

// The exchange's face order (`cubarium_rules::wrap::Wrap::neighbours4`): -x, +x, -z, +z.
fn neighbour(c: u32, k: u32) -> u32 {
    switch k {
        case 0u: { return west(c); }
        case 1u: { return east(c); }
        case 2u: { return south(c); }
        default: { return north(c); }
    }
}

fn mw() -> u32 {
    return P.plane * P.words;
}

fn sky_of(c: u32) -> u32 {
    return colinfo[c] & 0xffffu;
}

fn mat_of(c: u32) -> u32 {
    return (colinfo[c] >> 16u) & 1u;
}

fn is_solid(c: u32, y: u32) -> bool {
    return ((geo[c * P.words + y / 32u] >> (y % 32u)) & 1u) != 0u;
}

fn is_soil(c: u32, y: u32) -> bool {
    return ((geo[mw() + c * P.words + y / 32u] >> (y % 32u)) & 1u) != 0u;
}

fn has_wet(c: u32, y: u32) -> bool {
    return ((wet[c * P.words + y / 32u] >> (y % 32u)) & 1u) != 0u;
}

// Write cell (c, y) from `was` to `now`, keeping the wet mask and the changed rows.
fn put(c: u32, y: u32, was: u32, now: u32) {
    free[y * P.plane + c] = now;
    let wi = c * P.words + y / 32u;
    let bit = 1u << (y % 32u);
    if (was > 0u) != (now > 0u) {
        if now > 0u {
            wet[wi] = wet[wi] | bit;
        } else {
            wet[wi] = wet[wi] & ~bit;
        }
    }
    masks[wi] = masks[wi] | bit;
}

// The highest wet row at or above `lo` (NONE: none).
fn top_wet_from(c: u32, lo: u32) -> u32 {
    var k = P.words;
    loop {
        if k == 0u {
            break;
        }
        k = k - 1u;
        var m = wet[c * P.words + k];
        let base = k * 32u;
        if lo >= base + 32u {
            break;
        }
        if lo > base {
            m = m & (0xffffffffu << (lo - base));
        }
        if m != 0u {
            return base + firstLeadingBit(m);
        }
    }
    return NONE;
}

// --------------------------------------------------------------- the per-column scratch

fn stk_get(c: u32) -> vec2<u32> {
    return vec2<u32>(colu[c * 12u], colu[c * 12u + 1u]);
}

fn stk_set(c: u32, v: vec2<u32>) {
    colu[c * 12u] = v.x;
    colu[c * 12u + 1u] = v.y;
}

fn outv_get(c: u32, k: u32) -> W64 {
    let o = c * 12u + 4u + 2u * k;
    return W64(colu[o], colu[o + 1u]);
}

fn outv_set(c: u32, k: u32, v: W64) {
    let o = c * 12u + 4u + 2u * k;
    colu[o] = v.x;
    colu[o + 1u] = v.y;
}

fn nq_get(c: u32) -> vec2<f32> {
    return cf[c].xy;
}

fn nq_set(c: u32, v: vec2<f32>) {
    let f = cf[c];
    cf[c] = vec4<f32>(v.x, v.y, f.z, f.w);
}

fn lam_get(c: u32) -> f32 {
    return cf[c].z;
}

fn lam_set(c: u32, l: f32) {
    let f = cf[c];
    cf[c] = vec4<f32>(f.x, f.y, l, f.w);
}

fn sky_row_get(c: u32) -> u32 {
    return bitcast<u32>(cf[c].w);
}

fn sky_row_set(c: u32, r: u32) {
    let f = cf[c];
    cf[c] = vec4<f32>(f.x, f.y, f.z, bitcast<f32>(r));
}

// --------------------------------------------------------------- 64-bit counters

// A 64-bit counter kept as two u32 atomics of `glob`, added to with the low half's carry (the
// total is exact once every add has landed; a read between the two halves' adds can tear).
fn glob_add64(lo: u32, hi: u32, v: W64) {
    if is_zero64(v) {
        return;
    }
    let vlo = v.x;
    let vhi = v.y;
    let old = atomicAdd(&glob[lo], vlo);
    var carry = 0u;
    if old + vlo < old {
        carry = 1u;
    }
    if vhi + carry > 0u {
        atomicAdd(&glob[hi], vhi + carry);
    }
}

fn glob_load64(lo: u32, hi: u32) -> W64 {
    return W64(atomicLoad(&glob[lo]), atomicLoad(&glob[hi]));
}

fn glob_store64(lo: u32, hi: u32, v: W64) {
    atomicStore(&glob[lo], v.x);
    atomicStore(&glob[hi], v.y);
}

// A non-negative f32 volume, cells, as units (floored: never more than was asked; the whole
// cells saturate at 2^32 - 1 as the f32 -> u32 conversion does).
fn units_of(v: f32) -> W64 {
    if !(v > 0.0) {
        return ZERO64;
    }
    let whole = floor(v);
    let fr = v - whole;
    return add64_u32(rows64(u32(whole)), u32(fr * 1073741824.0));
}

// What a column full to the ceiling could not take: onto the unplaced list (the CPU spills it
// from the column's top cell), or into the overflow total when the list is full.
fn unplace(c: u32, v: W64) {
    if is_zero64(v) {
        return;
    }
    let j = atomicAdd(&glob[G_UNPL_N], 1u);
    if j < P.ucap {
        let o = P.io_unplaced + 3u * j;
        io[o] = c;
        io[o + 1u] = v.x;
        io[o + 2u] = v.y;
    } else {
        glob_add64(G_UNPLACED_LO, G_UNPLACED_HI, v);
    }
}

@compute @workgroup_size(1)
fn tick_begin() {
    for (var k = 4u; k < G_SLOTS; k = k + 1u) {
        // The pipes' carried speed (1) and the step plan (0, 2, 3) are not per-tick totals.
        atomicStore(&glob[k], 0u);
    }
    atomicStore(&glob[G_RAIN_LEFT_LO], P.rain_lo);
    atomicStore(&glob[G_RAIN_LEFT_HI], P.rain_hi);
}

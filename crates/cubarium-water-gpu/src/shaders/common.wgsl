// GPU-WATER-SPIKE: what every water kernel shares. The host concatenates this file with
// fall.wgsl, pipes.wgsl and readback.wgsl into one module (`src/lib.rs`).
//
// **Fixed point.** A cell's free water is a u32 count of units, `ONE = 2^30` units to the
// full cell (resolution 9.3e-10 of a cell, 1,000x under the rules' smallest threshold, 1e-6).
// Every transfer is an integer debited and credited identically, so the total is conserved
// exactly. Volumes that can exceed a cell (a pipe face's step, a column's stack) are u64:
// a face can move up to its whole stack over the sill in one step, which at 2^30 a cell
// overflows u32 past 4 cells. Heads are built **relative**: an exact integer difference of
// (row, fill) pairs, then f32 — never an absolute f32 height (the PA failure, scoping §3).
//
// Layout: a cell is `y * plane + col`, a column `z * width + x` (the world's index order).
// Per-column row masks are `words` u32s each (32 rows a word), column-major: `col * words + y / 32`.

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
    // 1: faces, limit and apply run over the gathered column list, not every column.
    list_mode: u32,
    _pad: u32,
}

const ONE: u32 = 1073741824u;
const INV_ONE: f32 = 9.313225746154785e-10;
const GRAVITY: f32 = 9.80665;
const NONE: u32 = 0xffffffffu;
const WG: u32 = 64u;

// Slots of `glob`.
const G_DEEPEST: u32 = 0u;     // f32 bits: the deepest active column's depth, cells (first scan)
const G_SPEED: u32 = 1u;       // f32 bits: the fastest face of this call, |u| + sqrt(g h)
const G_STEPS: u32 = 2u;       // this substep's pipe steps
const G_SUB: u32 = 3u;         // f32 bits: this substep's pipe step, s
const G_DELTAS: u32 = 4u;      // entries in the delta list this tick
const G_UNPLACED_LO: u32 = 5u; // units a column full to the ceiling could not take (u64)
const G_UNPLACED_HI: u32 = 6u;
const G_STEPS_TOTAL: u32 = 7u; // pipe steps this tick
const G_OVERFLOW: u32 = 8u;    // substeps whose plan wanted more steps than were recorded
const G_LIST_LEN: u32 = 9u;    // columns gathered this step
const G_CURSOR: u32 = 10u;     // list mode: the step the next `args` writes the arguments of
const G_SHORT_LO: u32 = 11u;   // units a take could not find (never expected; a conservation break)
const G_SHORT_HI: u32 = 12u;
const G_LISTED: u32 = 13u;     // listed column-steps this tick
const G_SLOTS: u32 = 16u;

@group(0) @binding(0) var<uniform> P: Params;
@group(0) @binding(1) var<storage, read_write> free: array<u32>;
@group(0) @binding(2) var<storage, read_write> wet: array<u32>;
@group(0) @binding(3) var<storage, read> solid: array<u32>;
// Per column: the sky-open run's floor row (bits 0..16; `height`: none) and its floor's
// material (bit 16: 1 soil, 0 rock / bedrock / the world floor).
@group(0) @binding(4) var<storage, read> colinfo: array<u32>;
// The faces' discharge per metre of face, m^2/s: x to the +x neighbour, y to the +z one.
@group(0) @binding(5) var<storage, read_write> q: array<vec2<f32>>;
// This step's unlimited discharges (the faces pass).
@group(0) @binding(6) var<storage, read_write> nq: array<vec2<f32>>;
// The scan: x = surface row | on << 16, y = the surface cell's fill, units.
@group(0) @binding(7) var<storage, read_write> stk: array<vec2<u32>>;
@group(0) @binding(8) var<storage, read_write> lam: array<f32>;
// Each column's outflow volume over its four faces this step, units as (lo, hi):
// index col * 4 + {0: +x, 1: +z, 2: -x, 3: -z}. Written by the upstream column only.
@group(0) @binding(9) var<storage, read_write> outv: array<vec2<u32>>;
// Rows whose fill this tick's kernels wrote, per column (the readback's delta source).
@group(0) @binding(10) var<storage, read_write> changed: array<u32>;
@group(0) @binding(11) var<storage, read_write> glob: array<atomic<u32>, 16>;
// The delta list: (cell index, fill units).
@group(0) @binding(12) var<storage, read_write> deltas: array<vec2<u32>>;
@group(0) @binding(13) var<storage, read_write> list: array<u32>;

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

fn sky_of(c: u32) -> u32 {
    return colinfo[c] & 0xffffu;
}

fn mat_of(c: u32) -> u32 {
    return (colinfo[c] >> 16u) & 1u;
}

fn is_solid(c: u32, y: u32) -> bool {
    return ((solid[c * P.words + y / 32u] >> (y % 32u)) & 1u) != 0u;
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
    changed[wi] = changed[wi] | bit;
}

// A u64 counter kept as two u32 atomics.
fn add_u64(lo: u32, hi: u32, v: u64) {
    let vlo = u32(v & 0xfffffffflu);
    let vhi = u32(v >> 32u);
    let old = atomicAdd(&glob[lo], vlo);
    var carry = 0u;
    if old + vlo < old {
        carry = 1u;
    }
    if vhi + carry > 0u {
        atomicAdd(&glob[hi], vhi + carry);
    }
}

fn get_u64(v: vec2<u32>) -> u64 {
    return u64(v.x) | (u64(v.y) << 32u);
}

fn set_u64(v: u64) -> vec2<u32> {
    return vec2<u32>(u32(v & 0xfffffffflu), u32(v >> 32u));
}

// A non-negative f32 volume, cells, as units (floored: never more than was asked).
fn units_of(v: f32) -> u64 {
    if !(v > 0.0) {
        return 0lu;
    }
    let whole = floor(v);
    let fr = v - whole;
    return u64(u32(whole)) * u64(ONE) + u64(u32(fr * 1073741824.0));
}

// The column a list-or-dense pass thread works on, or NONE.
fn column_of(i: u32) -> u32 {
    if P.list_mode != 0u {
        if i >= atomicLoad(&glob[G_LIST_LEN]) {
            return NONE;
        }
        return list[i];
    }
    if i >= P.plane {
        return NONE;
    }
    return i;
}

@compute @workgroup_size(1)
fn tick_begin() {
    atomicStore(&glob[G_DELTAS], 0u);
    atomicStore(&glob[G_STEPS_TOTAL], 0u);
    atomicStore(&glob[G_OVERFLOW], 0u);
    atomicStore(&glob[G_UNPLACED_LO], 0u);
    atomicStore(&glob[G_UNPLACED_HI], 0u);
    atomicStore(&glob[G_SHORT_LO], 0u);
    atomicStore(&glob[G_SHORT_HI], 0u);
    atomicStore(&glob[G_LISTED], 0u);
}

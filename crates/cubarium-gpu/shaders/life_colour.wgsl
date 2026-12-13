// RF-LIFE: plant colours from the colour table (`life_feed::LifeFeed::colour_rows`, plan
// §2.5). A row is a `voxel::VoxelStyle` (wood, crown, heart, emission; the alphas are the
// texture role, the face slots and the whole-emitter flag), found through `rowOf`, indexed
// by the cell's `ModelKey` index. `life_rows.wgsl` (prepended) holds the rows and fades.
//
// Entry points:
// - `resolve`: every cell's row at `now`, the tests' and diagnostics' view of what the
//   plant pass draws (checkpoint 4 takes `shownRow` into it);
// - `emissive`: each binned crown or heart cell's emissive glyph bit (`appearance::
//   GLYPH_EMIT_BIT`, the texel's `r`): set while its row, or the row it fades from, emits,
//   so a cell ramping out keeps its emitting texels to fade on (GLOW-EASE's hold);
// - `glow_sources`: each emitting cell's eased emission × its candle curve's gain × the
//   glow gain × its glow weight (claim losers crossfade as their winner grows), into its glow cell
//   (`glow_build.wgsl` spreads it); none from a cell inside solid terrain.

struct ColourParams {
    now: f32,
    fade: f32,
    cells: u32,
    rows: u32,
    keys: u32,
    base: u32,
    slot_cap: u32,
    slots: u32,
    // Glow: the grid, the gain and the grow-in length.
    gw: u32,
    gh: u32,
    gd: u32,
    gain: f32,
    grow: f32,
    _pad0: u32,
    _pad1: u32,
    _pad2: u32,
    // Each candle curve's gain (curve 0 steady; `candle::CLASSES` = 16 curves after it).
    gains: array<vec4<f32>, 5>,
}

@group(0) @binding(0) var<uniform> cp: ColourParams;
// `LifeOut::cells` (`plants::pack_cell` words), `keys` and `prev_keys`.
@group(0) @binding(1) var<storage, read> cells: array<vec4<u32>>;
@group(0) @binding(2) var<storage, read> keys: array<u32>;
@group(0) @binding(3) var<storage, read> prevKeys: array<u32>;
// The instance table, `GpuInstance` as eight vec4 words: `t0` is word 18, `emit` word 23.
@group(0) @binding(4) var<storage, read> instances: array<vec4<u32>>;
@group(0) @binding(5) var<storage, read> rowOf: array<u32>;
@group(0) @binding(6) var<storage, read> rows: array<Row>;
@group(0) @binding(7) var<storage, read_write> outRows: array<Row>;
// Per slot its first cell, the total at [slots]; from `slot_cap + 1` on, each slot's
// captured rows (their start plus one, 0: none).
@group(0) @binding(8) var<storage, read> offsets: array<u32>;
// `LifeOut::bins`' cells (`emissive` rewrites their `w1`).
@group(0) @binding(9) var<storage, read_write> binCells: array<vec4<u32>>;
// `glow_build.wgsl`'s work buffer: per glow cell its sources' light (r, g, b fixed point)
// and a flag, then the light, then the source list, its count and dispatch.
@group(0) @binding(10) var<storage, read_write> glowWork: array<atomic<u32>>;
// RF-GLOW: RF-WORLD's terrain lane and its solid codes (`canopy_build.wgsl`'s `CrownMask`, the
// same buffers): the CPU stamp holds no cell inside solid terrain, so a cell there emits
// nothing. `on == 0`: no lane bound, nothing is solid.
struct GlowMask {
    on: u32,
    w: u32,
    h: u32,
    _pad: u32,
    solid: array<vec4<u32>, 2>,
}
@group(0) @binding(13) var<uniform> glowMask: GlowMask;
@group(0) @binding(14) var<storage, read> glowLane: array<u32>;
// The claim bins' offsets; glowMask.w/h carry the world dimensions even without terrain.
@group(0) @binding(15) var<storage, read> glowBins: array<u32>;
@group(0) @binding(29) var glowOccupancy: texture_2d<u32>;

// `glow_build.wgsl`'s fixed point.
const GLOW_SCALE: f32 = 65536.0;
const SETTLED_TIME: f32 = -1.0e30;
// `appearance::GLYPH_EMIT_BIT` in a bin cell's `w1` (the glyph from bit 3).
const EMIT_BIT: u32 = 32u;
// `claim_voxels` marks exactly one bin entry per voxel.
const WINNER_BIT: u32 = 64u;

fn view() -> RowView {
    return RowView(cp.base, cp.rows, cp.keys, cp.fade);
}

fn index(id: vec3<u32>, groups: vec3<u32>) -> u32 {
    return id.y * groups.x * 64u + id.x;
}

// Slot `slot`'s captured rows' start plus one (0: none).
fn fromOf(slot: u32) -> u32 {
    return offsets[cp.slot_cap + 1u + slot];
}

// Cell `i`'s row at `now`.
fn cellRow(i: u32, now: f32) -> Row {
    let slot = cells[i].y & 0x7FFFFu;
    let t0 = bitcast<f32>(instances[slot * 8u + 4u].z);
    return shownRow(view(), keys[i], prevKeys[i], fromOf(slot), t0, now);
}

// Cells of the last expansion.
fn total() -> u32 {
    return min(offsets[cp.slots], cp.cells);
}

@compute @workgroup_size(64)
fn resolve(@builtin(global_invocation_id) id: vec3<u32>, @builtin(num_workgroups) groups: vec3<u32>) {
    let i = index(id, groups);
    if (i >= total()) {
        return;
    }
    outRows[i] = cellRow(i, cp.now);
}

fn emits(r: Row) -> bool {
    return max(r.emit.x, max(r.emit.y, r.emit.z)) > 0.0;
}

@compute @workgroup_size(64)
fn emissive(@builtin(global_invocation_id) id: vec3<u32>, @builtin(num_workgroups) groups: vec3<u32>) {
    let b = index(id, groups);
    if (b >= total()) {
        return;
    }
    let e = binCells[b];
    let part = e.y & 7u;
    var on = false;
    if (part == 2u || part == 3u) {
        let i = e.z;
        let key = keys[i];
        let prev = prevKeys[i];
        let slot = cells[i].y & 0x7FFFFu;
        on = emits(rowAt(view(), key)) || (prev != key && emits(startRow(view(), prev, fromOf(slot))));
    }
    // The texel's `a` (`life_feed::PLANT_ROLE_BASE` + the row's texture role): what a
    // reader that never sees the colour rows (the sun march's and AO's `cordCell`, the
    // mirror) takes the cell's role, and a plain colour, from.
    let role = min(u32(max(rowAt(view(), keys[e.z]).wood.a, 0.0) + 0.5), PLANT_ROLES - 1u);
    let y = select(e.y & ~EMIT_BIT, e.y | EMIT_BIT, on);
    binCells[b].y = (y & ~0xFF0000u) | ((PLANT_ROLE_BASE + role) << 16u);
}

// `life_feed::PLANT_ROLE_BASE` and `PLANT_ROLES`: the mark style table's last slots, one per
// texture role (`voxel::ROLE_*`).
const PLANT_ROLES: u32 = 5u;
const PLANT_ROLE_BASE: u32 = 251u;

// `plants::cell_scale`: a cell's grow-in size at `t`, as the plant pass draws it
// (`life_cull.wgsl`'s `cullScale`): 1 for a settled cell, and 0 for a leaving one whose time
// is `SETTLED_TIME`, a voxel's claim loser under a settled winner (`claim_voxels`: gone).
fn cellScale(t: f32, time: f32, leaving: bool) -> f32 {
    let since = t - time;
    var r = 0.0;
    if (cp.grow > 0.0) {
        r = clamp(since / cp.grow, 0.0, 1.0);
    } else if (since >= 0.0) {
        r = 1.0;
    }
    let s = r * r * (3.0 - 2.0 * r);
    return select(s, 1.0 - s, leaving);
}

// Draw coverage stays full until the winner is whole. Light instead hands over during
// grow-in. A leaving emitter with nonzero size looks up its published winner.
// Ordinary departing winners keep their own fade.
fn glowWeight(i: u32, c: vec4<u32>) -> f32 {
    let leaving = (c.y & 0x80000u) != 0u;
    let size = cellScale(cp.now, bitcast<f32>(c.z), leaving);
    if (!leaving || size <= 0.0) {
        return size;
    }
    let xyz = vec3<u32>(c.x & 4095u, (c.x >> 12u) & 1023u, c.x >> 22u);
    let bw = (glowMask.w + 7u) >> 3u;
    let bh = (glowMask.h + 7u) >> 3u;
    let brick = (xyz.x >> 3u) + bw * ((xyz.y >> 3u) + bh * (xyz.z >> 3u));
    let local = (xyz.x & 7u) | ((xyz.y & 7u) << 3u) | ((xyz.z & 7u) << 6u);
    var handle = 0u;
    let w = textureDimensions(glowOccupancy).x;
    if (w > 1u) {
        let page = textureLoad(glowOccupancy, vec2(brick % w, brick / w), 0).r & ~511u;
        if (page != 0u) {
            let address = page + local;
            handle = textureLoad(glowOccupancy, vec2(address % w, address / w), 0).g & 0xffffffu;
        }
    } else {
        // Standalone LifeFeed tools can draw glow before publishing an atlas.
        let end = min(glowBins[brick + 1u], arrayLength(&binCells));
        for (var b = glowBins[brick]; b < end; b += 1u) {
            let e = binCells[b];
            if ((e.x & 511u) == local && (e.y & WINNER_BIT) != 0u) {
                handle = e.z + 1u;
                break;
            }
        }
    }
    var weight = size;
    if (handle != 0u && handle != i + 1u) {
        let winner = cells[handle - 1u];
        weight *= 1.0 - cellScale(cp.now, bitcast<f32>(winner.z), (winner.y & 0x80000u) != 0u);
    }
    return weight;
}

fn gainOf(curve: u32) -> f32 {
    if (curve >= 20u) {
        return 1.0;
    }
    return cp.gains[curve >> 2u][curve & 3u];
}

@compute @workgroup_size(64)
fn glow_sources(@builtin(global_invocation_id) id: vec3<u32>, @builtin(num_workgroups) groups: vec3<u32>) {
    let i = index(id, groups);
    if (i >= total()) {
        return;
    }
    let c = cells[i];
    let e = cellRow(i, cp.now).emit.xyz;
    if (max(e.x, max(e.y, e.z)) <= 0.0) {
        return;
    }
    if (glowMask.on != 0u) {
        let at = ((c.x >> 22u) * glowMask.h + ((c.x >> 12u) & 1023u)) * glowMask.w + (c.x & 4095u);
        let code = (glowLane[at >> 2u] >> ((at & 3u) * 8u)) & 0xFFu;
        if (((glowMask.solid[code >> 7u][(code >> 5u) & 3u] >> (code & 31u)) & 1u) != 0u) {
            return;
        }
    }
    let slot = c.y & 0x7FFFFu;
    let curve = instances[slot * 8u + 5u].w & 0xFFu;
    let size = glowWeight(i, c);
    let v = max(e * (gainOf(curve) * cp.gain * size), vec3<f32>(0.0));
    if (max(v.x, max(v.y, v.z)) <= 0.0) {
        return;
    }
    let x = (c.x & 4095u) >> 2u;
    let y = ((c.x >> 12u) & 1023u) >> 2u;
    let z = (c.x >> 22u) >> 2u;
    let n = cp.gw * cp.gh * cp.gd;
    let g = (z * cp.gh + y) * cp.gw + x;
    if (g >= n) {
        return;
    }
    atomicAdd(&glowWork[g * 4u], u32(round(v.x * GLOW_SCALE)));
    atomicAdd(&glowWork[g * 4u + 1u], u32(round(v.y * GLOW_SCALE)));
    atomicAdd(&glowWork[g * 4u + 2u], u32(round(v.z * GLOW_SCALE)));
    if (atomicOr(&glowWork[g * 4u + 3u], 1u) == 0u) {
        let k = atomicAdd(&glowWork[8u * n], 1u);
        atomicStore(&glowWork[7u * n + k], g);
    }
}

// --- what the plant pass reads per slot (`LifeFeed::record_draw`) ---------------------------

// `plants::Breeze::strength`, with the clock's own terms taken round their periods on the
// host (f64) so the f32 phases stay small.
struct Wind {
    width: f32,
    env_now: f32,     // seconds rem period
    flutter_now: f32, // (seconds / flutter_s) rem 1
    peak_now: f32,    // (seconds / peak_s) rem 1
    period: f32,
    rise: f32,
    hold: f32,
    fall: f32,
    flutter: f32,
    flutter_s: f32,
    peak_vary: f32,
    peak_s: f32,
    sweeps: f32,
    waves: f32,
    rain: f32,        // 1 + what the shower and the downpour add
    on: u32,          // a breeze at all (a period and a finite clock)
}

// Per slot, in four planes of `slot_cap`: its tip (`plants::tips_into`'s, from its `wind`
// fields), its `t0`, its candle curve's gain, and its captured rows' start plus one (as
// bits). The tips plane first, so the fine pass binds the buffer as its tips. PLANT-MV: while
// the FSR resolve takes the plants' motion, a seventh plane (after the range base and the
// count tree the host copies in) holds each slot's tip in last picture's breeze (`windPrev`).
@group(0) @binding(11) var<storage, read_write> slotPlanes: array<f32>;
@group(0) @binding(12) var<uniform> wind: Wind;
@group(0) @binding(16) var<uniform> windPrev: Wind;

fn hermite(t: f32) -> f32 {
    let c = clamp(t, 0.0, 1.0);
    return c * c * (3.0 - 2.0 * c);
}

fn envelope(w: Wind, at: f32) -> f32 {
    let u = at - w.period * floor(at / w.period);
    let rise = max(w.rise, 0.0);
    let hold = max(w.hold, 0.0);
    let fall = max(w.fall, 0.0);
    if (u < rise) {
        return hermite(u / rise);
    }
    if (u < rise + hold) {
        return 1.0;
    }
    if (u < rise + hold + fall) {
        return 1.0 - hermite((u - rise - hold) / fall);
    }
    return 0.0;
}

fn wave(phase: f32, depth: f32) -> f32 {
    return 1.0 - depth + depth * 0.5 * (1.0 + sin(6.283185307 * fract(phase)));
}

// How hard the breeze `w` blows at `ring` (`x / width`) for a plant `lag` seconds late.
fn strength(w: Wind, ring0: f32, lag: f32) -> f32 {
    if (w.on == 0u) {
        return 0.0;
    }
    let ring = fract(ring0);
    let env = envelope(w, w.env_now - lag - w.sweeps * w.period * ring);
    if (env <= 0.0) {
        return 0.0;
    }
    var flutter = 1.0;
    if (w.flutter_s > 0.0) {
        flutter = wave(w.flutter_now - lag / w.flutter_s - w.waves * ring, clamp(w.flutter, 0.0, 1.0));
    }
    var peak = 1.0;
    if (w.peak_s > 0.0) {
        peak = wave(w.peak_now - lag / w.peak_s, clamp(w.peak_vary, 0.0, 1.0));
    }
    return max(env * flutter * peak * max(w.rain, 0.0), 0.0);
}

// Slot `s`'s tip in the breeze `w` (`plants::tips_into`'s, from its instance's wind fields).
fn tipIn(w: Wind, s: u32) -> f32 {
    let bits = instances[s * 8u + 1u].z;
    let f = instances[s * 8u + 5u];
    let x = bitcast<f32>(f.x);
    let amp = bitcast<f32>(f.y);
    let lag = bitcast<f32>(f.z);
    var tip = 0.0;
    if ((bits & 4u) != 0u && amp != 0.0 && w.width > 0.0) {
        tip = amp * strength(w, x / w.width, lag);
    }
    return tip;
}

@compute @workgroup_size(64)
fn slot_planes(@builtin(global_invocation_id) id: vec3<u32>, @builtin(num_workgroups) groups: vec3<u32>) {
    let s = index(id, groups);
    if (s >= cp.slots || s >= cp.slot_cap) {
        return;
    }
    let w = instances[s * 8u + 5u];
    let tip = tipIn(wind, s);
    let cap = cp.slot_cap;
    slotPlanes[s] = tip;
    slotPlanes[cap + s] = bitcast<f32>(instances[s * 8u + 4u].z);
    slotPlanes[2u * cap + s] = gainOf(w.w & 0xFFu);
    slotPlanes[3u * cap + s] = bitcast<f32>(fromOf(s));
}

// PLANT-MV: each slot's tip in last picture's breeze, into the seventh plane: where the plant
// was last picture (`rcore_plant.wgsl`'s velocity). A pure function of the instance and the
// clock, so a slot reused since then gives where its plant would have been.
@compute @workgroup_size(64)
fn slot_prev_tips(@builtin(global_invocation_id) id: vec3<u32>, @builtin(num_workgroups) groups: vec3<u32>) {
    let s = index(id, groups);
    if (s >= cp.slots || s >= cp.slot_cap) {
        return;
    }
    slotPlanes[6u * cp.slot_cap + s] = tipIn(windPrev, s);
}

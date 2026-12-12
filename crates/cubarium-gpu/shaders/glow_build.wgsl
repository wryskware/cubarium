// RF-LIFE: the glow volume on the GPU (plan §4.4), `Glow::build`'s rule
// (`cubarium::sink::gpu::light`): each emitter's light at its glow cell (GLOW_CELL³
// voxels) spreads cell to cell over the six faces, at most `reach` steps, falling off
// linearly to nothing one step past `reach`, and sources add. Terrain stops it: a cell with
// no air receives nothing, and a cell under half air receives but passes nothing on (the
// source's own cell always passes), so a cell behind a wall is lit only by a way round it
// within the reach. x wraps, and z on a torus.
//
// Entry points, in the order `LifeFeed::record_glow` records them (after `life_colour.wgsl`'s
// `glow_sources` has added the plant emitters):
// - `glow_marks`: the host's other emitters (marks, animals, vines) into their glow cells;
// - `glow_args`: the source count into `spread`'s indirect dispatch;
// - `glow_spread`: one workgroup per source glow cell, a breadth-first relaxation over a
//   window of `2·reach + 1` cells a side held in workgroup memory, then the light added;
// - `glow_write`: the light as the plane's RGBA8 bytes (alpha 255).
//
// Light is summed in fixed point (`SCALE`), so the result does not depend on the order the
// sources land in; it differs from the CPU's float sums by under 1/65536 a source.

struct GlowParams {
    gw: u32,
    gh: u32,
    gd: u32,
    wrap_z: u32,
    reach: u32,
    marks: u32,
    // Glow cells.
    n: u32,
    _pad0: u32,
    gain: f32,
    _pad1: u32,
    _pad2: u32,
    _pad3: u32,
}

@group(0) @binding(0) var<uniform> gp: GlowParams;
// Per glow cell: its sources' light (r, g, b) and a flag [0, 4n); the light [4n, 7n); the
// source list [7n, 8n); the source count [8n].
@group(0) @binding(1) var<storage, read_write> work: array<atomic<u32>>;
// Per glow cell: its voxels inside the world | its air voxels << 16.
@group(0) @binding(2) var<storage, read> terrain: array<u32>;
// The host's emitters: voxel `x | y << 12 | z << 22`, then r, g, b (f32 bits).
@group(0) @binding(3) var<storage, read> marks: array<vec4<u32>>;
@group(0) @binding(4) var<storage, read_write> outGlow: array<u32>;
@group(0) @binding(5) var<storage, read_write> args: array<u32>;
// glow_offsets in life_planes.rs. End indices by step, then xyz biased by MAX_REACH
// in the low bytes and Manhattan distance in the high byte.
@group(0) @binding(6) var<storage, read> offsets: array<u32>;

const SCALE: f32 = 65536.0;
// The widest reach the window holds: (2·11 + 1)³ cells at a byte each, 12 KB.
const MAX_REACH: u32 = 11u;
const FIRST: u32 = MAX_REACH + 1u;
const WORDS: u32 = 3042u;
const NONE: u32 = 0xFFFFFFFFu;

var<workgroup> dist: array<atomic<u32>, WORDS>;
var<workgroup> source: u32;

fn addSource(g: u32, v: vec3<f32>) {
    atomicAdd(&work[g * 4u], u32(round(v.x * SCALE)));
    atomicAdd(&work[g * 4u + 1u], u32(round(v.y * SCALE)));
    atomicAdd(&work[g * 4u + 2u], u32(round(v.z * SCALE)));
    if (atomicOr(&work[g * 4u + 3u], 1u) == 0u) {
        let k = atomicAdd(&work[8u * gp.n], 1u);
        atomicStore(&work[7u * gp.n + k], g);
    }
}

@compute @workgroup_size(64)
fn glow_marks(@builtin(global_invocation_id) id: vec3<u32>, @builtin(num_workgroups) groups: vec3<u32>) {
    let i = id.y * groups.x * 64u + id.x;
    if (i >= gp.marks) {
        return;
    }
    let m = marks[i];
    let v = max(vec3<f32>(bitcast<f32>(m.y), bitcast<f32>(m.z), bitcast<f32>(m.w)) * gp.gain, vec3<f32>(0.0));
    if (max(v.x, max(v.y, v.z)) <= 0.0) {
        return;
    }
    let x = (m.x & 4095u) >> 2u;
    let y = ((m.x >> 12u) & 1023u) >> 2u;
    let z = (m.x >> 22u) >> 2u;
    if (x >= gp.gw || y >= gp.gh || z >= gp.gd) {
        return;
    }
    addSource((z * gp.gh + y) * gp.gw + x, v);
}

@compute @workgroup_size(1)
fn glow_args() {
    let count = atomicLoad(&work[8u * gp.n]);
    args[0] = min(count, 65535u);
    args[1] = (count + 65534u) / 65535u;
    args[2] = 1u;
}

fn getDist(k: u32) -> u32 {
    return (atomicLoad(&dist[k >> 2u]) >> (8u * (k & 3u))) & 255u;
}

fn setDist(k: u32, v: u32) {
    atomicOr(&dist[k >> 2u], v << (8u * (k & 3u)));
}

fn windowCell(word: u32, r: i32) -> vec3<i32> {
    let xyz = vec3<u32>(word, word >> 8u, word >> 16u) & vec3<u32>(255u);
    return vec3<i32>(xyz) + vec3<i32>(r - i32(MAX_REACH));
}

fn windowIndex(p: vec3<i32>, w: u32) -> u32 {
    return (u32(p.z) * w + u32(p.y)) * w + u32(p.x);
}

// The glow cell at window cell p about source s, or NONE outside the world.
fn worldOf(p: vec3<i32>, r: i32, s: vec3<i32>) -> u32 {
    let y = s.y + p.y - r;
    var z = s.z + p.z - r;
    if (y < 0 || y >= i32(gp.gh)) {
        return NONE;
    }
    if (z < 0 || z >= i32(gp.gd)) {
        if (gp.wrap_z == 0u) {
            return NONE;
        }
        z = ((z % i32(gp.gd)) + i32(gp.gd)) % i32(gp.gd);
    }
    let gw = i32(gp.gw);
    let x = (((s.x + p.x - r) % gw) + gw) % gw;
    return (u32(z) * gp.gh + u32(y)) * gp.gw + u32(x);
}

fn air(g: u32) -> u32 {
    return terrain[g] >> 16u;
}

// Whether glow cell `g` passes light on: at least half air.
fn passes(g: u32) -> bool {
    let t = terrain[g];
    return (t >> 16u) * 2u >= (t & 0xFFFFu);
}

@compute @workgroup_size(64)
fn glow_spread(@builtin(workgroup_id) wg: vec3<u32>, @builtin(num_workgroups) groups: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    if (li == 0u) {
        let at = wg.y * groups.x + wg.x;
        var src = NONE;
        if (at < atomicLoad(&work[8u * gp.n])) {
            src = atomicLoad(&work[7u * gp.n + at]);
        }
        source = src;
    }
    let src = workgroupUniformLoad(&source);
    if (src == NONE) {
        return;
    }
    let reach = min(gp.reach, MAX_REACH);
    let r = i32(reach);
    let w = 2u * reach + 1u;
    let cells = w * w * w;
    let s = vec3<i32>(i32(src % gp.gw), i32((src / gp.gw) % gp.gh), i32(src / (gp.gw * gp.gh)));
    for (var k = li; k < (cells + 3u) / 4u; k += 64u) {
        atomicStore(&dist[k], 0u);
    }
    workgroupBarrier();
    let centre = (reach * w + reach) * w + reach;
    if (li == 0u) {
        setDist(centre, 1u);
    }
    workgroupBarrier();
    // Layer `step + 1` from layer `step` (stored as `step + 1`).
    for (var step = 0u; step < reach; step += 1u) {
        // Each face step changes Manhattan distance by one. Detours can
        // return to an inner shell, always with the same parity as the step.
        let end = offsets[step + 1u];
        for (var i = FIRST + li; i < end; i += 64u) {
            let word = offsets[i];
            if (((word >> 24u) & 1u) != ((step + 1u) & 1u)) {
                continue;
            }
            let p = windowCell(word, r);
            let k = windowIndex(p, w);
            if (getDist(k) != 0u) {
                continue;
            }
            let g = worldOf(p, r, s);
            if (g == NONE || air(g) == 0u) {
                continue;
            }
            var reached = false;
            for (var f = 0u; f < 6u; f += 1u) {
                var n = p;
                switch f {
                    case 0u: { n.x -= 1; }
                    case 1u: { n.x += 1; }
                    case 2u: { n.y -= 1; }
                    case 3u: { n.y += 1; }
                    case 4u: { n.z -= 1; }
                    default: { n.z += 1; }
                }
                if (any(n < vec3<i32>(0)) || any(n >= vec3<i32>(i32(w)))) {
                    continue;
                }
                let nk = windowIndex(n, w);
                if (getDist(nk) != step + 1u) {
                    continue;
                }
                if (step == 0u || passes(worldOf(n, r, s))) {
                    reached = true;
                    break;
                }
            }
            if (reached) {
                setDist(k, step + 2u);
            }
        }
        workgroupBarrier();
    }
    let rgb = vec3<f32>(
        f32(atomicLoad(&work[src * 4u])),
        f32(atomicLoad(&work[src * 4u + 1u])),
        f32(atomicLoad(&work[src * 4u + 2u])),
    ) / SCALE;
    let fall = 1.0 / (f32(reach) + 1.0);
    let n = gp.n;
    let end = offsets[reach];
    for (var i = FIRST + li; i < end; i += 64u) {
        let p = windowCell(offsets[i], r);
        let d = getDist(windowIndex(p, w));
        if (d == 0u) {
            continue;
        }
        let g = worldOf(p, r, s);
        let v = rgb * (1.0 - f32(d - 1u) * fall) * SCALE;
        atomicAdd(&work[4u * n + g * 3u], u32(round(v.x)));
        atomicAdd(&work[4u * n + g * 3u + 1u], u32(round(v.y)));
        atomicAdd(&work[4u * n + g * 3u + 2u], u32(round(v.z)));
    }
}

fn byteOf(v: u32) -> u32 {
    return u32(floor(clamp(f32(v) / SCALE, 0.0, 1.0) * 255.0 + 0.5));
}

@compute @workgroup_size(64)
fn glow_write(@builtin(global_invocation_id) id: vec3<u32>, @builtin(num_workgroups) groups: vec3<u32>) {
    let g = id.y * groups.x * 64u + id.x;
    if (g >= gp.n) {
        return;
    }
    let at = 4u * gp.n + g * 3u;
    outGlow[g] = byteOf(atomicLoad(&work[at])) | (byteOf(atomicLoad(&work[at + 1u])) << 8u)
        | (byteOf(atomicLoad(&work[at + 2u])) << 16u) | (255u << 24u);
}

// RF-LIFE: the canopy shade plane on the GPU (plan §4.4), `Canopy::build`'s rule
// (`cubarium::sink::gpu::light`), and the plant byte `b` of every life cell (`Canopy::
// plant_byte`, §2.4).
//
// **The plane**: each live instance's foliage discs (`GpuInstance::discs`, about its
// `site`) land on every column within `reach` whose `dx² + dz² <= r2` (x wraps; z wraps on
// a torus, else is clipped), once per `(dx, dz)`. Per column, its layers by drawn cell,
// highest first: the three highest distinct cells each with the product of every
// transmission drawn there, and a fourth step at the lowest cell under them with the
// product of all the rest. That is what `Canopy::add`'s merge past `CANOPY_STEPS` = 4 steps
// leaves whatever the order the discs come in (up to float rounding). Written as the CPU's
// plane bytes: per step `cell | quantised running product << 16` at word
// `((z · 2 + k / 2) · width + x) · 2 + k % 2`; the unrounded step transmissions follow for
// the plant bytes. A column whose words moved marks its bricks dirty.
//
// Entry points, in the order `LifeFeed::record_canopy` / `record_plant_bytes` record them:
// - `canopy_count`, (`life_scan.wgsl`), `canopy_write`: each disc's columns, binned by
//   column;
// - `canopy_resolve`: each column's steps into the plane;
// - `canopy_crowns`: the crown cells drawn in each column (`Canopy::count_crowns`);
// - `canopy_bytes`: each binned life cell's `b`: the low nibble the canopy over its faces
//   without its own instance's layers, the high nibble a crown cell's pass chance.

struct CanopyParams {
    width: u32,
    depth: u32,
    wrap_z: u32,
    slots: u32,
    cols: u32,
    bw: u32,
    bh: u32,
    dirty_on: u32,
    cells: u32,
    // The frame clock the plane is built at, and `LifeTiming::fade_s`: a leaving instance's
    // discs shade less and less over its leave (`leaveWeight`).
    clock: f32,
    fade: f32,
    column_jobs: u32,
}

@group(0) @binding(0) var<uniform> q: CanopyParams;
// The instance table, `GpuInstance` as eight vec4 words: `bits` word 6, `site` word 19,
// `discs` words 24–31.
@group(0) @binding(1) var<storage, read> instances: array<vec4<u32>>;
// Per column its entries, then (scanned) its first entry; [cols] is the total; then `cols`
// cursors.
@group(0) @binding(2) var<storage, read_write> colCounts: array<atomic<u32>>;
// Each disc landing on a column: its drawn cell and its transmission (f32 bits).
@group(0) @binding(3) var<storage, read_write> entries: array<vec2<u32>>;
// The plane's 4·cols words, then each step's transmission (4·cols, f32 bits, `col·4 + k`),
// then each column's crown cells (cols).
@group(0) @binding(4) var<storage, read_write> canopy: array<atomic<u32>>;
// RF-WORLD's dirty bits, one per brick.
@group(0) @binding(5) var<storage, read_write> dirty: array<atomic<u32>>;
// `LifeOut::bins`' cells, `cells` and `offsets`.
@group(0) @binding(6) var<storage, read_write> binCells: array<vec4<u32>>;
@group(0) @binding(7) var<storage, read> cells: array<vec4<u32>>;
@group(0) @binding(8) var<storage, read> offsets: array<u32>;

const ALIVE: u32 = 4u;
const LEAVING: u32 = 8u;
const STEPS: u32 = 4u;

fn index(id: vec3<u32>, groups: vec3<u32>) -> u32 {
    return id.y * groups.x * 64u + id.x;
}

// One disc: its centre column, drawn cell, transmission, reach and radius squared.
struct Disc {
    x: i32,
    z: i32,
    cell: u32,
    t: f32,
    reach: i32,
    r2: i32,
}

fn word(slot: u32, w: u32) -> u32 {
    return instances[slot * 8u + w / 4u][w % 4u];
}

// Whether slot `s` shades (alive; a leaving one by `leaveWeight`).
fn shades(s: u32) -> bool {
    return (word(s, 6u) & ALIVE) != 0u;
}

// How much of its shade slot `s` still casts: 1, or for a leaving instance one less the
// smoothstepped share of its leave run at `q.clock` (from its `t0`, word 18, over
// `q.fade`), so the shade under a dying tree eases out with its cells.
fn leaveWeight(s: u32) -> f32 {
    if ((word(s, 6u) & LEAVING) == 0u) {
        return 1.0;
    }
    var r = 1.0;
    if (q.fade > 0.0) {
        r = clamp((q.clock - bitcast<f32>(word(s, 18u))) / q.fade, 0.0, 1.0);
    } else if (q.clock < bitcast<f32>(word(s, 18u))) {
        r = 0.0;
    }
    return 1.0 - r * r * (3.0 - 2.0 * r);
}

// Disc `k` of slot `s`; `cell` 0 for none (no layer, or one letting everything through).
fn discOf(s: u32, k: u32) -> Disc {
    let site = word(s, 19u);
    let a = word(s, 24u + 2u * k);
    let b = word(s, 25u + 2u * k);
    var d: Disc;
    d.x = i32(site & 0xFFFFu);
    d.z = i32(site >> 16u);
    d.cell = a & 0xFFFFu;
    let t1024 = a >> 16u;
    d.t = f32(t1024) / 1024.0;
    d.reach = i32(b & 0xFFFu);
    d.r2 = i32(b >> 12u);
    if (t1024 >= 1024u) {
        d.cell = 0u;
    }
    let w = leaveWeight(s);
    if (w < 1.0) {
        d.t = 1.0 - w * (1.0 - d.t);
        if (w <= 0.0 || d.t >= 1.0) {
            d.cell = 0u;
        }
    }
    return d;
}

// The column `(dx, dz)` off disc `d`'s centre lands on, or −1 past a ring's wall.
fn columnOf(d: Disc, dx: i32, dz: i32) -> i32 {
    var z = d.z + dz;
    let depth = i32(q.depth);
    if (z < 0 || z >= depth) {
        if (q.wrap_z == 0u) {
            return -1;
        }
        z = ((z % depth) + depth) % depth;
    }
    let w = i32(q.width);
    let x = (((d.x + dx) % w) + w) % w;
    return z * w + x;
}

// Each disc of slot `s` over its columns: count them, or (`put`) write them.
fn eachDisc(s: u32, put: bool) {
    if (!shades(s)) {
        return;
    }
    for (var k = 0u; k < STEPS; k += 1u) {
        let d = discOf(s, k);
        if (d.cell == 0u) {
            continue;
        }
        for (var dz = -d.reach; dz <= d.reach; dz += 1) {
            for (var dx = -d.reach; dx <= d.reach; dx += 1) {
                if (dx * dx + dz * dz > d.r2) {
                    continue;
                }
                let col = columnOf(d, dx, dz);
                if (col < 0) {
                    continue;
                }
                if (put) {
                    let c = u32(col);
                    let at = atomicLoad(&colCounts[c]) + atomicAdd(&colCounts[q.cols + 1u + c], 1u);
                    if (at < arrayLength(&entries)) {
                        entries[at] = vec2<u32>(d.cell, bitcast<u32>(d.t));
                    }
                } else {
                    atomicAdd(&colCounts[u32(col)], 1u);
                }
            }
        }
    }
}

@compute @workgroup_size(64)
fn canopy_count(@builtin(global_invocation_id) id: vec3<u32>, @builtin(num_workgroups) groups: vec3<u32>) {
    let s = index(id, groups);
    if (s < q.slots) {
        eachDisc(s, false);
    }
}

@compute @workgroup_size(64)
fn canopy_write(@builtin(global_invocation_id) id: vec3<u32>, @builtin(num_workgroups) groups: vec3<u32>) {
    let s = index(id, groups);
    if (s < q.slots) {
        eachDisc(s, true);
    }
}

// The plane word of column `(x, z)`'s step `k`.
fn planeAt(x: u32, z: u32, k: u32) -> u32 {
    return ((z * 2u + k / 2u) * q.width + x) * 2u + k % 2u;
}

fn quantise(v: f32) -> u32 {
    return u32(floor(clamp(v, 0.0, 1.0) * 255.0 + 0.5));
}

@compute @workgroup_size(64)
fn canopy_resolve(@builtin(global_invocation_id) id: vec3<u32>, @builtin(num_workgroups) groups: vec3<u32>) {
    let col = index(id, groups);
    if (col >= q.cols) {
        return;
    }
    let a = atomicLoad(&colCounts[col]);
    let b = min(atomicLoad(&colCounts[col + 1u]), arrayLength(&entries));
    // The three highest distinct cells.
    var top = vec3<u32>(0u);
    for (var e = a; e < b; e += 1u) {
        let c = entries[e].x;
        if (c == top.x || c == top.y || c == top.z) {
            continue;
        }
        if (c > top.x) {
            top = vec3<u32>(c, top.x, top.y);
        } else if (c > top.y) {
            top = vec3<u32>(top.x, c, top.y);
        } else if (c > top.z) {
            top.z = c;
        }
    }
    var t = vec4<f32>(1.0);
    var low = 0xFFFFu;
    var rest = false;
    for (var e = a; e < b; e += 1u) {
        let c = entries[e].x;
        let v = bitcast<f32>(entries[e].y);
        if (c == top.x) {
            t.x *= v;
        } else if (c == top.y) {
            t.y *= v;
        } else if (c == top.z) {
            t.z *= v;
        } else {
            t.w *= v;
            low = min(low, c);
            rest = true;
        }
    }
    let cell = vec4<u32>(top, select(0u, low, rest));
    let x = col % q.width;
    let z = col / q.width;
    var through = 1.0;
    var moved = false;
    for (var k = 0u; k < STEPS; k += 1u) {
        var w = 0u;
        var tk = 0.0;
        if (cell[k] != 0u) {
            through *= t[k];
            tk = t[k];
            w = cell[k] | (quantise(through) << 16u);
        }
        let at = planeAt(x, z, k);
        // Exchanged first: `||` would skip the write once a step has moved.
        let was = atomicExchange(&canopy[at], w);
        moved = moved || was != w;
        atomicStore(&canopy[4u * q.cols + col * 4u + k], bitcast<u32>(tk));
    }
    if (moved && q.dirty_on != 0u) {
        let bx = x >> 3u;
        let bz = z >> 3u;
        for (var by = 0u; by < q.bh; by += 1u) {
            let brick = bx + q.bw * (by + q.bh * bz);
            atomicOr(&dirty[brick >> 5u], 1u << (brick & 31u));
        }
    }
}

// --- the plant bytes --------------------------------------------------------------------

fn total() -> u32 {
    return min(offsets[q.slots], q.cells);
}

fn xyzOf(i: u32) -> vec3<u32> {
    let w = cells[i].x;
    return vec3<u32>(w & 4095u, (w >> 12u) & 1023u, w >> 22u);
}

fn crownPart(e: vec4<u32>) -> bool {
    let part = e.y & 7u;
    return part == 2u || part == 3u;
}

// RF-SWITCH: RF-WORLD's terrain lane (material bytes, x fastest, then y, then z)
// and one bit a solid `Material` code: a crown cell inside solid terrain is not counted, as
// `count_crowns` (which never sees it) does not. `on == 0`: no lane bound, every cell counts.
struct CrownMask {
    on: u32,
    w: u32,
    h: u32,
    _pad: u32,
    solid: array<vec4<u32>, 2>,
}
@group(0) @binding(9) var<uniform> crownMask: CrownMask;
@group(0) @binding(10) var<storage, read> lane: array<u32>;

fn insideSolid(c: vec3<u32>) -> bool {
    if (crownMask.on == 0u) {
        return false;
    }
    let at = (c.z * crownMask.h + c.y) * crownMask.w + c.x;
    let code = (lane[at >> 2u] >> ((at & 3u) * 8u)) & 0xFFu;
    return ((crownMask.solid[code >> 7u][(code >> 5u) & 3u] >> (code & 31u)) & 1u) != 0u;
}

@compute @workgroup_size(64)
fn canopy_crowns(@builtin(global_invocation_id) id: vec3<u32>, @builtin(num_workgroups) groups: vec3<u32>) {
    let b = index(id, groups);
    if (b >= total()) {
        return;
    }
    let e = binCells[b];
    if (!crownPart(e) || (e.y >> 24u) != 0u) {
        return;
    }
    let c = xyzOf(e.z);
    if (insideSolid(c)) {
        return;
    }
    atomicAdd(&canopy[8u * q.cols + c.z * q.width + c.x], 1u);
}

// What column `col`'s steps let through to a face of a voxel at height `y` (every step
// drawn above it; y < 0: the whole column).
fn through(col: u32, y: i32) -> f32 {
    var t = 1.0;
    for (var k = 0u; k < STEPS; k += 1u) {
        let c = atomicLoad(&canopy[planeAt(col % q.width, col / q.width, k)]) & 0xFFFFu;
        if (c == 0u || i32(c) <= y) {
            break;
        }
        t *= bitcast<f32>(atomicLoad(&canopy[4u * q.cols + col * 4u + k]));
    }
    return t;
}

// How many of disc `d`'s `(dx, dz)` land on column `(x, z)` (`Canopy::hits`, across both
// seams, more than once only for a disc wider than the ring).
fn hits(d: Disc, x: i32, z: i32) -> u32 {
    let w = i32(q.width);
    let depth = i32(q.depth);
    var n = 0u;
    var dz = 0;
    var dzStep = 0;
    if (q.wrap_z == 0u) {
        dz = z - d.z;
        if (abs(dz) > d.reach) {
            return 0u;
        }
        dzStep = 1 << 30;
    } else {
        dz = -d.reach + (((z - d.z + d.reach) % depth) + depth) % depth;
        dzStep = depth;
    }
    loop {
        if (dz > d.reach) {
            break;
        }
        var dx = -d.reach + (((x - d.x + d.reach) % w) + w) % w;
        loop {
            if (dx > d.reach) {
                break;
            }
            if (dx * dx + dz * dz <= d.r2) {
                n += 1u;
            }
            dx += w;
        }
        dz += dzStep;
    }
    return n;
}

fn nibble(v: f32) -> u32 {
    return u32(floor(clamp(v, 0.0, 1.0) * 15.0 + 0.5));
}

@compute @workgroup_size(64)
fn canopy_bytes(@builtin(global_invocation_id) id: vec3<u32>, @builtin(num_workgroups) groups: vec3<u32>) {
    let b = index(id, groups);
    if (b >= total()) {
        return;
    }
    let e = binCells[b];
    let c = xyzOf(e.z);
    let slot = cells[e.z].y & 0x7FFFFu;
    let col = c.z * q.width + c.x;
    let y = i32(c.y);
    let all = through(col, y);
    // The instance's own layers over the cell, as the plane counted them.
    var own = 1.0;
    for (var k = 0u; k < STEPS; k += 1u) {
        let d = discOf(slot, k);
        if (d.cell == 0u || i32(d.cell) <= y || !shades(slot)) {
            continue;
        }
        let n = hits(d, i32(c.x), i32(c.z));
        for (var j = 0u; j < n; j += 1u) {
            own *= d.t;
        }
    }
    var shade = 1.0;
    if (own > 0.0) {
        shade = min(all / own, 1.0);
    }
    var chance = 0u;
    if (crownPart(e)) {
        let n = atomicLoad(&canopy[8u * q.cols + col]);
        chance = 15u;
        if (n > 0u) {
            chance = nibble(pow(through(col, -1), 1.0 / f32(n)));
        }
    }
    binCells[b].y = (e.y & ~0xFF00u) | (((chance << 4u) | nibble(shade)) << 8u);
}

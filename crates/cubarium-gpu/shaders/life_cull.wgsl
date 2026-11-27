// RF-SWITCH: the plant pass's cull under FEED_LIFE (`life_feed::LifeCull`). Each lap the view
// sees gets the indices of the expansion's cells whose box can be in view, in the cells' own
// order, and the indirect draw over them. `rcore_plant_feed.wgsl`'s `lifeCellOf` reads them.
//
// A cell's box is every place `rcPlantVert` can put its vertices (`plant_cull.rs` has the
// bound): y and z in the cell, x about its swayed centre `c.x + 0.5 + tip * weight` by the
// larger of half a voxel and the drape cords' reach, widened by `margin`, then moved by the
// lap's offset. A box with all eight corners outside one clip plane is wholly off screen; so
// is a cell drawn at size 0 (`plantScale`), which the vertex shader drops too.
//
// Three dispatches, then `life_scan.wgsl` between the first two:
// - `cull_count`: one workgroup per block of 256 cells writes each lap's count of seen cells
//   in the block to `counts[lap * blocks + block]`;
// - the scan turns `counts` into each block's first place (lap after lap: one list);
// - `cull_write`: each seen cell to its place, in order; the first workgroup writes each
//   lap's first place into the list's head and its draw's arguments.

const CULL_LAPS: u32 = 16u;
// RF-VRAM: a lap head meaning "no list: every cell" (`life_cull::ALL_CELLS`).
const ALL_CELLS: u32 = 0xFFFFFFFFu;

struct CullParams {
    viewProj: mat4x4<f32>,
    laps: array<vec4<f32>, 16>,
    nLaps: u32,
    blocks: u32,
    slotCap: u32,
    slots: u32,
    reach: f32,
    margin: f32,
    clock: f32,
    grow: f32,
    // RF-SWITCH 4a: how many slots `hidden` lists.
    hiddenN: u32,
    // RF-VRAM: the list's room in cells, after its head.
    listCap: u32,
    _pad1: u32,
    _pad2: u32,
}

@group(0) @binding(0) var<uniform> cp: CullParams;
@group(0) @binding(1) var<storage, read> cells: array<vec4<u32>>;
@group(0) @binding(2) var<storage, read> tips: array<f32>;
@group(0) @binding(3) var<storage, read> offsets: array<u32>;
@group(0) @binding(4) var<storage, read_write> counts: array<u32>;
@group(0) @binding(5) var<storage, read_write> list: array<u32>;
@group(0) @binding(6) var<storage, read_write> args: array<u32>;
// RF-SWITCH 4a: the slots the fine pass draws instead (ascending): none of their cells drawn.
@group(0) @binding(7) var<storage, read> hidden: array<u32>;

var<workgroup> tmp: array<u32, 256>;
var<workgroup> sums: array<atomic<u32>, 16>;

// `plant.wgsl`'s `plantScale` at the draw's clock: 0 for a cell not yet arriving or gone.
fn cullScale(c: vec4<u32>) -> f32 {
    let since = cp.clock - bitcast<f32>(c.z);
    var r: f32;
    if (cp.grow > 0.0) {
        r = clamp(since / cp.grow, 0.0, 1.0);
    } else {
        r = select(0.0, 1.0, since >= 0.0);
    }
    let s = r * r * (3.0 - 2.0 * r);
    return select(s, 1.0 - s, (c.y & 0x80000u) != 0u);
}

// Whether any of the box `lo..hi` can be in the view's clip volume.
fn inView(lo: vec3<f32>, hi: vec3<f32>) -> bool {
    var allOut = 63u;
    for (var i = 0u; i < 8u; i++) {
        let p = vec3(
            select(lo.x, hi.x, (i & 1u) != 0u),
            select(lo.y, hi.y, (i & 2u) != 0u),
            select(lo.z, hi.z, (i & 4u) != 0u),
        );
        let c = cp.viewProj * vec4(p, 1.0);
        var out = 0u;
        out |= select(0u, 1u, c.x < -c.w);
        out |= select(0u, 2u, c.x > c.w);
        out |= select(0u, 4u, c.y < -c.w);
        out |= select(0u, 8u, c.y > c.w);
        out |= select(0u, 16u, c.z < 0.0);
        out |= select(0u, 32u, c.z > c.w);
        allOut &= out;
    }
    return allOut == 0u;
}

// Whether slot `plant` is one the fine pass draws (`hidden`, a binary search).
fn hiddenSlot(plant: u32) -> bool {
    var lo = 0u;
    var hi = cp.hiddenN;
    while (lo < hi) {
        let mid = (lo + hi) / 2u;
        let v = hidden[mid];

        if (v < plant) { lo = mid + 1u; } else { hi = mid; }
    }
    return lo < cp.hiddenN && hidden[lo] == plant;
}

// Whether cell `c` can draw on lap `j`.
fn seen(c: vec4<u32>, j: u32) -> bool {
    if (cullScale(c) <= 0.0) { return false; }
    let plant = c.y & 0x7FFFFu;
    if (hiddenSlot(plant)) { return false; }
    if (plant >= cp.slotCap) { return true; }
    let tip = tips[plant];
    // A tip that is not finite (or absurd) is not bounded: drawn.
    if (!(abs(tip) < 1.0e30)) { return true; }
    let p = vec3<f32>(f32(c.x & 4095u), f32((c.x >> 12u) & 1023u), f32(c.x >> 22u));
    let w = f32(c.y >> 20u) / 4095.0;
    let cx = p.x + 0.5 + tip * w;
    let ex = max(cp.reach, 0.5) + cp.margin;
    let off = cp.laps[j].xyz;
    let lo = vec3(cx - ex, p.y - cp.margin, p.z - cp.margin) + off;
    let hi = vec3(cx + ex, p.y + 1.0 + cp.margin, p.z + 1.0 + cp.margin) + off;
    return inView(lo, hi);
}

// The workgroup's inclusive scan of `v` (Hillis–Steele).
fn inclusive(li: u32, v: u32) -> u32 {
    tmp[li] = v;
    workgroupBarrier();
    for (var o = 1u; o < 256u; o <<= 1u) {
        var t = 0u;
        if (li >= o) {
            t = tmp[li - o];
        }
        workgroupBarrier();
        tmp[li] += t;
        workgroupBarrier();
    }
    let r = tmp[li];
    workgroupBarrier();
    return r;
}

// Fenwick select over live counts. The indirect instance ordinal skips all range slack.
fn liveCell(ordinal: u32, cap: u32) -> u32 {
    if (arrayLength(&offsets) <= 4u*cap || offsets[4u*cap] != offsets[cp.slots]) { return ordinal; }
    var slot = 0u;
    var left = ordinal;
    for (var bit = cap; bit > 0u; bit >>= 1u) {
        let next = slot + bit;
        if (next <= cap) {
            let count = offsets[3u * cap + next];
            if (count <= left) {
                slot = next;
                left -= count;
            }
        }
    }
    return offsets[slot] + left;
}

fn cellOf(b: u32, li: u32, c: ptr<function, vec4<u32>>, address: ptr<function,u32>) -> bool {
    let i = b * 256u + li;
    if (i >= offsets[cp.slots]) { return false; }
    *address = liveCell(i, cp.slotCap);
    *c = cells[*address];
    return true;
}

@compute @workgroup_size(256)
fn cull_count(@builtin(workgroup_id) wg: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let b = wg.x;
    if (li < CULL_LAPS) { atomicStore(&sums[li], 0u); }
    workgroupBarrier();
    var c: vec4<u32>;
    var address = 0u;
    let live = cellOf(b, li, &c, &address);
    for (var j = 0u; j < cp.nLaps; j++) {
        if (live && seen(c, j)) { atomicAdd(&sums[j], 1u); }
    }
    workgroupBarrier();
    if (li < cp.nLaps) { counts[li * cp.blocks + b] = atomicLoad(&sums[li]); }
}

@compute @workgroup_size(256)
fn cull_write(@builtin(workgroup_id) wg: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let b = wg.x;
    // The scan put the grand total at `counts[nLaps * blocks]`: lap j's cells end where lap
    // j + 1's begin. RF-VRAM: past the list's room, no list: every lap draws every cell.
    let fits = counts[cp.nLaps * cp.blocks] <= cp.listCap;
    var c: vec4<u32>;
    var address = 0u;
    let live = cellOf(b, li, &c, &address);
    for (var j = 0u; j < cp.nLaps; j++) {
        let v = u32(live && seen(c, j));
        let at = inclusive(li, v) - v;
        if (v != 0u && fits) { list[CULL_LAPS + counts[j * cp.blocks + b] + at] = address; }
    }
    if (b == 0u && li < cp.nLaps) {
        let first = counts[li * cp.blocks];
        let end = counts[(li + 1u) * cp.blocks];
        list[li] = select(ALL_CELLS, CULL_LAPS + first, fits);
        args[li * 4u] = 36u;
        args[li * 4u + 1u] = select(offsets[cp.slots], end - first, fits);
        args[li * 4u + 2u] = 0u;
        args[li * 4u + 3u] = 0u;
    }
}

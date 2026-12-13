// RF-SWITCH: the plant pass's cull under FEED_LIFE (`life_feed::LifeCull`). Each lap the view
// sees gets the indices of the expansion's cells whose bounds can be in view, in the cells' own
// order, and the indirect draw over them. `rcore_plant_feed.wgsl`'s `lifeCellOf` reads them.
//
// A cell's bounds is every place `rcPlantVert` can put its vertices (`plant_cull.rs` has the
// bound): y and z in the cell, x about its swayed centre `c.x + 0.5 + tip * weight` by the
// larger of half a voxel and the drape cords' reach, widened by `margin`, then moved by the
// lap's offset. A bounds with all eight corners outside one clip plane is wholly off screen; so
// is a cell drawn at size 0 (`plantScale`), which the vertex shader drops too.
//
// Three dispatches, then `life_scan.wgsl` between the first two:
// - `cull_count`: reject whole 256-cell blocks per lap, then test their cells. Save the
//   per-cell lap masks and opacity bits, and write each lap's count of seen cells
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
    flatCull: u32,
    drawFlags: u32,
    glyphMask: u32,
    // FAR-COVER-2: the far level's handover (render pixels of a voxel's edge; 0: off), its
    // band and the render height (`plant_far_rule.wgsl`).
    farPx: f32,
    farBand: f32,
    farHeight: f32,
    // HORIZON: the focus's x and z, k, the flat radius (`horizon::Bend::row`; k 0 flat)
    bend: vec4<f32>,
    // NEAREST-COPY: the ring's width and depth (0 where z does not wrap), for `hiddenOn`.
    // z: number of fine plant commands before layer A. w: meadow wind strength.
    ring: vec4<f32>,
    // Render size in pixels (zero disables the test), parallel camera reach (zero
    // for perspective), and the plant shade's view-depth bias in voxels.
    depth: vec4<f32>,
}

// HORIZON: the box's floor as low as the bend draws any of it (the drop grows with ground
// distance from the focus: largest at the farthest ground corner).
fn bentLo(lo: vec3<f32>, hi: vec3<f32>) -> vec3<f32> {
    let dx = max(abs(lo.x - cp.bend.x), abs(hi.x - cp.bend.x));
    let dz = max(abs(lo.z - cp.bend.y), abs(hi.z - cp.bend.y));
    let e = max(sqrt(dx * dx + dz * dz) - cp.bend.w, 0.0);
    return vec3(lo.x, lo.y - cp.bend.z * e * e, lo.z);
}

@group(0) @binding(0) var<uniform> cp: CullParams;
@group(0) @binding(1) var<storage, read> cells: array<vec4<u32>>;
@group(0) @binding(2) var<storage, read> tips: array<f32>;
@group(0) @binding(3) var<storage, read> offsets: array<u32>;
@group(0) @binding(4) var<storage, read_write> counts: array<u32>;
@group(0) @binding(5) var<storage, read_write> list: array<u32>;
@group(0) @binding(6) var<storage, read_write> args: array<u32>;
// RF-SWITCH 4a: the slots the fine pass draws instead (ascending), then NEAREST-COPY each one's
// fine copy's x, then each one's z (f32 bits; an x of all ones: every copy), `hiddenOn`.
@group(0) @binding(7) var<storage, read> hidden: array<u32>;

@group(0) @binding(8) var<storage, read_write> masks: array<u32>;
// Seven lap bits, a 24-bit physical address (MAX_DRAWN_CELLS), one opacity
// bit. Larger views store just their lap mask and opacity in the same word.
const ADDRESS_LAPS = 7u;

// Integer bounds enclose the actual floating-point cell bounds, before the lap offset.
var<workgroup> low: array<atomic<i32>, 3>;
var<workgroup> high: array<atomic<i32>, 3>;
var<workgroup> unbounded: atomic<u32>;
var<workgroup> chunkSeen: array<u32, 16>;
var<workgroup> activeLaps: u32;
// Earliest eligible entry in this chunk at a hashed rest position. A collision
// only loses a rejection. The equality test below checks the original cell.
var<workgroup> witness: array<atomic<u32>, 256>;
@group(0) @binding(9) var<storage, read> drawKeys: array<u32>;
@group(0) @binding(10) var<storage, read> previousKeys: array<u32>;

// Colour table addressing matches LifeDrawParams and rowAt. An unresolved
// fade or a texture role that can have alpha always takes the original shader.
@group(0) @binding(11) var<uniform> table: vec4<u32>;
@group(0) @binding(12) var<storage, read> colourColumns: array<vec4<f32>>;
@group(0) @binding(13) var<storage, read> rowIndex: array<u32>;
var<workgroup> mixed: atomic<u32>;
var<workgroup> promotedLaps: array<u32, 128>;

fn certifiedOpaque(address: u32, c: vec4<u32>) -> bool {
    if (cp.glyphMask == 0u || (c.w & 0x40000000u) != 0u) { return false; }
    let key = drawKeys[address];
    if (key != previousKeys[address]) { return false; }
    var index = 0u;
    if (key < table.z) { index = rowIndex[key]; }
    if (index >= table.y) { index = 0u; }
    let base = (table.x + index) * 4u;
    let role = i32(colourColumns[base].w + 0.5);
    if (role == 2 || role == 3) { return false; }
    let part = (c.w >> 24u) & 7u;
    if (part < 1u || part > 3u) { return false; }
    var glyph = (c.w >> 27u) & 7u;
    if (part != 1u && any(colourColumns[base + 3u].xyz > vec3(0.0))) { glyph |= 4u; }
    return (cp.glyphMask & (1u << (part * 8u + glyph))) != 0u;
}

// FAR-COVER-2: this frame's far switch, the brick grid's width and height, a spare word, then
// per brick its far page plus one where the far level stands for its cells (`plant_far.wgsl`).
@group(0) @binding(14) var<storage, read> farBricks: array<u32>;

// plantGroups compares *every* plant supersample to coreDepth.r at the parent
// pixel. This is the resolved plant limit on both mesh and ray paths. The
// separate depth through vines in .g belongs to figures. Flag any such tile
// with the sign bit. Its magnitude stays the exact plant limit.
@group(0) @binding(15) var<storage, read> tileDepth: array<f32>;
@group(0) @binding(16) var<storage, read_write> tileOut: array<f32>;
@group(0) @binding(17) var coreDepth: texture_2d<f32>;
const TILE = 8u;
var<workgroup> tileRows: array<f32, 64>;

// Eight lanes reduce each 8x8 tile, one column per lane. Read a strip of
// eight tiles per group and repeat edge pixels to complete partial tiles.
@compute @workgroup_size(64)
fn depth_tiles(@builtin(workgroup_id) wg: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let size = textureDimensions(coreDepth);
    let width = (size.x + TILE - 1u) / TILE;
    let x = min(wg.x * 64u + li, size.x - 1u);
    var far = 0.0;
    var vine = false;
    for (var i = 0u; i < TILE; i++) {
        let y = min(wg.y * TILE + i, size.y - 1u);
        let z = textureLoad(coreDepth, vec2(x, y), 0).rg;
        far = max(far, select(1e30, z.x, z.x > 0.0));
        vine = vine || z.y != 0.0;
    }
    tileRows[li] = select(far, -far, vine);
    workgroupBarrier();
    let tile = wg.x * 8u + li;
    if (li < 8u && tile < width) {
        var limit = 0.0;
        var throughVine = false;
        for (var i = 0u; i < TILE; i++) {
            let row = tileRows[li * TILE + i];
            limit = max(limit, abs(row));
            throughVine = throughVine || row < 0.0;
        }
        tileOut[wg.y * width + tile] = select(limit, -limit, throughVine);
    }
}

// FAR-COVER-2: whether lap `j` draws cell `c` as part of its far block instead
// (`plant_far_rule.wgsl`, asked with `FAR_KEEP`). A drape cord never is.
fn farCovered(c: vec4<u32>, j: u32) -> bool {
    if (cp.farPx <= 0.0 || farBricks[0] == 0u) { return false; }
    if (((c.w >> 24u) & 7u) == 2u && ((c.w >> 30u) & 1u) != 0u) { return false; }
    let p = vec3<u32>(c.x & 4095u, (c.x >> 12u) & 1023u, c.x >> 22u);
    let brick = (p.x >> 3u) + farBricks[1] * ((p.y >> 3u) + farBricks[2] * (p.z >> 3u));
    if (4u + brick >= arrayLength(&farBricks) || farBricks[4u + brick] == 0u) { return false; }
    let corner = vec3<i32>(p & vec3(~1u));
    return farBlockGoes(cp.viewProj, cp.farHeight, cp.farPx, cp.farBand, corner, cp.laps[j].xyz, FAR_KEEP);
}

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

// Whether any of the bounds `lo..hi` can be in the view's clip volume.
fn inView(flatLo: vec3<f32>, hi: vec3<f32>) -> bool {
    let lo = bentLo(flatLo, hi);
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

// Where slot `plant` is in `hidden` (a binary search): `hiddenN` where it is not listed.
fn hiddenAt(plant: u32) -> u32 {
    var lo = 0u;
    var hi = cp.hiddenN;
    while (lo < hi) {
        let mid = (lo + hi) / 2u;
        let v = hidden[mid];

        if (v < plant) { lo = mid + 1u; } else { hi = mid; }
    }
    return select(cp.hiddenN, lo, lo < cp.hiddenN && hidden[lo] == plant);
}

// Whether the slot at `i` in `hidden` (`hiddenAt`) is drawn fine on every copy (a fine trial's
// plant).
fn hiddenEverywhere(i: u32) -> bool {
    return i < cp.hiddenN && hidden[cp.hiddenN + i] == 0xFFFFFFFFu;
}

// NEAREST-COPY: whether lap `j`'s copy of cell `c` is left out: its slot is drawn fine on every
// copy, or on the copy this one is (its cell within half a map of the fine copy's anchor: on x,
// and on z where the world wraps on z; `life_cull::HiddenPlant::hides`).
fn hiddenOn(c: vec4<u32>, j: u32) -> bool {
    return hiddenOnAt(hiddenAt(c.y & 0x7FFFFu), c, j);
}

// `hiddenOn` with the slot's place in `hidden` found (`hiddenAt`).
fn hiddenOnAt(i: u32, c: vec4<u32>, j: u32) -> bool {
    if (i >= cp.hiddenN) { return false; }
    let xw = hidden[cp.hiddenN + i];
    if (xw == 0xFFFFFFFFu) { return true; }
    let at = vec2(bitcast<f32>(xw), bitcast<f32>(hidden[2u * cp.hiddenN + i]));
    let p = vec2(f32(c.x & 4095u) + 0.5 + cp.laps[j].x, f32(c.x >> 22u) + 0.5 + cp.laps[j].z);
    let dv = p - at;
    let half = 0.5 * cp.ring.xy;
    let onX = dv.x >= -half.x && dv.x < half.x;
    let onZ = cp.ring.y <= 0.0 || (dv.y >= -half.y && dv.y < half.y);
    return onX && onZ;
}

struct Bounds {
    lo: vec3<f32>,
    hi: vec3<f32>,
    bounded: bool,
    centre: vec3<f32>,
}

// The original per-cell bound with this frame's live sway and cord reach. Unbounded
// tips stay visible. The chunk never uses integer conversion on an unbounded value.
fn cellBounds(c: vec4<u32>) -> Bounds {
    let plant = c.y & 0x7FFFFu;
    var bounds: Bounds;
    if (plant < cp.slotCap) {
        let tip = tips[plant];
        if (abs(tip) < 1.0e30) {
            let p = vec3<f32>(f32(c.x & 4095u), f32((c.x >> 12u) & 1023u), f32(c.x >> 22u));
            let w = f32(c.y >> 20u) / 4095.0;
            let cx = p.x + 0.5 + tip * w;
            let ex = max(cp.reach, 0.5) + cp.margin;
            bounds.lo = vec3(cx - ex, p.y - cp.margin, p.z - cp.margin);
            bounds.hi = vec3(cx + ex, p.y + 1.0 + cp.margin, p.z + 1.0 + cp.margin);
            bounds.bounded = true;
            bounds.centre = vec3(cx, p.y + 0.5, p.z + 0.5);
        }
    }
    return bounds;
}

// A swayed, full-size cell encloses every growth phase. Keep the wider drape
// cards and large projections on the ordinary raster path. A gap in any tile
// touched by this box keeps the cell, even on an edge between tiles.
fn behindTerrain(centre: vec3<f32>) -> bool {
    // Widen for rounding of the sway and lap sums. Bound the bend's drop over
    // this copy, before projecting the box, just as lifeCamClip lowers vertices.
    var radius = vec3(0.53125);
    var p = centre;
    if (cp.bend.z != 0.0) {
        let d = abs(centre.xz - cp.bend.xy);
        let near = max(length(max(d - radius.xz, vec2(0.0))) - cp.bend.w, 0.0);
        let far = max(length(d + radius.xz) - cp.bend.w, 0.0);
        let drop = cp.bend.z * vec2(near, far) * vec2(near, far);
        p.y -= (drop.x + drop.y) * 0.5;
        radius.y += abs(drop.y - drop.x) * 0.5;
    }
    // Independent extrema of the four homogeneous coordinates. Only divide
    // when the entire box is in front of the near plane.
    let mid = cp.viewProj * vec4(p, 1.0);
    let r = abs(cp.viewProj[0]) * radius.x + abs(cp.viewProj[1]) * radius.y + abs(cp.viewProj[2]) * radius.z;
    let lo = mid - r;
    let hi = mid + r;
    if (!(lo.w > 0.0 && lo.z > 0.0)) { return false; }
    let inv = 1.0 / vec2(lo.w, hi.w);
    let a = min(lo.xy * inv.x, lo.xy * inv.y);
    let b = max(hi.xy * inv.x, hi.xy * inv.y);
    // NDC y points up. Include a whole pixel of guard for raster snapping.
    let size = cp.depth.xy;
    let first = (vec2(a.x, -b.y) + 1.0) * (0.5 * size) - 1.0;
    let last = (vec2(b.x, -a.y) + 1.0) * (0.5 * size) + 1.0;
    let lowTile = vec2<u32>(clamp(first, vec2(0.0), size - 1.0)) / TILE;
    let highTile = vec2<u32>(clamp(last, vec2(0.0), size - 1.0)) / TILE;
    if (any(highTile > lowTile + 1u)) { return false; }
    let width = (u32(size.x) + TILE - 1u) / TILE;
    let rows = vec2(lowTile.y, highTile.y) * width;
    let top = max(abs(tileDepth[rows.x + lowTile.x]), abs(tileDepth[rows.x + highTile.x]));
    let bottom = max(abs(tileDepth[rows.y + lowTile.x]), abs(tileDepth[rows.y + highTile.x]));
    // lifeDepth measures w for perspective and z * reach for parallel.
    // Keep a guard for packed sample depth and depth-buffer ties (perspective
    // depth precision falls as z² for a fixed near plane).
    let z = select(lo.w, lo.z * cp.depth.z, cp.depth.z > 0.0);
    let guard = 0.125 + 0.000004 * z * z;
    return z > max(top, bottom) + cp.depth.w + guard;
}

fn seen(c: vec4<u32>, j: u32) -> bool {
    if (cullScale(c) <= 0.0 || hiddenOn(c, j) || farCovered(c, j)) { return false; }
    let bounds = cellBounds(c);
    return !bounds.bounded || inView(bounds.lo + cp.laps[j].xyz, bounds.hi + cp.laps[j].xyz);
}

// Bound each homogeneous component separately. For example every cell corner has
// x <= clipHi.x and w <= clipHi.w, so clipHi.x < -clipHi.w rejects the entire block.
// This remains conservative when x and w attain their extrema at different corners.
struct ChunkClip {
    seen: bool,
    depth: vec2<f32>,
}

fn projectChunk(flatLo: vec3<f32>, hi: vec3<f32>) -> ChunkClip {
    let lo = bentLo(flatLo, hi);
    var clipLo = vec4(3.4028234e38);
    var clipHi = -clipLo;
    for (var i = 0u; i < 8u; i++) {
        let p = select(lo, hi, (vec3(i) & vec3(1u, 2u, 4u)) != vec3(0u));
        let clip = cp.viewProj * vec4(p, 1.0);
        clipLo = min(clipLo, clip);
        clipHi = max(clipHi, clip);
    }
    let seen = !(clipHi.x < -clipHi.w || clipLo.x > clipHi.w ||
                 clipHi.y < -clipHi.w || clipLo.y > clipHi.w ||
                 clipHi.z < 0.0 || clipLo.z > clipHi.w);
    var depth = vec2(0.0, 1.0);
    if (clipLo.w > 0.0 && clipLo.z > 0.0) {
        // Independent extrema also enclose z/w. Widen before comparing blocks,
        // including for the depth attachment's interpolation/rounding.
        depth = vec2(clipLo.z / clipHi.w - 0.0001, clipHi.z / clipLo.w + 0.0001);
    }
    return ChunkClip(seen, depth);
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

// Coincident boxes with identical material and motion raster identical holes and
// edges. Strict less-depth preserves the earlier instance's picked slot in main.
fn sameCoverage(i: u32, j: u32, c: vec4<u32>) -> bool {
    let other = cells[j];
    if (c.x != other.x || c.z != other.z || c.w != other.w ||
        (c.y >> 19u) != (other.y >> 19u) || drawKeys[i] != drawKeys[j] ||
        previousKeys[i] != previousKeys[j]) { return false; }
    let a = c.y & 0x7ffffu;
    let b = other.y & 0x7ffffu;
    if (a == b) { return true; }
    // A different slot can have a different captured colour during a retarget.
    return drawKeys[i] == previousKeys[i] && tips[a] == tips[b] &&
        tips[2u * cp.slotCap + a] == tips[2u * cp.slotCap + b];
}

@compute @workgroup_size(256)
fn cull_count(@builtin(workgroup_id) wg: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let b = wg.x;
    if (li < CULL_LAPS) { atomicStore(&sums[li], 0u); }
    if (li < 3u) {
        atomicStore(&low[li], 2147483647);
        atomicStore(&high[li], -2147483647);
    }
    if (li == 0u) { atomicStore(&unbounded, 0u); atomicStore(&mixed, 0u); }
    atomicStore(&witness[li], 256u);
    workgroupBarrier();
    var c: vec4<u32>;
    var address = 0u;
    let live = cellOf(b, li, &c, &address);
    if (cp.flatCull != 0u) {
        for (var j = 0u; j < cp.nLaps; j++) {
            if (live && seen(c, j)) { atomicAdd(&sums[j], 1u); }
        }
    } else {
        // NEAREST-COPY: a plant drawn fine on one copy keeps its cells on the other laps
        // (`hiddenOn` below), but is no witness: on its fine copy's lap it is not drawn.
        let hiddenIndex = select(cp.hiddenN, hiddenAt(c.y & 0x7FFFFu), live);
        let eligible = live && !(cullScale(c) <= 0.0) && !hiddenEverywhere(hiddenIndex);
        let witnessed = eligible && hiddenIndex >= cp.hiddenN;
        let opaque = eligible && certifiedOpaque(address, c);
        if (eligible && !opaque) { atomicOr(&mixed, 1u); }
        let bucket = ((c.x ^ (c.x >> 11u)) * 2654435761u) >> 24u;
        if (witnessed && (cp.drawFlags & 4u) != 0u) { atomicMin(&witness[bucket], li); }
        tmp[li] = address;
        var bounds: Bounds;
        if (eligible) {
            bounds = cellBounds(c);
            // Below 2^23 both rounded endpoints are representable as integers and f32s.
            if (bounds.bounded && all(abs(bounds.lo) < vec3(8388608.0)) && all(abs(bounds.hi) < vec3(8388608.0))) {
                for (var k = 0u; k < 3u; k++) {
                    atomicMin(&low[k], i32(floor(bounds.lo[k])));
                    atomicMax(&high[k], i32(ceil(bounds.hi[k])));
                }
            } else { atomicStore(&unbounded, 1u); }
        }
        workgroupBarrier();
        if (li < cp.nLaps) {
            let lo = vec3<f32>(f32(atomicLoad(&low[0])), f32(atomicLoad(&low[1])), f32(atomicLoad(&low[2])));
            let hi = vec3<f32>(f32(atomicLoad(&high[0])), f32(atomicLoad(&high[1])), f32(atomicLoad(&high[2])));
            let off = cp.laps[li].xyz;
            var chunk = ChunkClip(true, vec2(0.0, 1.0));
            if (atomicLoad(&unbounded) == 0u) {
                if (lo.x <= hi.x) { chunk = projectChunk(lo + off, hi + off); }
                else { chunk.seen = false; }
            }
            chunkSeen[li] = u32(chunk.seen);
            if ((cp.drawFlags & 2u) != 0u) {
                let n = cp.nLaps * cp.blocks;
                let k = li * cp.blocks + b;
                counts[n + 1u + k] = bitcast<u32>(chunk.depth.x);
                counts[2u * n + 1u + k] = bitcast<u32>(chunk.depth.y) | (u32(atomicLoad(&mixed) == 0u) << 31u);
            }
        }
        workgroupBarrier();
        let first = atomicLoad(&witness[bucket]);
        var covered = false;
        if (eligible && first < li) { covered = sameCoverage(address, tmp[first], c); }
        // tmp changes from physical addresses to lap masks below.
        workgroupBarrier();
        var mask = 0u;
        for (var j = 0u; j < cp.nLaps; j++) {
            let off = cp.laps[j].xyz;
            if (eligible && !covered && chunkSeen[j] != 0u && (!bounds.bounded || inView(bounds.lo + off, bounds.hi + off)) && !farCovered(c, j) && !hiddenOnAt(hiddenIndex, c, j)) {
                if (cp.depth.x > 0.0 && bounds.bounded && (c.w & 0x40000000u) == 0u && behindTerrain(bounds.centre + off)) { continue; }
                mask |= 1u << j;
                atomicAdd(&sums[j], 1u);
            }
        }
        let packed = select(0u, address << ADDRESS_LAPS, cp.nLaps <= ADDRESS_LAPS);
        masks[b * 256u + li] = mask | packed | (u32(opaque) << 31u);
    }
    workgroupBarrier();
    if (li < cp.nLaps) { counts[li * cp.blocks + b] = atomicLoad(&sums[li]); }
}

// Sort short runs of adjacent nonempty chunks. A chunk only moves past a chunk
// entirely farther away. Overlapping intervals keep their original relative order,
// including coincident plant faces belonging to different picked slots.
@compute @workgroup_size(32)
fn order_chunks(@builtin(global_invocation_id) id: vec3<u32>) {
    let begin = id.x * 16u;
    if (begin >= cp.blocks) { return; }
    let n = cp.nLaps * cp.blocks;
    let base = id.y * cp.blocks;
    var order: array<u32, 16>;
    var used = 0u;
    for (var b = begin; b < min(begin + 16u, cp.blocks); b++) {
        let k = base + b;
        if (counts[k] == counts[k + 1u]) { continue; }
        let upper = counts[2u * n + 1u + k];
        let far = bitcast<f32>(upper & 0x7fffffffu);
        let near = bitcast<f32>(counts[n + 1u + k]);
        var j = used;
        while (j > 0u) {
            let prev = order[j - 1u];
            let previous = counts[2u * n + 1u + prev];
            let inFront = far < bitcast<f32>(counts[n + 1u + prev]);
            let behind = near > bitcast<f32>(previous & 0x7fffffffu);
            let opaque = (upper >> 31u) > (previous >> 31u);
            if (!(inFront || (behind && opaque)) || (previous >> 31u) > (upper >> 31u)) { break; }
            order[j] = prev;
            j--;
        }
        order[j] = k;
        used++;
    }
    var start = counts[base + begin];
    for (var i = 0u; i < used; i++) {
        let k = order[i];
        counts[n + 1u + k] = start;
        start += counts[k + 1u] - counts[k];
    }
}

@compute @workgroup_size(256)
fn cull_write(@builtin(workgroup_id) wg: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let b = wg.x;
    // The scan put the grand total at `counts[nLaps * blocks]`: lap j's cells end where lap
    // j + 1's begin. RF-VRAM: past the list's room, no list: every lap draws every cell.
    let fits = counts[cp.nLaps * cp.blocks] <= cp.listCap;
    if (li == 0u) {
        var laps = 0u;
        for (var j = 0u; j < cp.nLaps; j++) {
            let k = j * cp.blocks + b;
            if (fits && counts[k + 1u] > counts[k]) { laps |= 1u << j; }
        }
        activeLaps = laps;
    }
    let laps = workgroupUniformLoad(&activeLaps);
    // Even when copies together overflow, one word per live cell always fits.
    // Preserve the draw sizes and ALL_CELLS headers. Mark the list suffix so
    // lifeCellOf can reject unlisted copies before touching their geometry.
    if (!fits && cp.depth.x > 0.0 && cp.listCap > 0u) {
        let i = b * 256u + li;
        if (i < offsets[cp.slots]) { list[CULL_LAPS + i] = masks[i]; }
        if (i == 0u) { list[arrayLength(&list) - 1u] = 0x80000000u | cp.nLaps; }
    }
    if (cp.flatCull != 0u) {
        var c: vec4<u32>;
        var address = 0u;
        let live = cellOf(b, li, &c, &address);
        for (var j = 0u; j < cp.nLaps; j++) {
            let v = u32(live && seen(c, j));
            let at = inclusive(li, v) - v;
            if (v != 0u && fits) { list[CULL_LAPS + counts[j * cp.blocks + b] + at] = address; }
        }
    } else if (laps != 0u) {
        let bits = masks[b * 256u + li];
        let mask = bits & ((1u << cp.nLaps) - 1u);
        var address = 0u;
        if (cp.nLaps <= ADDRESS_LAPS) { address = (bits & 0x7fffffffu) >> ADDRESS_LAPS; }
        else if (mask != 0u) { address = liveCell(b * 256u + li, cp.slotCap); }
        // Within each pair, promote a solid cell only across a cutout whose
        // entire depth interval is separate. Overlapping boxes keep the pick tie.
        tmp[li] = address;
        workgroupBarrier();
        if ((li & 1u) == 0u) {
            var promote = 0u;
            let next = masks[b * 256u + li + 1u];
            let both = mask & next & 65535u;
            if ((cp.drawFlags & 2u) != 0u && both != 0u && bits >> 31u == 0u && next >> 31u != 0u) {
                let a = cellBounds(cells[address]);
                let z = cellBounds(cells[tmp[li + 1u]]);
                for (var j = 0u; j < cp.nLaps; j++) {
                    if ((both & (1u << j)) != 0u && a.bounded && z.bounded) {
                        let off = cp.laps[j].xyz;
                        let x = projectChunk(a.lo + off, a.hi + off).depth;
                        let y = projectChunk(z.lo + off, z.hi + off).depth;
                        if (x.y < y.x || y.y < x.x) { promote |= 1u << j; }
                    }
                }
            }
            promotedLaps[li / 2u] = promote;
        }
        workgroupBarrier();
        let swaps = promotedLaps[li / 2u];
        for (var j = 0u; j < cp.nLaps; j++) {
            if ((laps & (1u << j)) != 0u) {
                let v = (mask >> j) & 1u;
                let at = inclusive(li, v) - v;
                if (v != 0u) {
                    var k = j * cp.blocks + b;
                    if ((cp.drawFlags & 2u) != 0u) { k += cp.nLaps * cp.blocks + 1u; }
                    var dest = at;
                    if ((swaps & (1u << j)) != 0u) { dest = select(at - 1u, at + 1u, (li & 1u) == 0u); }
                    list[CULL_LAPS + counts[k] + dest] = address | (bits & 0x80000000u);
                }
            }
        }
    }
    if (b == 0u && li < cp.nLaps) {
        let first = counts[li * cp.blocks];
        let end = counts[(li + 1u) * cp.blocks];
        list[li] = select(ALL_CELLS, CULL_LAPS + first, fits);
        args[li * 4u] = select(36u, 18u, (cp.drawFlags & 1u) != 0u);
        args[li * 4u + 1u] = select(offsets[cp.slots], end - first, fits);
        // Vertex indices 36..54 select camera-facing faces; indices 0..36 draw all six.
        args[li * 4u + 2u] = select(0u, 36u, (cp.drawFlags & 1u) != 0u);
        args[li * 4u + 3u] = 0u;
        if ((cp.drawFlags & 8u) != 0u) {
            let at = 4u * CULL_LAPS + 5u * li;
            args[at] = args[li * 4u];
            args[at + 1u] = args[li * 4u + 1u];
            args[at + 2u] = 0u;
            args[at + 3u] = args[li * 4u + 2u]; // base vertex selects three or six faces
            args[at + 4u] = 0u;
        }
    }
}

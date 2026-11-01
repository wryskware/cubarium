// RF-LIFE: plants as instances (`cubarium_gpu::wgpu_backend::life_feed`). Every live
// instance's shape is voxelised with the CPU's own stamping rule, ported from
// `cubarium::voxel::model::each_plant_cell` and `keeps` and from `Stands::stamp_model`'s
// per-cell colour key:
// - each cell turned by the instance's quarter about its anchor (`model::turn`);
// - x wraps; z wraps on a torus and is dropped past a ring's wall; y outside the world is
//   dropped;
// - a foliage or drape cell of layer i is kept iff `keeps(stand id, unturned offset, i,
//   fill[i])`, the same 64-bit hash, emulated in u32 pairs;
// - cells inside solid terrain are NOT dropped (the compose and the plant pass ignore them).
//
// Entry points, in the order `LifeFeed::record_expand` records them:
// - `scatter`: the frame's changed records into their slots;
// - `dirty_or`: the bricks of changed instances' old and new boxes into RF-WORLD's dirty bits;
// - `count`: each slot's kept cells, and each brick's life cells (atomic);
// - (`life_scan.wgsl` turns both counts into offsets);
// - `write`: each kept cell into the plant pass's cell list (`plants::pack_cell` words) and
//   its colour key, and into its brick's bin.

struct Params {
    width: u32,
    height: u32,
    depth: u32,
    wrap_z: u32,
    // Bricks along x and y, and in all.
    bw: u32,
    bh: u32,
    bricks: u32,
    // Slots the passes walk (one past the highest slot ever written).
    slots: u32,
    // `ModelKey::index`'s radices and named materials (`KeyLayout`).
    materials: u32,
    bands: u32,
    wilt_levels: u32,
    warm: u32,
    lip_material: u32,
    // `PlantConfig::bend_exponent`: a cell's share of its plant's sway.
    bend: f32,
    // Records in `upserts`; bricks in `brickList`.
    upserts: u32,
    listed: u32,
    // Shape headers before the first cell in `lib`.
    shapes: u32,
    _pad0: u32,
    _pad1: u32,
    _pad2: u32,
}

// `GpuInstance`, 128 bytes.
struct Instance {
    slot: u32,
    id_lo: u32,
    id_hi: u32,
    anchor: u32,
    shape: u32,
    prev_shape: u32,
    bits: u32,
    look: u32,
    fill: array<u32, 4>,
    prev_fill: array<u32, 4>,
    accent: u32,
    prev_accent: u32,
    t0: f32,
    site: u32,
    wind: array<f32, 3>,
    emit: u32,
    discs: array<vec2<u32>, 4>,
}

@group(0) @binding(0) var<uniform> p: Params;
@group(0) @binding(1) var<storage, read_write> instances: array<Instance>;
@group(0) @binding(2) var<storage, read> upserts: array<Instance>;
// Shape headers (first cell, count, top, fruit ramp), then shape cells.
@group(0) @binding(3) var<storage, read> lib: array<vec4<u32>>;
// Per slot: its kept cells, then (scanned) its first cell; [slots] is the total.
@group(0) @binding(4) var<storage, read_write> offsets: array<u32>;
@group(0) @binding(5) var<storage, read_write> outCells: array<vec4<u32>>;
@group(0) @binding(6) var<storage, read_write> outKeys: array<u32>;
// Per brick: its life cells, then (scanned) its first bin cell; [bricks] is the total; then
// `bricks` cursors the write pass fills its bins with.
@group(0) @binding(7) var<storage, read_write> bins: array<atomic<u32>>;
@group(0) @binding(8) var<storage, read_write> binCells: array<vec4<u32>>;
@group(0) @binding(9) var<storage, read> brickList: array<u32>;
@group(0) @binding(10) var<storage, read_write> dirty: array<atomic<u32>>;

// Workgroups a dispatch row holds (the portable per-dimension limit), and the group size.
const ROW: u32 = 65535u;
const WG: u32 = 64u;

const ALIVE: u32 = 4u;
// A fill that keeps every cell (`fill_q24(1.0)`).
const FULL: u32 = 16777216u;
const NO_TAG: u32 = 0xFFu;
// `model::FRUIT_LAYER`.
const FRUIT_LAYER: u32 = 0xFFu;
// `voxel::PART_*`.
const PART_TRUNK: u32 = 1u;
const PART_CROWN: u32 = 2u;
const PART_HEART: u32 = 3u;
// Bin priority of a live plant cell (§5.3).
const PRIORITY_PLANT: u32 = 1u;

// --- the thinning hash, 64-bit in u32 pairs (x low, y high) ---------------------------

fn mul32(a: u32, b: u32) -> vec2<u32> {
    let a0 = a & 0xFFFFu;
    let a1 = a >> 16u;
    let b0 = b & 0xFFFFu;
    let b1 = b >> 16u;
    let p00 = a0 * b0;
    let p01 = a0 * b1;
    let p10 = a1 * b0;
    let p11 = a1 * b1;
    let mid = (p00 >> 16u) + (p01 & 0xFFFFu) + (p10 & 0xFFFFu);
    return vec2<u32>((p00 & 0xFFFFu) | (mid << 16u), p11 + (p01 >> 16u) + (p10 >> 16u) + (mid >> 16u));
}

fn mul64(a: vec2<u32>, b: vec2<u32>) -> vec2<u32> {
    let q = mul32(a.x, b.x);
    return vec2<u32>(q.x, q.y + a.x * b.y + a.y * b.x);
}

// `a >> n` for 0 < n < 32.
fn shr64(a: vec2<u32>, n: u32) -> vec2<u32> {
    return vec2<u32>((a.x >> n) | (a.y << (32u - n)), a.y >> n);
}

// `model::mix64` (splitmix64's finaliser).
fn mix64(z0: vec2<u32>) -> vec2<u32> {
    var z = z0;
    z = mul64(z ^ shr64(z, 30u), vec2<u32>(0x1CE4E5B9u, 0xBF58476Du));
    z = mul64(z ^ shr64(z, 27u), vec2<u32>(0x133111EBu, 0x94D049BBu));
    return z ^ shr64(z, 31u);
}

// `model::keep_threshold` as its 24 bits: `idmix` is `mix64(stand id)`.
fn threshold(idmix: vec2<u32>, off: vec3<i32>, layer: u32) -> u32 {
    let key = vec2<u32>(
        (bitcast<u32>(off.x) & 0xFFFFu) | ((bitcast<u32>(off.y) & 0xFFFFu) << 16u),
        (bitcast<u32>(off.z) & 0xFFFFu) | (layer << 16u),
    );
    return mix64(idmix ^ key).y >> 8u;
}

// `model::keeps` with the fraction as `fill_q24`: exact.
fn keeps(idmix: vec2<u32>, off: vec3<i32>, layer: u32, q: u32) -> bool {
    return q != 0u && threshold(idmix, off, layer) < q;
}

// --- shapes -----------------------------------------------------------------------------

fn sext(v: u32, bits: u32) -> i32 {
    let s = 32u - bits;
    return bitcast<i32>(v << s) >> s;
}

// A shape cell's unturned offset: dx 10 bits, dy 12, dz 10, each signed.
fn offsetOf(c: vec4<u32>) -> vec3<i32> {
    return vec3<i32>(sext(c.x & 0x3FFu, 10u), sext((c.x >> 10u) & 0xFFFu, 12u), sext(c.x >> 22u, 10u));
}

fn turn(q: u32, dx: i32, dz: i32) -> vec2<i32> {
    switch q & 3u {
        case 0u: { return vec2<i32>(dx, dz); }
        case 1u: { return vec2<i32>(dz, -dx); }
        case 2u: { return vec2<i32>(-dx, -dz); }
        default: { return vec2<i32>(-dz, dx); }
    }
}

fn remEuclid(v: i32, n: u32) -> u32 {
    let m = i32(n);
    return u32(((v % m) + m) % m);
}

// The world cell of a shape cell at `off`, or x = 0xFFFFFFFF where it falls outside.
fn place(anchor: u32, quarter: u32, off: vec3<i32>) -> vec3<u32> {
    let t = turn(quarter, off.x, off.z);
    let y = i32((anchor >> 12u) & 1023u) + off.y;
    var z = i32(anchor >> 22u) + t.y;
    if (y < 0 || y >= i32(p.height)) {
        return vec3<u32>(0xFFFFFFFFu, 0u, 0u);
    }
    if (z < 0 || z >= i32(p.depth)) {
        if (p.wrap_z == 0u) {
            return vec3<u32>(0xFFFFFFFFu, 0u, 0u);
        }
        z = i32(remEuclid(z, p.depth));
    }
    let x = remEuclid(i32(anchor & 4095u) + t.x, p.width);
    return vec3<u32>(x, u32(y), u32(z));
}

// Whether a cell of tag byte `tag` survives the instance's foliage thinning.
fn kept(inst: Instance, idmix: vec2<u32>, tag: u32, off: vec3<i32>) -> bool {
    let kind = tag >> 4u;
    if (kind != 1u && kind != 2u) {
        return true;
    }
    let layer = tag & 15u;
    var q = FULL;
    if (layer < 4u) {
        q = inst.fill[layer];
    }
    return keeps(idmix, off, layer, q);
}

// `colours::band`, in integers: `round(clamp(dy, 0, top) · (bands − 1) / top)`, halves up.
fn bandOf(dy: i32, top: i32) -> u32 {
    if (top <= 0) {
        return p.bands - 1u;
    }
    let c = u32(clamp(dy, 0, top));
    let t = u32(top);
    return (2u * c * (p.bands - 1u) + t) / (2u * t);
}

// A cell's part (`PART_*`) and its `ModelKey::index`, as `Stands::stamp_model` builds them.
struct Keyed {
    part: u32,
    key: u32,
}

fn keyOf(inst: Instance, idmix: vec2<u32>, tag: u32, material: u32, off: vec3<i32>, top: i32, ramp: u32) -> Keyed {
    let kind = tag >> 4u;
    let look = inst.look;
    let wilt = look & 15u;
    let lip = (look >> 4u) & 3u;
    let cured = (look >> 6u) & 1u;
    let cropRipe = (look >> 7u) & 1u;
    var kindClass = 0u;
    var band = 0u;
    var tint = 0u;
    var ripe = 1u;
    var part = PART_CROWN;
    switch kind {
        case 0u: {
            band = bandOf(off.y, top);
            part = PART_TRUNK;
        }
        case 1u, 2u: {
            kindClass = kind;
            band = bandOf(off.y, top);
            tint = select(wilt, 0u, cured != 0u);
        }
        case 3u: {
            kindClass = 3u;
            band = bandOf(off.y, top);
            part = PART_HEART;
            ripe = select(0u, 1u, material != p.warm || keeps(idmix, off, FRUIT_LAYER, inst.accent));
        }
        case 4u: {
            // Fallen: that layer's foliage at the top of its ramp.
            kindClass = 1u;
            band = p.bands - 1u;
            tint = select(wilt, 0u, cured != 0u);
        }
        default: {
            // A fruit plate: its band up the fruit's own ramp, never wilted.
            kindClass = 4u;
            let base = sext(ramp & 0xFFFFu, 16u);
            band = bandOf(off.y - base, sext(ramp >> 16u, 16u) - base);
            ripe = cropRipe;
        }
    }
    let lipKey = select(0u, lip, kindClass == 1u && material == p.lip_material);
    let curedKey = select(0u, cured, part == PART_CROWN && kind != 5u);
    let heart = select(0u, 1u, part == PART_HEART);
    var i = ((inst.bits >> 8u) & 0xFFu) * 5u + kindClass;
    i = i * p.materials + min(material, p.materials - 1u);
    i = i * p.bands + min(band, p.bands - 1u);
    i = i * p.wilt_levels + min(tint, p.wilt_levels - 1u);
    i = ((i * 4u + heart * 2u + ripe) * 3u + lipKey) * 2u + curedKey;
    return Keyed(part, i);
}

// The unturned neighbour slot (0 +x, 1 −x, 2 +z, 3 −z) that lies at world x + 1 (or x − 1
// when `minus`) for a model turned `quarter`.
fn worldSide(quarter: u32, minus: bool) -> u32 {
    var s = array<u32, 4>(0u, 2u, 1u, 3u);
    var m = array<u32, 4>(1u, 3u, 0u, 2u);
    if (minus) {
        return m[quarter & 3u];
    }
    return s[quarter & 3u];
}

fn sideStep(side: u32) -> vec3<i32> {
    switch side {
        case 0u: { return vec3<i32>(1, 0, 0); }
        case 1u: { return vec3<i32>(-1, 0, 0); }
        case 2u: { return vec3<i32>(0, 0, 1); }
        default: { return vec3<i32>(0, 0, -1); }
    }
}

// Whether the crown goes on across the world-x side of a cell (`Stands::crown_continues`,
// within the instance): the shape holds a kept neighbour there of the same key.
fn continues(inst: Instance, idmix: vec2<u32>, c: vec4<u32>, off: vec3<i32>, side: u32, own: u32, top: i32, ramp: u32) -> bool {
    let tag = (c.z >> (8u * side)) & 0xFFu;
    if (tag == NO_TAG || (tag >> 4u) == 0u) {
        return false;
    }
    let n = off + sideStep(side);
    if (!kept(inst, idmix, tag, n)) {
        return false;
    }
    let material = (c.w >> (8u * side)) & 0xFFu;
    return keyOf(inst, idmix, tag, material, n, top, ramp).key == own;
}

// `PlantConfig::weight` at a height `h` (a face's, between cells) over the root.
fn weightAt(h: f32, top: i32) -> f32 {
    if (h <= 0.0 || top <= 0) {
        return 0.0;
    }
    return pow(min(h, f32(top)) / f32(top), max(p.bend, 0.0));
}

fn q12(w: f32) -> u32 {
    return u32(round(clamp(w, 0.0, 1.0) * 4095.0));
}

fn slotOf(wg: vec3<u32>, li: u32) -> u32 {
    return (wg.y * ROW + wg.x) * WG + li;
}

// --- passes -----------------------------------------------------------------------------

@compute @workgroup_size(64)
fn scatter(@builtin(workgroup_id) wg: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let i = slotOf(wg, li);
    if (i >= p.upserts) {
        return;
    }
    let r = upserts[i];
    if (r.slot < arrayLength(&instances)) {
        instances[r.slot] = r;
    }
}

@compute @workgroup_size(64)
fn dirty_or(@builtin(workgroup_id) wg: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let i = slotOf(wg, li);
    if (i >= p.listed) {
        return;
    }
    let b = brickList[i];
    atomicOr(&dirty[b >> 5u], 1u << (b & 31u));
}

fn brickOf(cell: vec3<u32>) -> u32 {
    return (cell.x >> 3u) + p.bw * ((cell.y >> 3u) + p.bh * (cell.z >> 3u));
}

@compute @workgroup_size(64)
fn count(@builtin(workgroup_id) wg: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let s = slotOf(wg, li);
    if (s >= p.slots) {
        return;
    }
    let inst = instances[s];
    var n = 0u;
    if ((inst.bits & ALIVE) != 0u && inst.shape < p.shapes) {
        let head = lib[inst.shape];
        let idmix = mix64(vec2<u32>(inst.id_lo, inst.id_hi));
        let quarter = inst.bits & 3u;
        for (var k = 0u; k < head.y; k += 1u) {
            let c = lib[p.shapes + head.x + k];
            let off = offsetOf(c);
            let cell = place(inst.anchor, quarter, off);
            if (cell.x == 0xFFFFFFFFu || !kept(inst, idmix, c.y & 0xFFu, off)) {
                continue;
            }
            n += 1u;
            atomicAdd(&bins[brickOf(cell)], 1u);
        }
    }
    offsets[s] = n;
}

@compute @workgroup_size(64)
fn write(@builtin(workgroup_id) wg: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let s = slotOf(wg, li);
    if (s >= p.slots) {
        return;
    }
    let inst = instances[s];
    if ((inst.bits & ALIVE) == 0u || inst.shape >= p.shapes) {
        return;
    }
    let head = lib[inst.shape];
    let top = bitcast<i32>(head.z);
    let ramp = head.w;
    let idmix = mix64(vec2<u32>(inst.id_lo, inst.id_hi));
    let quarter = inst.bits & 3u;
    let settled = bitcast<u32>(f32(-1.0e30));
    var at = offsets[s];
    let cap = arrayLength(&outCells);
    let binCap = arrayLength(&binCells);
    for (var k = 0u; k < head.y; k += 1u) {
        let c = lib[p.shapes + head.x + k];
        let off = offsetOf(c);
        let cell = place(inst.anchor, quarter, off);
        let tag = c.y & 0xFFu;
        if (cell.x == 0xFFFFFFFFu || !kept(inst, idmix, tag, off)) {
            continue;
        }
        let material = (c.y >> 8u) & 0xFFu;
        let keyed = keyOf(inst, idmix, tag, material, off, top, ramp);
        // Crown edges (`appearance::plant_glyph`): bit 0 open toward −x, bit 1 toward +x.
        var glyph = 0u;
        if (keyed.part != PART_TRUNK) {
            if (!continues(inst, idmix, c, off, worldSide(quarter, true), keyed.key, top, ramp)) {
                glyph |= 1u;
            }
            if (!continues(inst, idmix, c, off, worldSide(quarter, false), keyed.key, top, ramp)) {
                glyph |= 2u;
            }
        }
        let h = f32(off.y);
        let drape = select(0u, 1u, (tag >> 4u) == 2u);
        if (at < cap) {
            outCells[at] = vec4<u32>(
                cell.x | (cell.y << 12u) | (cell.z << 22u),
                (s & 0x7FFFFu) | (q12(weightAt(h, top)) << 20u),
                settled,
                (1u << 31u) | (drape << 30u) | (q12(weightAt(h + 0.5, top)) << 12u) | q12(weightAt(h - 0.5, top)),
            );
            outKeys[at] = keyed.key;
        }
        let brick = brickOf(cell);
        let b = atomicLoad(&bins[brick]) + atomicAdd(&bins[p.bricks + 1u + brick], 1u);
        if (b < binCap) {
            let local = (cell.x & 7u) | ((cell.y & 7u) << 3u) | ((cell.z & 7u) << 6u);
            binCells[b] = vec4<u32>(
                local | (PRIORITY_PLANT << 9u) | ((s & 0xFFFFFu) << 12u),
                keyed.part | (glyph << 3u),
                at,
                0u,
            );
        }
        at += 1u;
    }
}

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
// - `write`: changed stands into retained cell ranges, including original motion;
// - `rekey`: colour references for appearance edits;
// - `finish_count`: publish the live total from the slot count tree;
// - `reset_pages`, `gather_page`, `claim_voxels`: rebuild and resolve the affected pages.
// `capture` runs before `scatter` when a record retargets a running fade (below); the
// emitter table's `emit_extras`, `emit_plants` and `emit_finish` run from
// `LifeFeed::record_emit_table`, after an expansion.
//
// **Lifecycle** (checkpoint 2, plan §2.5): an instance carries its previous state beside its
// current one and `t0`, when the change began. A cell the current state keeps and the
// previous did not arrives; one the previous kept and the current does not leaves (drawn
// from the previous state, binned at priority 2); each starts at its grow rank's moment in
// the window after `t0` (`PlantTracker::moment`). A cell both keep stays, its colour fading
// from the previous state's key to the current's (`life_colour.wgsl`). A `LEAVING` instance
// draws every previous cell leaving; a settled one draws its current cells as they stand.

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
    // `LifeTiming`: the window a change's cells start in (`fade_s − grow_s`), and the share
    // of each cell's moment drawn at random rather than by its grow rank.
    window: f32,
    jitter: f32,
    // `LifeTiming::colour_fade_s`; the slot capacity (each slot's captured rows' start plus
    // one is `offsets[slot_cap + 1 + slot]`); the colour table's place in `rows`, its rows
    // and the keys `rowOf` maps (`life_rows.wgsl`'s `RowView`); the capture jobs.
    colour_fade: f32,
    slot_cap: u32,
    row_base: u32,
    rows_len: u32,
    keys_len: u32,
    captures: u32,
    // `LifeTiming::grow_s`: how long one cell takes to arrive or leave.
    grow: f32,
    _pad1: u32,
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
@group(0) @binding(4) var<storage, read_write> offsets: array<atomic<u32>>;
@group(0) @binding(5) var<storage, read_write> outCells: array<vec4<u32>>;
@group(0) @binding(6) var<storage, read_write> outKeys: array<u32>;
// Per brick: its life cells, then (scanned) its first bin cell; [bricks] is the total; then
// `bricks` cursors the write pass fills its bins with.
@group(0) @binding(7) var<storage, read_write> bins: array<atomic<u32>>;
@group(0) @binding(8) var<storage, read_write> binCells: array<vec4<u32>>;
@group(0) @binding(9) var<storage, read> brickList: array<u32>;
@group(0) @binding(10) var<storage, read_write> dirty: array<atomic<u32>>;
// Each cell's `ModelKey` index in the state it fades from (its own key when it does not),
// or `FROM_BIT` | the index of its captured row (`capture`).
@group(0) @binding(11) var<storage, read_write> outPrevKeys: array<u32>;
// `record_emit_table`'s clock and table.
@group(0) @binding(12) var<uniform> ep: EmitParams;
// The changing slots `emit_plants` walks.
@group(0) @binding(13) var<storage, read> emitJobs: array<u32>;
// Fade captures: (slot, the old captured rows' start plus one or 0, the new start, the
// retarget's moment as f32 bits). `capture` binds each job's new record at `upserts[job]`.
@group(0) @binding(14) var<storage, read> captureJobs: array<vec4<u32>>;
// The emitter table (`voxel::emit_table`'s entries: key, rg, b·on, word) and its scratch
// (per entry: left and right edge as 256 − code, the size code, the host's word ^ 1 << 31).
@group(0) @binding(15) var<storage, read_write> table: array<atomic<u32>>;
@group(0) @binding(16) var<storage, read_write> side: array<atomic<u32>>;
// The host's entries (vine fades, eased mark emitters), one per cell, as `emit_table` packs
// them.
@group(0) @binding(17) var<storage, read> extras: array<vec4<u32>>;
// The colour table (`life_rows.wgsl`): `capture` writes the fade starts into `rows`.
@group(0) @binding(18) var<storage, read> rowOf: array<u32>;
@group(0) @binding(19) var<storage, read_write> rows: array<Row>;
// RF-OUTLINE: per cell (parallel to `outCells`), its crown edges over the claimed world
// (bits 0-1, `crown_edges`) and which neighbours across world x show an edge toward it that
// it fades (bit 2: the voxel at x - 1, bit 3: at x + 1; `emit_edges`).
@group(0) @binding(20) var<storage, read_write> edges: array<u32>;
// RF-OUTLINE: RF-WORLD's terrain lane and its solid codes (`canopy_build.wgsl`'s `CrownMask`,
// the same buffer): the CPU stamp holds no cell inside solid terrain, so a winner there
// closes no edge. `on == 0`: no lane bound, nothing is solid.
struct EdgeMask {
    on: u32,
    w: u32,
    h: u32,
    _pad: u32,
    solid: array<vec4<u32>, 2>,
}
@group(0) @binding(21) var<uniform> edgeMask: EdgeMask;
@group(0) @binding(22) var<storage, read> edgeLane: array<u32>;

struct EmitParams {
    clock: f32,
    grow: f32,
    cap: u32,
    jobs: u32,
    extras: u32,
    _pad0: u32,
    _pad1: u32,
    _pad2: u32,
}

// Workgroups a dispatch row holds (the portable per-dimension limit), and the group size.
const ROW: u32 = 65535u;
const WG: u32 = 64u;

const ALIVE: u32 = 4u;
const LEAVING: u32 = 8u;
const SETTLED_BIT: u32 = 16u;
// `life_feed::BIT_RETURN`: a stand come back mid-leave never counts as settled by sameness.
const RETURN_BIT: u32 = 32u;
// `plants::SETTLED`: a cell neither arriving nor leaving.
const SETTLED_TIME: f32 = -1.0e30;
// A world cell past the world's edge (`place`).
const OUTSIDE: u32 = 0xFFFFFFFFu;
// A fill that keeps every cell (`fill_q24(1.0)`).
const FULL: u32 = 16777216u;
const NO_TAG: u32 = 0xFFu;
// `model::FRUIT_LAYER`.
const FRUIT_LAYER: u32 = 0xFFu;
// `voxel::PART_*`.
const PART_TRUNK: u32 = 1u;
const PART_CROWN: u32 = 2u;
const PART_HEART: u32 = 3u;
// Bin priorities (§5.3): a live plant cell, a leaving one.
const PRIORITY_PLANT: u32 = 1u;
const PRIORITY_LEAVING: u32 = 2u;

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

// The world cell of a shape cell at `off`, or x = OUTSIDE where it falls outside.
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


// --- one state of an instance -------------------------------------------------------------

// What an instance draws in one of its two states (current or previous): its shape's header
// (`y`, the cell count, is 0 for an unknown shape), its layer fills, its colour-state byte
// (`pack_look`), what shows a warm accent, and its shape id.
struct Side {
    head: vec4<u32>,
    fill: array<u32, 4>,
    look: u32,
    accent: u32,
    shape: u32,
}

fn sideOf(inst: Instance, prev: bool) -> Side {
    var s: Side;
    if (prev) {
        s.shape = inst.prev_shape;
        s.fill = inst.prev_fill;
        s.look = (inst.look >> 8u) & 0xFFu;
        s.accent = inst.prev_accent;
    } else {
        s.shape = inst.shape;
        s.fill = inst.fill;
        s.look = inst.look & 0xFFu;
        s.accent = inst.accent;
    }
    s.head = vec4<u32>(0u);
    if (s.shape < p.shapes) {
        s.head = lib[s.shape];
    }
    return s;
}

// Whether both states draw the same: nothing arrives, leaves or fades.
fn sameState(inst: Instance) -> bool {
    var same = inst.shape == inst.prev_shape && inst.accent == inst.prev_accent
        && (inst.look & 0xFFu) == ((inst.look >> 8u) & 0xFFu) && (inst.bits & RETURN_BIT) == 0u;
    for (var i = 0u; i < 4u; i += 1u) {
        same = same && inst.fill[i] == inst.prev_fill[i];
    }
    return same;
}

// Whether a cell of tag byte `tag` survives a state's foliage thinning.
fn kept(fill: array<u32, 4>, idmix: vec2<u32>, tag: u32, off: vec3<i32>) -> bool {
    let kind = tag >> 4u;
    if (kind != 1u && kind != 2u) {
        return true;
    }
    let layer = tag & 15u;
    var q = FULL;
    if (layer < 4u) {
        q = fill[layer];
    }
    return keeps(idmix, off, layer, q);
}

// An offset packed as a shape cell's first word (`ShapeLib` sorts each shape's cells by it).
fn packOff(off: vec3<i32>) -> u32 {
    return (bitcast<u32>(off.x) & 0x3FFu) | ((bitcast<u32>(off.y) & 0xFFFu) << 10u)
        | ((bitcast<u32>(off.z) & 0x3FFu) << 22u);
}

// The index in its shape of a state's cell at `off` that the state keeps, or −1.
fn holds(side: Side, idmix: vec2<u32>, off: vec3<i32>) -> i32 {
    let key = packOff(off);
    var found = -1;
    var lo = 0u;
    var hi = side.head.y;
    loop {
        if (lo >= hi) {
            break;
        }
        let mid = (lo + hi) / 2u;
        let c = lib[p.shapes + side.head.x + mid];
        if (c.x == key) {
            if (kept(side.fill, idmix, c.y & 0xFFu, off)) {
                found = i32(mid);
            }
            break;
        }
        if (c.x < key) {
            lo = mid + 1u;
        } else {
            hi = mid;
        }
    }
    return found;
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

fn keyOf(species: u32, side: Side, idmix: vec2<u32>, tag: u32, material: u32, off: vec3<i32>) -> Keyed {
    let kind = tag >> 4u;
    let top = bitcast<i32>(side.head.z);
    let ramp = side.head.w;
    let wilt = side.look & 15u;
    let lip = (side.look >> 4u) & 3u;
    let cured = (side.look >> 6u) & 1u;
    let cropRipe = (side.look >> 7u) & 1u;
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
            ripe = select(0u, 1u, material != p.warm || keeps(idmix, off, FRUIT_LAYER, side.accent));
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
    var i = species * 5u + kindClass;
    i = i * p.materials + min(material, p.materials - 1u);
    i = i * p.bands + min(band, p.bands - 1u);
    i = i * p.wilt_levels + min(tint, p.wilt_levels - 1u);
    i = ((i * 4u + heart * 2u + ripe) * 3u + lipKey) * 2u + curedKey;
    return Keyed(part, i);
}

// --- grow-in --------------------------------------------------------------------------------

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

// `PlantTracker`'s per-cell draw in [0, 1): the stand id and the cell's texture index
// through splitmix64 (24 bits of it).
fn drawOf(inst: Instance, index: u32) -> f32 {
    let m = mul64(vec2<u32>(index, 0u), vec2<u32>(0x7F4A7C15u, 0x9E3779B9u));
    return f32(mix64(vec2<u32>(inst.id_lo, inst.id_hi) ^ m).y >> 8u) / 16777216.0;
}

// When a cell of grow rank `rank` (0..65535, 0 first to arrive) starts arriving, or
// leaving in reverse order (`PlantTracker::moment`): its place in the window after `t0`,
// mixed with its draw by `jitter`.
fn moment(inst: Instance, rank: u32, cell: vec3<u32>, leaving: bool) -> f32 {
    let r = f32(rank) / 65535.0;
    let place = select(r, 1.0 - r, leaving);
    let j = clamp(p.jitter, 0.0, 1.0);
    let index = (cell.z * p.height + cell.y) * p.width + cell.x;
    return inst.t0 + max(p.window, 0.0) * ((1.0 - j) * clamp(place, 0.0, 1.0) + j * drawOf(inst, index));
}

// --- sizes that never jump ("Nothing pops") -------------------------------------------------
//
// A record retargeted while its cells were still arriving or leaving (`capture`) carries
// each cell's on-screen size at the retarget (its new `t0`): a cell of its previous shape in
// its captured row's `emit.w`, a cell of its current shape packed 16 to a row after those
// rows (`capturedSize`). A cell then goes on from the size it had: one arriving again grows
// from there, one standing that was still arriving keeps growing, one leaving that had not
// fully arrived shrinks from there (`plants::unsmooth`, as the CPU reversed a change).

// `plants::unsmooth`: the ramp position whose smoothstep is `s`.
fn unsmooth(s: f32) -> f32 {
    let c = clamp(s, 0.0, 1.0);
    return 0.5 - sin(asin(1.0 - 2.0 * c) / 3.0);
}

// `plants::cell_scale` at `t` with `p.grow` (1 for a settled cell).
fn scaleAt(t: f32, time: f32, leaving: bool) -> f32 {
    if (time == SETTLED_TIME) {
        return 1.0;
    }
    let since = t - time;
    var r = 0.0;
    if (p.grow > 0.0) {
        r = clamp(since / p.grow, 0.0, 1.0);
    } else if (since >= 0.0) {
        r = 1.0;
    }
    let s = r * r * (3.0 - 2.0 * r);
    return select(s, 1.0 - s, leaving);
}

// Sizes a hair from whole or nothing count as whole or nothing.
const SIZE_WHOLE: f32 = 0.99999;
const SIZE_NONE: f32 = 0.00001;

// When a cell of the current state starts arriving (`SETTLED_TIME`: it stands): `held` when
// the previous state holds it; `s` its captured size at `t0` (negative: none captured).
fn arriveAt(inst: Instance, held: bool, s: f32, rank: u32, cell: vec3<u32>) -> f32 {
    if (s < 0.0) {
        return select(moment(inst, rank, cell, false), SETTLED_TIME, held);
    }
    if (held && s >= SIZE_WHOLE) {
        return SETTLED_TIME;
    }
    if (!held && s <= SIZE_NONE) {
        return moment(inst, rank, cell, false);
    }
    return inst.t0 - unsmooth(s) * max(p.grow, 0.0);
}

// When a cell of the previous state starts leaving, from its captured size `s` at `t0`
// (negative: none captured, it leaves whole at its moment).
fn leaveAt(inst: Instance, s: f32, rank: u32, cell: vec3<u32>) -> f32 {
    if (s < 0.0 || s >= SIZE_WHOLE) {
        return moment(inst, rank, cell, true);
    }
    return inst.t0 - unsmooth(1.0 - s) * max(p.grow, 0.0);
}

// Component `i` (0..16) of a row, as the packed sizes use it.
fn rowWord(r: Row, i: u32) -> f32 {
    switch (i >> 2u) {
        case 0u: { return r.wood[i & 3u]; }
        case 1u: { return r.crown[i & 3u]; }
        case 2u: { return r.heart[i & 3u]; }
        default: { return r.emit[i & 3u]; }
    }
}

// The captured size of cell `k` of the current shape, in a region starting at row
// `fromRow − 1` whose first `nPrev` rows are the previous shape's cells.
fn capturedSize(fromRow: u32, nPrev: u32, k: u32) -> f32 {
    return rowWord(rows[fromRow - 1u + nPrev + k / 16u], k % 16u);
}

// The captured size of cell `k` of the previous shape (its captured row's `emit.w`).
fn capturedPrevSize(fromRow: u32, k: u32) -> f32 {
    return rows[fromRow - 1u + k].emit.w;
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

// One drawn cell: its list entry, its keys and its bin entry.
struct Drawn {
    cell: vec3<u32>,
    keyed: Keyed,
    prevKey: u32,
    glyph: u32,
    // Its height over the anchor and its state's top, for the sway weights.
    dy: i32,
    top: i32,
    drape: u32,
    leaving: bool,
    time: f32,
}

// A stand's place in the CPU stamp's order (`Stands::place` stamps stands by site `(x, y,
// z)`, then face layer): `site`'s `x` and `z`, and `bits`' order field
// (`life_feed::ORDER_SHIFT`: the site's `y`, then the layer). The host refuses a world whose
// keys do not fit (`life_feed::check_order_dims`). A bin entry carries it in `w`.
fn orderKey(inst: Instance) -> u32 {
    let x = inst.site & 0xFFFFu;
    let z = inst.site >> 16u;
    let y = (inst.bits >> 16u) & 0xFFFu;
    let layer = (inst.bits >> 28u) & 3u;
    return ((x * p.height + y) * p.depth + z) * 4u + layer;
}

// Original motion survives destructive claim resolution. The last two words name
// the model cells for recolouring without another turn, placement or thinning walk.
@group(0) @binding(23) var<storage, read_write> original: array<vec4<u32>>;
@group(0) @binding(24) var<storage, read> jobs: array<vec4<u32>>;
fn put(s: u32, at: u32, d: Drawn, cur: u32, prev: u32) {
    let h = f32(d.dy);
    if (at < arrayLength(&outCells)) {
        outCells[at] = vec4<u32>(
            d.cell.x | (d.cell.y << 12u) | (d.cell.z << 22u),
            (s & 0x7FFFFu) | (select(0u, 1u, d.leaving) << 19u) | (q12(weightAt(h, d.top)) << 20u),
            bitcast<u32>(d.time),
            (1u << 31u) | (d.drape << 30u) | ((d.keyed.part | (d.glyph << 3u)) << 24u)
                | (q12(weightAt(h + 0.5, d.top)) << 12u) | q12(weightAt(h - 0.5, d.top)),
        );
        outKeys[at] = d.keyed.key;
        outPrevKeys[at] = d.prevKey;
    }
    original[at] = vec4(outCells[at].yz, cur, prev);
}

// **One instance's cells** (`emit` false: count them, and each brick's; true: write them
// from `offsets[s]`). Its current state's kept cells, each arriving when the previous state
// does not hold it, then the previous state's kept cells the current does not hold, leaving.
// A settled instance (both states the same, or `SETTLED_BIT`, a clock jump) draws its
// current cells as they stand; a leaving one (`LEAVING`) draws its previous cells leaving.
fn walk(s: u32, base: u32) -> u32 {
    let inst = instances[s];
    if ((inst.bits & ALIVE) == 0u) {
        return 0u;
    }
    let species = (inst.bits >> 8u) & 0xFFu;
    let quarter = inst.bits & 3u;
    let idmix = mix64(vec2<u32>(inst.id_lo, inst.id_hi));
    let cur = sideOf(inst, false);
    let prv = sideOf(inst, true);
    let leavingAll = (inst.bits & LEAVING) != 0u;
    let settled = !leavingAll && ((inst.bits & SETTLED_BIT) != 0u || sameState(inst));
    let same = cur.shape == prv.shape;
    var at = base;
    // The fade starts captured when this instance was retargeted mid-fade (`capture`).
    var fromRow = 0u;
    if (!settled) {
        fromRow = atomicLoad(&offsets[p.slot_cap + 1u + s]);
    }
    var n = 0u;
    if (!leavingAll) {
        for (var k = 0u; k < cur.head.y; k += 1u) {
            let c = lib[p.shapes + cur.head.x + k];
            let off = offsetOf(c);
            let cell = place(inst.anchor, quarter, off);
            let tag = c.y & 0xFFu;
            if (cell.x == OUTSIDE || !kept(cur.fill, idmix, tag, off)) {
                continue;
            }
            n += 1u;
            // The previous state's cell here, if it held one.
            var pj = i32(k);
            if (!settled) {
                if (same) {
                    pj = select(-1, i32(k), kept(prv.fill, idmix, tag, off));
                } else {
                    pj = holds(prv, idmix, off);
                }
            }
            let keyed = keyOf(species, cur, idmix, tag, (c.y >> 8u) & 0xFFu, off);
            var d: Drawn;
            d.cell = cell;
            d.keyed = keyed;
            d.prevKey = keyed.key;
            d.time = SETTLED_TIME;
            if (!settled) {
                var was = -1.0;
                if (fromRow != 0u) {
                    was = capturedSize(fromRow, prv.head.y, k);
                }
                d.time = arriveAt(inst, pj >= 0, was, c.y >> 16u, cell);
                if (pj >= 0 && fromRow != 0u) {
                    d.prevKey = FROM_BIT | u32(pj);
                } else if (pj >= 0) {
                    let pc = lib[p.shapes + prv.head.x + u32(pj)];
                    d.prevKey = keyOf(species, prv, idmix, pc.y & 0xFFu, (pc.y >> 8u) & 0xFFu, off).key;
                }
            }
            // Its crown edges are the claimed world's (`crown_edges`, after the claim).
            d.glyph = 0u;
            d.dy = off.y;
            d.top = bitcast<i32>(cur.head.z);
            d.drape = select(0u, 1u, (tag >> 4u) == 2u);
            d.leaving = false;
            put(s, at, d, k, u32(pj));
            at += 1u;
        }
    }
    if (leavingAll || !settled) {
        for (var k = 0u; k < prv.head.y; k += 1u) {
            let c = lib[p.shapes + prv.head.x + k];
            let off = offsetOf(c);
            let cell = place(inst.anchor, quarter, off);
            let tag = c.y & 0xFFu;
            if (cell.x == OUTSIDE || !kept(prv.fill, idmix, tag, off)) {
                continue;
            }
            if (!leavingAll) {
                var stays = false;
                if (same) {
                    stays = kept(cur.fill, idmix, tag, off);
                } else {
                    stays = holds(cur, idmix, off) >= 0;
                }
                if (stays) {
                    continue;
                }
            }
            n += 1u;
            // Drawn from the previous state, as it was, no arriving neighbours; its colour
            // fades on from where a retarget caught it.
            let keyed = keyOf(species, prv, idmix, tag, (c.y >> 8u) & 0xFFu, off);
            var d: Drawn;
            d.cell = cell;
            d.keyed = keyed;
            d.prevKey = keyed.key;
            var was = -1.0;
            if (fromRow != 0u) {
                d.prevKey = FROM_BIT | k;
                was = capturedPrevSize(fromRow, k);
            }
            d.time = leaveAt(inst, was, c.y >> 16u, cell);
            d.glyph = 0u;
            d.dy = off.y;
            d.top = bitcast<i32>(prv.head.z);
            d.drape = select(0u, 1u, (tag >> 4u) == 2u);
            d.leaving = true;
            put(s, at, d, CLAIM_NONE, k);
            at += 1u;
        }
    }
    // The orphans its retarget captured (`capture`): cells still leaving that neither state
    // holds, each from the size and colour it showed then.
    if (!settled && !leavingAll && fromRow != 0u) {
        let hdr = orphanHeader(fromRow - 1u, prv.head.y, cur.head.y);
        let no = bitcast<u32>(rows[hdr].wood.x);
        for (var j = 0u; j < no; j += 1u) {
            let info = rows[hdr + 2u + 2u * j];
            let packed = bitcast<u32>(info.wood.x);
            let cell = vec3<u32>(packed & 4095u, (packed >> 12u) & 1023u, packed >> 22u);
            n += 1u;
            let bits = bitcast<u32>(info.wood.z);
            var d: Drawn;
            d.cell = cell;
            d.keyed = Keyed(bits & 7u, bitcast<u32>(info.wood.y));
            d.prevKey = FROM_BIT | (hdr + 1u + 2u * j - (fromRow - 1u));
            d.time = orphanTime(inst.t0, rows[hdr + 1u + 2u * j].emit.w);
            d.glyph = (bits >> 3u) & 7u;
            d.dy = bitcast<i32>(info.wood.w);
            d.top = bitcast<i32>(info.crown.x);
            d.drape = (bits >> 6u) & 1u;
            d.leaving = true;
            put(s, at, d, CLAIM_NONE, d.prevKey);
            at += 1u;
        }
    }
    return n;
}

// --- orphans ("Nothing pops") ----------------------------------------------------------------
//
// A retarget whose new states hold neither the cells its old change was still taking away
// (nor the orphans that change itself carried) would drop them mid-shrink. `capture` keeps
// each one still on screen in the new record's captured region, after the sizes: a header row
// (the count in `wood.x`), then two rows an orphan: its colour as it showed (its size in
// `emit.w`), then its cell, key, part | glyph << 3 | drape << 6, `dy`, its state's top and its
// offset. `walk` draws them leaving from there; they are gone within `grow` of the retarget.

// The orphan header's row in a captured region starting at row `base` whose previous shape
// has `nPrev` cells and whose current shape `nCur`.
fn orphanHeader(base: u32, nPrev: u32, nCur: u32) -> u32 {
    return base + nPrev + (nCur + 15u) / 16u;
}

// When an orphan captured at size `s` at `t0` started leaving.
fn orphanTime(t0: f32, s: f32) -> f32 {
    return t0 - unsmooth(1.0 - clamp(s, 0.0, 1.0)) * max(p.grow, 0.0);
}

var<workgroup> orphanCount: atomic<u32>;

// One orphan into the region whose header is row `hdr`.
fn putOrphan(hdr: u32, shown: Row, cell: vec3<u32>, key: u32, bits: u32, dy: i32, top: i32, off: vec3<i32>) {
    let j = atomicAdd(&orphanCount, 1u);
    rows[hdr + 1u + 2u * j] = shown;
    rows[hdr + 2u + 2u * j] = Row(
        vec4<f32>(
            bitcast<f32>(cell.x | (cell.y << 12u) | (cell.z << 22u)),
            bitcast<f32>(key),
            bitcast<f32>(bits),
            bitcast<f32>(dy),
        ),
        vec4<f32>(bitcast<f32>(top), bitcast<f32>(packOff(off)), 0.0, 0.0),
        vec4<f32>(0.0),
        vec4<f32>(0.0),
    );
}

// Each job owns one slot and its reserved range. Fenwick sums map dense draw
// instances to live cells, including the GPU-only orphan count.
@compute @workgroup_size(64)
fn write(@builtin(workgroup_id) wg: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let j = slotOf(wg, li);
    if (j >= arrayLength(&jobs)) { return; }
    let job = jobs[j];
    let s = job.x;
    atomicStore(&offsets[s], job.y);
    let n = walk(s, job.y);
    let old = atomicExchange(&offsets[2u * p.slot_cap + 1u + s], n);
    if (old != n) {
        for (var k = s + 1u; k <= p.slot_cap; k += k & (0u - k)) {
            atomicAdd(&offsets[3u * p.slot_cap + k], n - old);
        }
    }
}

@compute @workgroup_size(1)
fn finish_count() {
    atomicStore(&offsets[p.slots], atomicLoad(&offsets[4u * p.slot_cap]));
}

fn modelKey(species: u32, side: Side, idmix: vec2<u32>, k: u32) -> u32 {
    let c = lib[p.shapes + side.head.x + k];
    return keyOf(species, side, idmix, c.y & 255u, (c.y >> 8u) & 255u, offsetOf(c)).key;
}

@compute @workgroup_size(64)
fn rekey(@builtin(workgroup_id) wg: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let j = wg.y * ROW + wg.x;
    if (j >= arrayLength(&jobs)) { return; }
    let s = jobs[j].x;
    let inst = instances[s];
    let cur = sideOf(inst, false);
    let prev = sideOf(inst, true);
    let species = (inst.bits >> 8u) & 255u;
    let idmix = mix64(vec2(inst.id_lo, inst.id_hi));
    let settled = (inst.bits & LEAVING) == 0u && ((inst.bits & SETTLED_BIT) != 0u || sameState(inst));
    let captured = atomicLoad(&offsets[p.slot_cap + 1u + s]) != 0u;
    let n = atomicLoad(&offsets[2u * p.slot_cap + 1u + s]);
    for (var k = li; k < n; k += WG) {
        let i = jobs[j].y + k;
        let source = original[i];
        if (source.z == CLAIM_NONE && (source.w & FROM_BIT) != 0u) { continue; }
        var key = 0u;
        if (source.z != CLAIM_NONE) { key = modelKey(species, cur, idmix, source.z); }
        else { key = modelKey(species, prev, idmix, source.w); }
        var previousKey = key;
        if (!settled && source.w != CLAIM_NONE) {
            if (captured) { previousKey = FROM_BIT | source.w; }
            else { previousKey = modelKey(species, prev, idmix, source.w); }
        }
        outKeys[i] = key;
        outPrevKeys[i] = previousKey;
    }
}

// One group per (dirty brick, overlapping stand). Read its retained cells,
// restoring original motion before the winner pass. No neighbouring model is expanded.
@compute @workgroup_size(64)
fn gather_page(@builtin(workgroup_id) wg: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let j = wg.y * ROW + wg.x;
    if (j >= arrayLength(&jobs)) { return; }
    let job = jobs[j];
    let n = atomicLoad(&offsets[2u * p.slot_cap + 1u + job.y]);
    for (var k = li; k < n; k += WG) {
        let i = job.z + k;
        let packed = outCells[i].x;
        let xyz = vec3(packed & 4095u, (packed >> 12u) & 1023u, packed >> 22u);
        if (brickOf(xyz) != job.x) { continue; }
        let motion = original[i];
        outCells[i].y = motion.x;
        outCells[i].z = motion.y;
        let leaving = (motion.x >> 19u) & 1u;
        let local = (xyz.x & 7u) | ((xyz.y & 7u) << 3u) | ((xyz.z & 7u) << 6u);
        let priority = select(PRIORITY_PLANT, PRIORITY_LEAVING, leaving != 0u);
        let b = atomicAdd(&bins[2u * job.x + 1u], 1u);
        binCells[b] = vec4(local | (priority << 9u) | (job.y << 12u),
            ((outCells[i].w >> 24u) & 63u) | (leaving << 24u), i, orderKey(instances[job.y]));
    }
}

// --- one stand a voxel ---------------------------------------------------------------------

// **Which stand holds a voxel** (RF-W5-PLANTS, RF-CLAIM-ORDER): stands' shapes overlap (a
// meadow's turf mats lie over each other; World 5 expands 2.6M cells into 0.69M voxels), and
// the CPU stamp keeps one claim a voxel (`Stands::place`). The same claim draws here and goes
// into the volume (`feed_compose.wgsl`'s `binKey` and `binOrder`):
// - the lowest `claimRank`: a live cell before a leaving one, then a trunk before a crown
//   (the CPU's ranks among stands' parts: Trunk 5 > Crown 4; a heart is a crown);
// - then the highest `orderKey`: of one rank, the stand placed later in the stamp's order
//   (`rank(part) >= rank(held)`: the later claim wins a tie);
// - then the earliest bin entry (one stand's cells in one voxel: never for a modelled shape).
// A losing cell leaves once the winner is whole (a settled winner: already gone), so it covers
// the winner while that grows and then shrinks inside it; a losing cell still to arrive never
// shows. Its bin entry is marked leaving (bit 24), so the canopy's crown count
// (`canopy_crowns`) counts a voxel once, as `Canopy::count_crowns` does over the stamp.
var<workgroup> claimBest: array<atomic<u32>, 512>;
var<workgroup> claimOrder: array<atomic<u32>, 512>;
var<workgroup> claimPick: array<atomic<u32>, 512>;

const CLAIM_NONE: u32 = 0xFFFFFFFFu;
// A bin entry's `w1` bit 6: the voxel's claim (`crown_edges` reads the neighbours' claims).
const WINNER_BIT: u32 = 64u;

// A bin entry's rank on its voxel, lowest wins: `feed_compose.wgsl`'s `binKey`.
fn claimRank(e: vec4<u32>) -> u32 {
    let crown = select(1u, 0u, (e.y & 7u) == PART_TRUNK);
    return (((e.x >> 9u) & 7u) << 1u) | crown;
}

// When a cell drawn from `c` is whole: its arrival's end, long ago when settled.
fn wholeAt(c: vec4<u32>) -> f32 {
    let t = bitcast<f32>(c.z);
    if (t <= SETTLED_TIME) {
        return SETTLED_TIME;
    }
    return t + max(p.grow, 0.0);
}

// One workgroup a brick, after `write`: each voxel's winning bin entry, then every losing
// cell set leaving (`outCells`' leaving bit and time).
@compute @workgroup_size(256)
fn claim_voxels(@builtin(workgroup_id) wg: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let j = wg.y * ROW + wg.x;
    let brick = brickList[min(j, arrayLength(&brickList) - 1u)];
    atomicStore(&claimBest[li], CLAIM_NONE);
    atomicStore(&claimBest[li + 256u], CLAIM_NONE);
    atomicStore(&claimOrder[li], 0u);
    atomicStore(&claimOrder[li + 256u], 0u);
    atomicStore(&claimPick[li], CLAIM_NONE);
    atomicStore(&claimPick[li + 256u], CLAIM_NONE);
    var o0 = 0u;
    var o1 = 0u;
    if (j < arrayLength(&brickList) && brick < p.bricks) {
        o0 = atomicLoad(&bins[2u * brick]);
        o1 = min(atomicLoad(&bins[2u * brick + 1u]), arrayLength(&binCells));
    }
    workgroupBarrier();
    for (var i = o0 + li; i < o1; i += 256u) {
        let e = binCells[i];
        atomicMin(&claimBest[e.x & 511u], claimRank(e));
    }
    workgroupBarrier();
    for (var i = o0 + li; i < o1; i += 256u) {
        let e = binCells[i];
        if (claimRank(e) == atomicLoad(&claimBest[e.x & 511u])) {
            atomicMax(&claimOrder[e.x & 511u], e.w);
        }
    }
    workgroupBarrier();
    for (var i = o0 + li; i < o1; i += 256u) {
        let e = binCells[i];
        let c = e.x & 511u;
        if (claimRank(e) == atomicLoad(&claimBest[c]) && e.w == atomicLoad(&claimOrder[c])) {
            atomicMin(&claimPick[c], i);
        }
    }
    workgroupBarrier();
    let n = arrayLength(&outCells);
    for (var i = o0 + li; i < o1; i += 256u) {
        let e = binCells[i];
        let w = atomicLoad(&claimPick[e.x & 511u]);
        if (w == i) {
            binCells[i].y = e.y | WINNER_BIT;
            continue;
        }
        if (w == CLAIM_NONE) {
            continue;
        }
        binCells[i].y = e.y | (1u << 24u);
        if (e.z >= n) {
            continue;
        }
        let won = binCells[w];
        if (won.z >= n) {
            continue;
        }
        let winner = outCells[won.z];
        var c = outCells[e.z];
        let leaving = (c.y & 0x80000u) != 0u;
        let own = bitcast<f32>(c.z);
        var at = SETTLED_TIME;
        if ((winner.y & 0x80000u) == 0u) {
            let whole = wholeAt(winner);
            if (leaving) {
                at = min(own, whole);
            } else if (own <= SETTLED_TIME) {
                at = whole;
            }
        }
        c.y = c.y | 0x80000u;
        c.z = bitcast<u32>(at);
        outCells[e.z] = c;
    }
}

// --- crown edges over the claimed world (RF-OUTLINE) ----------------------------------------
//
// **A crown cell's outline** (`appearance::plant_glyph`: bit 0 open toward world -x, bit 1
// toward +x) is `encode.rs`'s, read over the claimed world as the CPU reads its stamp:
// `Stands::crown_continues` closes a side where the voxel beside holds a crown of the same
// style (`Part::same_crown`), from any stand. A model stand's style is one per `ModelKey`
// (`Stands::model_style` caches one style a key, shared by every stand), and a crown's key
// is never a trunk's, so "a crown of the same style" is "the same key" (`outKeys`). Here
// the voxel beside is its claim's winner (`claim_voxels`, the stamp's owner).
//
// "Nothing pops" (CELL-SHRINK, as `PlantTracker::edges` and the CPU glyph's `arriving`):
// - a live cell closes a side only toward a settled live winner of its key. Toward one
//   still arriving or leaving the side stays open, and each changing crown cell of its key
//   in that voxel (its winner, and the losers covering the winner while it grows) marks
//   itself (`edges` bits 2-3), so `emit_edges` draws the edge at one less the largest of
//   their sizes: it fades out as a neighbour of the style grows in, in as one leaves, and
//   never shows while a loser of the style still covers the voxel;
// - a leaving cell (its stand's own, or a lost claim) keeps the edges it had: closed toward
//   a winner of its key that is not arriving.
//
// A winner inside solid terrain is no neighbour: the CPU stamp holds nothing there.
// `crown_edges` writes each cell's bits into `edges`; `crown_glyphs` then puts the glyph into
// the cell word (the plant pass) and its bin entry (the volume's texel), so no pass reads a
// word another workgroup writes.

// Per brick: each voxel's winner (its `outCells` index, or `CLAIM_NONE`), then the column
// beside the brick at -x (8 by y, 8 by z), then the one beside it at +x.
var<workgroup> edgeWin: array<u32, 640>;
// The brick's cells (0: nothing to do).
var<workgroup> edgeCells: u32;

// Whether winner `w` closes the side of a crown cell of key `key` facing it: the same key
// (so a crown), and settled when the cell is live, or not arriving when it is leaving.
fn closes(w: u32, key: u32, live: bool) -> bool {
    if (w == CLAIM_NONE || w >= arrayLength(&outCells) || outKeys[w] != key) {
        return false;
    }
    let leaving = (outCells[w].y & 0x80000u) != 0u;
    let settled = bitcast<f32>(outCells[w].z) <= SETTLED_TIME;
    if (live) {
        return settled && !leaving;
    }
    return settled || leaving;
}

// Whether bin entry `e` is its voxel's claim, and the voxel is not inside solid terrain.
fn edgeWinner(e: vec4<u32>) -> bool {
    if ((e.y & WINNER_BIT) == 0u || e.z >= arrayLength(&outCells)) {
        return false;
    }
    if (edgeMask.on == 0u) {
        return true;
    }
    let w = outCells[e.z].x;
    let at = ((w >> 22u) * edgeMask.h + ((w >> 12u) & 1023u)) * edgeMask.w + (w & 4095u);
    let code = edgeLane[at] & 0xFFu;
    return ((edgeMask.solid[code >> 7u][(code >> 5u) & 3u] >> (code & 31u)) & 1u) == 0u;
}

const EDGE_WG: u32 = 64u;

// Brick `nb`'s winners in its column `lx` into `edgeWin` from `base`, by (y, z).
fn edgeColumn(nb: u32, lx: u32, base: u32, li: u32) {
    let o0 = atomicLoad(&bins[2u * nb]);
    let o1 = min(atomicLoad(&bins[2u * nb + 1u]), arrayLength(&binCells));
    for (var i = o0 + li; i < o1; i += EDGE_WG) {
        let e = binCells[i];
        if ((e.x & 7u) == lx && edgeWinner(e)) {
            edgeWin[base + ((e.x >> 3u) & 63u)] = e.z;
        }
    }
}

// One workgroup a brick, after `claim_voxels` and whenever the terrain lane moved
// (`LifeFeed::record_plant_bytes`): each cell's edge bits into `edges`.
@compute @workgroup_size(64)
fn crown_edges(@builtin(workgroup_id) wg: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let j = wg.y * ROW + wg.x;
    let brick = brickList[min(j, arrayLength(&brickList) - 1u)];
    var o0 = 0u;
    var o1 = 0u;
    if (j < arrayLength(&brickList) && brick < p.bricks) {
        o0 = atomicLoad(&bins[2u * brick]);
        o1 = min(atomicLoad(&bins[2u * brick + 1u]), arrayLength(&binCells));
    }
    // Most bricks hold no plant: done at once.
    if (li == 0u) {
        edgeCells = select(0u, o1 - o0, o1 > o0);
    }
    if (workgroupUniformLoad(&edgeCells) == 0u) {
        return;
    }
    for (var k = li; k < 640u; k += EDGE_WG) {
        edgeWin[k] = CLAIM_NONE;
    }
    workgroupBarrier();
    let bx = brick % p.bw;
    let rest = brick / p.bw;
    let x0 = bx * 8u;
    // The brick's last column (a world whose width is no multiple of 8 ends early);
    // x wraps, as `Stands::at` wraps it.
    let last = min(7u, p.width - 1u - x0);
    let xl = (x0 + p.width - 1u) % p.width;
    let xr = (x0 + last + 1u) % p.width;
    for (var i = o0 + li; i < o1; i += EDGE_WG) {
        let e = binCells[i];
        if (edgeWinner(e)) {
            edgeWin[e.x & 511u] = e.z;
        }
    }
    edgeColumn((xl >> 3u) + p.bw * rest, xl & 7u, 512u, li);
    edgeColumn((xr >> 3u) + p.bw * rest, xr & 7u, 576u, li);
    workgroupBarrier();
    let n = arrayLength(&outCells);
    for (var i = o0 + li; i < o1; i += EDGE_WG) {
        let e = binCells[i];
        if (e.z >= n || e.z >= arrayLength(&edges)) {
            continue;
        }
        var bits = 0u;
        if ((e.y & 7u) != PART_TRUNK) {
            let local = e.x & 511u;
            let lx = local & 7u;
            let yz = local >> 3u;
            var wl = edgeWin[512u + yz];
            if (lx > 0u) {
                wl = edgeWin[local - 1u];
            }
            var wr = edgeWin[576u + yz];
            if (lx < last) {
                wr = edgeWin[local + 1u];
            }
            let key = outKeys[e.z];
            let live = (outCells[e.z].y & 0x80000u) == 0u;
            if (!closes(wl, key, live)) {
                bits |= 1u;
            }
            if (!closes(wr, key, live)) {
                bits |= 2u;
            }
            // A changing cell (a hidden loser's time is settled): the live winners of its key
            // beside it whose side toward this voxel is open fade that edge by its size.
            if (bitcast<f32>(outCells[e.z].z) > SETTLED_TIME && !closes(edgeWin[local], key, true)) {
                if (faces(wl, key)) {
                    bits |= 4u;
                }
                if (faces(wr, key)) {
                    bits |= 8u;
                }
            }
        }
        edges[e.z] = bits;
    }
}

// Whether winner `w` is a live crown of key `key`.
fn faces(w: u32, key: u32) -> bool {
    return w != CLAIM_NONE && w < arrayLength(&outCells) && outKeys[w] == key
        && (outCells[w].y & 0x80000u) == 0u;
}

// After `crown_edges`: each crown cell's edges into its cell word and its bin entry.
@compute @workgroup_size(64)
fn crown_glyphs(@builtin(workgroup_id) wg: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let j = wg.y * ROW + wg.x;
    if (j >= arrayLength(&brickList)) { return; }
    let brick = brickList[j];
    let begin = atomicLoad(&bins[2u * brick]);
    let end = atomicLoad(&bins[2u * brick + 1u]);
    for (var i = begin + li; i < end; i += WG) {
        let e = binCells[i];
        if ((e.y & 7u) == PART_TRUNK || e.z >= arrayLength(&outCells) || e.z >= arrayLength(&edges)) {
            continue;
        }
        let g = edges[e.z] & 3u;
        binCells[i].y = (e.y & ~(3u << 3u)) | (g << 3u);
        let w = outCells[e.z].w;
        outCells[e.z].w = (w & ~(3u << 27u)) | (g << 27u);
    }
}

// --- fades that never jump ----------------------------------------------------------------

// **The fade capture** ("Nothing pops"), one workgroup per instance retargeted while its
// change was running, before `scatter` replaces its record (the new one is `upserts[job]`):
// - each cell of its current shape at the colour it shows at the retarget's moment
//   (`life_rows.wgsl`'s `shownRow`, from its own captured start if it has one), into the
//   new record's captured rows, by the cell's index in that shape (the new record's
//   previous shape), with its on-screen size in the row's `emit.w`;
// - after those rows, each cell of the new record's current shape at the size it shows now
//   (one it had leaving, one still arriving, 0 for none), 16 to a row.
// The new change then starts from what is on screen, for any retarget, however often.
@compute @workgroup_size(64)
fn capture(@builtin(workgroup_id) wg: vec3<u32>, @builtin(num_workgroups) groups: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let j = wg.y * groups.x + wg.x;
    if (j >= p.captures) {
        return;
    }
    let job = captureJobs[j];
    let inst = instances[job.x];
    let next = upserts[j];
    let at = bitcast<f32>(job.w);
    let species = (inst.bits >> 8u) & 0xFFu;
    let quarter = inst.bits & 3u;
    let idmix = mix64(vec2<u32>(inst.id_lo, inst.id_hi));
    let cur = sideOf(inst, false);
    let prv = sideOf(inst, true);
    // A leaving instance (`LEAVING`) draws its previous cells leaving: never settled.
    let leavingAll = (inst.bits & LEAVING) != 0u;
    let settled = !leavingAll && ((inst.bits & SETTLED_BIT) != 0u || sameState(inst));
    let same = cur.shape == prv.shape;
    let v = RowView(p.row_base, p.rows_len, p.keys_len, p.colour_fade);
    let share = fadeShare(at, inst.t0, p.colour_fade);
    for (var k = li; k < cur.head.y; k += WG) {
        let c = lib[p.shapes + cur.head.x + k];
        let off = offsetOf(c);
        let tag = c.y & 0xFFu;
        let key = keyOf(species, cur, idmix, tag, (c.y >> 8u) & 0xFFu, off).key;
        var shown = rowAt(v, key);
        if (!settled) {
            let pj = heldBy(prv, same, k, idmix, tag, off);
            if (pj >= 0) {
                var start: Row;
                if (job.y != 0u) {
                    start = rows[job.y - 1u + u32(pj)];
                } else {
                    let pc = lib[p.shapes + prv.head.x + u32(pj)];
                    start = rowAt(v, keyOf(species, prv, idmix, pc.y & 0xFFu, (pc.y >> 8u) & 0xFFu, off).key);
                }
                shown = blendRows(start, shown, share);
            }
        }
        shown.emit.w = shownSize(inst, cur, prv, settled, same, idmix, job.y, k, at);
        rows[job.z + k] = shown;
    }
    // The new current shape's cells, by their offsets in the old record: a row (16 cells)
    // a thread, written whole.
    let ncur = sideOf(next, false);
    let nidmix = mix64(vec2<u32>(next.id_lo, next.id_hi));
    let base = job.z + cur.head.y;
    for (var r = li; r * 16u < ncur.head.y; r += WG) {
        var w = array<f32, 16>();
        for (var i = 0u; i < 16u; i += 1u) {
            let k = r * 16u + i;
            if (k >= ncur.head.y) {
                break;
            }
            let c = lib[p.shapes + ncur.head.x + k];
            let off = offsetOf(c);
            if (!kept(ncur.fill, nidmix, c.y & 0xFFu, off)) {
                continue;
            }
            let kb = holds(cur, idmix, off);
            if (kb >= 0) {
                w[i] = shownSize(inst, cur, prv, settled, same, idmix, job.y, u32(kb), at);
            } else if (!settled) {
                let ka = holds(prv, idmix, off);
                if (ka >= 0) {
                    let pc = lib[p.shapes + prv.head.x + u32(ka)];
                    var s = -1.0;
                    if (job.y != 0u) {
                        s = capturedPrevSize(job.y, u32(ka));
                    }
                    let cell = place(inst.anchor, quarter, off);
                    if (cell.x != OUTSIDE) {
                        w[i] = scaleAt(at, leaveAt(inst, s, pc.y >> 16u, cell), true);
                    }
                }
            }
        }
        rows[base + r] = Row(
            vec4<f32>(w[0], w[1], w[2], w[3]),
            vec4<f32>(w[4], w[5], w[6], w[7]),
            vec4<f32>(w[8], w[9], w[10], w[11]),
            vec4<f32>(w[12], w[13], w[14], w[15]),
        );
    }
    // The orphans: what the old change still shows leaving that the new record's states do
    // not hold (its previous state is the old current one), at their sizes now.
    if (li == 0u) {
        atomicStore(&orphanCount, 0u);
    }
    workgroupBarrier();
    let hdr = orphanHeader(job.z, cur.head.y, ncur.head.y);
    let changing = !settled && (inst.bits & LEAVING) == 0u;
    if (changing) {
        for (var k = li; k < prv.head.y; k += WG) {
            let c = lib[p.shapes + prv.head.x + k];
            let off = offsetOf(c);
            let tag = c.y & 0xFFu;
            let cell = place(inst.anchor, quarter, off);
            if (cell.x == OUTSIDE || !kept(prv.fill, idmix, tag, off)) {
                continue;
            }
            var stays = false;
            if (same) {
                stays = kept(cur.fill, idmix, tag, off);
            } else {
                stays = holds(cur, idmix, off) >= 0;
            }
            if (stays || holds(ncur, nidmix, off) >= 0) {
                continue;
            }
            var sp = -1.0;
            if (job.y != 0u) {
                sp = capturedPrevSize(job.y, k);
            }
            let size = scaleAt(at, leaveAt(inst, sp, c.y >> 16u, cell), true);
            if (size <= SIZE_NONE) {
                continue;
            }
            let keyed = keyOf(species, prv, idmix, tag, (c.y >> 8u) & 0xFFu, off);
            var shown = rowAt(v, keyed.key);
            if (job.y != 0u) {
                shown = blendRows(rows[job.y - 1u + k], shown, share);
            }
            shown.emit.w = size;
            let drape = select(0u, 1u, (tag >> 4u) == 2u);
            putOrphan(hdr, shown, cell, keyed.key, keyed.part | (drape << 6u), off.y, bitcast<i32>(prv.head.z), off);
        }
        // The old record's own orphans, still on screen.
        if (job.y != 0u) {
            let oh = orphanHeader(job.y - 1u, prv.head.y, cur.head.y);
            let no = bitcast<u32>(rows[oh].wood.x);
            for (var j = li; j < no; j += WG) {
                let info = rows[oh + 2u + 2u * j];
                let off = offsetOf(vec4<u32>(bitcast<u32>(info.crown.y), 0u, 0u, 0u));
                if (holds(ncur, nidmix, off) >= 0) {
                    continue;
                }
                var shown = rows[oh + 1u + 2u * j];
                let size = scaleAt(at, orphanTime(inst.t0, shown.emit.w), true);
                if (size <= SIZE_NONE) {
                    continue;
                }
                let key = bitcast<u32>(info.wood.y);
                shown = blendRows(shown, rowAt(v, key), share);
                shown.emit.w = size;
                let packed = bitcast<u32>(info.wood.x);
                let cell = vec3<u32>(packed & 4095u, (packed >> 12u) & 1023u, packed >> 22u);
                putOrphan(hdr, shown, cell, key, bitcast<u32>(info.wood.z), bitcast<i32>(info.wood.w), bitcast<i32>(info.crown.x), off);
            }
        }
    }
    workgroupBarrier();
    if (li == 0u) {
        rows[hdr] = Row(vec4<f32>(bitcast<f32>(atomicLoad(&orphanCount)), 0.0, 0.0, 0.0), vec4<f32>(0.0), vec4<f32>(0.0), vec4<f32>(0.0));
    }
}

// The index of the previous state's cell at a current cell's place (`k` in its shape),
// or −1: by index when both states share a shape, else by offset.
fn heldBy(prv: Side, same: bool, k: u32, idmix: vec2<u32>, tag: u32, off: vec3<i32>) -> i32 {
    if (same) {
        return select(-1, i32(k), kept(prv.fill, idmix, tag, off));
    }
    return holds(prv, idmix, off);
}

// The size cell `k` of an instance's current shape shows at `t` (0 where it draws nothing),
// with `fromRow` its captured region (0: none), as `walk` times it.
fn shownSize(inst: Instance, cur: Side, prv: Side, settled: bool, same: bool, idmix: vec2<u32>, fromRow: u32, k: u32, t: f32) -> f32 {
    let c = lib[p.shapes + cur.head.x + k];
    let off = offsetOf(c);
    let tag = c.y & 0xFFu;
    let cell = place(inst.anchor, inst.bits & 3u, off);
    if (cell.x == OUTSIDE || !kept(cur.fill, idmix, tag, off)) {
        return 0.0;
    }
    if (settled) {
        return 1.0;
    }
    if ((inst.bits & LEAVING) != 0u) {
        // Leaving whole: the previous state's cell `k` (a leave keeps both states one), as
        // `walk` times it.
        if (k >= prv.head.y) {
            return 0.0;
        }
        var sp = -1.0;
        if (fromRow != 0u) {
            sp = capturedPrevSize(fromRow, k);
        }
        let pc = lib[p.shapes + prv.head.x + k];
        let pcell = place(inst.anchor, inst.bits & 3u, offsetOf(pc));
        if (pcell.x == OUTSIDE || !kept(prv.fill, idmix, pc.y & 0xFFu, offsetOf(pc))) {
            return 0.0;
        }
        return scaleAt(t, leaveAt(inst, sp, pc.y >> 16u, pcell), true);
    }
    var s = -1.0;
    if (fromRow != 0u) {
        s = capturedSize(fromRow, prv.head.y, k);
    }
    let held = heldBy(prv, same, k, idmix, tag, off) >= 0;
    return scaleAt(t, arriveAt(inst, held, s, c.y >> 16u, cell), false);
}

// --- the emitter table (CELL-SHRINK) --------------------------------------------------------

// `plants::cell_scale` at `ep.clock`.
fn sizeAt(time: f32, leaving: bool) -> f32 {
    let since = ep.clock - time;
    var r = 0.0;
    if (ep.grow > 0.0) {
        r = clamp(since / ep.grow, 0.0, 1.0);
    } else if (since >= 0.0) {
        r = 1.0;
    }
    let s = r * r * (3.0 - 2.0 * r);
    return select(s, 1.0 - s, leaving);
}

// The table entry of world cell `cell` (`world.wgsl`'s `cellEntry`), claimed if new; −1
// when none is free within `EMIT_PROBE` (32) steps.
fn claim(cell: vec3<u32>) -> i32 {
    let key = (cell.z * p.height + cell.y) * p.width + cell.x + 1u;
    let cap = ep.cap;
    var h = ((key * 0x9E3779B1u) >> (32u - min(firstTrailingBit(cap), 31u))) & (cap - 1u);
    var result = -1;
    for (var i = 0u; i < 32u && result < 0; i += 1u) {
        loop {
            let r = atomicCompareExchangeWeak(&table[h * 4u], 0u, key);
            if (r.exchanged || r.old_value == key) {
                result = i32(h);
                break;
            }
            if (r.old_value != 0u) {
                break;
            }
        }
        h = (h + 1u) & (cap - 1u);
    }
    return result;
}

fn code(share: f32, steps: f32) -> u32 {
    return 1u + u32(floor(clamp(share, 0.0, 1.0) * steps + 0.5));
}

// A changing cell: its size, when under whole. The crown edges toward it are `emit_edges`'.
fn lightCell(cell: vec3<u32>, leaving: bool, time: f32) {
    let size = sizeAt(time, leaving);
    if (size < 1.0) {
        let h = claim(cell);
        if (h >= 0) {
            atomicMax(&side[u32(h) * 4u + 2u], code(size, 125.0));
        }
    }
}

// One workgroup per changing slot: its arriving and leaving cells (`walk`'s split) into the
// table.
@compute @workgroup_size(64)
fn emit_plants(@builtin(workgroup_id) wg: vec3<u32>, @builtin(num_workgroups) groups: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let j = wg.y * groups.x + wg.x;
    if (j >= ep.jobs) {
        return;
    }
    let inst = instances[emitJobs[j]];
    let leavingAll = (inst.bits & LEAVING) != 0u;
    if ((inst.bits & ALIVE) == 0u || (!leavingAll && ((inst.bits & SETTLED_BIT) != 0u || sameState(inst)))) {
        return;
    }
    let species = (inst.bits >> 8u) & 0xFFu;
    let quarter = inst.bits & 3u;
    let idmix = mix64(vec2<u32>(inst.id_lo, inst.id_hi));
    let cur = sideOf(inst, false);
    let prv = sideOf(inst, true);
    let same = cur.shape == prv.shape;
    // The walk's times: from the sizes a retarget captured, if any.
    let fromRow = atomicLoad(&offsets[p.slot_cap + 1u + emitJobs[j]]);
    if (!leavingAll) {
        for (var k = li; k < cur.head.y; k += WG) {
            let c = lib[p.shapes + cur.head.x + k];
            let off = offsetOf(c);
            let cell = place(inst.anchor, quarter, off);
            let tag = c.y & 0xFFu;
            if (cell.x == OUTSIDE || !kept(cur.fill, idmix, tag, off)) {
                continue;
            }
            var s = -1.0;
            if (fromRow != 0u) {
                s = capturedSize(fromRow, prv.head.y, k);
            }
            let time = arriveAt(inst, heldBy(prv, same, k, idmix, tag, off) >= 0, s, c.y >> 16u, cell);
            if (time != SETTLED_TIME) {
                lightCell(cell, false, time);
            }
        }
    }
    for (var k = li; k < prv.head.y; k += WG) {
        let c = lib[p.shapes + prv.head.x + k];
        let off = offsetOf(c);
        let cell = place(inst.anchor, quarter, off);
        let tag = c.y & 0xFFu;
        if (cell.x == OUTSIDE || !kept(prv.fill, idmix, tag, off)) {
            continue;
        }
        if (!leavingAll) {
            var stays = false;
            if (same) {
                stays = kept(cur.fill, idmix, tag, off);
            } else {
                stays = holds(cur, idmix, off) >= 0;
            }
            if (stays) {
                continue;
            }
        }
        var s = -1.0;
        if (fromRow != 0u) {
            s = capturedPrevSize(fromRow, k);
        }
        lightCell(cell, true, leaveAt(inst, s, c.y >> 16u, cell));
    }
}

// RF-OUTLINE: each changing crown cell that a neighbour's open edge faces (`crown_edges`'
// bits 2-3), that edge at one less its size, the least where several meet (CELL-SHRINK).
@compute @workgroup_size(64)
fn emit_edges(@builtin(workgroup_id) wg: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let j = wg.y * ROW + wg.x;
    if (j >= arrayLength(&jobs)) { return; }
    let job = jobs[j];
    let entry = atomicLoad(&bins[2u * job.x]) + job.y + li;
    if (entry >= atomicLoad(&bins[2u * job.x + 1u])) { return; }
    let i = binCells[entry].z;
    let f = (edges[i] >> 2u) & 3u;
    if (f == 0u) {
        return;
    }
    let c = outCells[i];
    let size = sizeAt(bitcast<f32>(c.z), (c.y & 0x80000u) != 0u);
    let edge = 256u - code(1.0 - size, 254.0);
    let x = c.x & 4095u;
    let y = (c.x >> 12u) & 1023u;
    let z = c.x >> 22u;
    if ((f & 1u) != 0u) {
        // The neighbour at x - 1 shows its right edge toward the cell.
        let h = claim(vec3<u32>((x + p.width - 1u) % p.width, y, z));
        if (h >= 0) {
            atomicMax(&side[u32(h) * 4u + 1u], edge);
        }
    }
    if ((f & 2u) != 0u) {
        // The one at x + 1, its left.
        let h = claim(vec3<u32>((x + 1u) % p.width, y, z));
        if (h >= 0) {
            atomicMax(&side[u32(h) * 4u], edge);
        }
    }
}

// The host's entries, each a cell it merged already.
@compute @workgroup_size(64)
fn emit_extras(@builtin(global_invocation_id) id: vec3<u32>, @builtin(num_workgroups) groups: vec3<u32>) {
    let i = id.y * groups.x * 64u + id.x;
    if (i >= ep.extras) {
        return;
    }
    let e = extras[i];
    let key = e.x;
    if (key == 0u) {
        return;
    }
    let cell = key - 1u;
    let h = claim(vec3<u32>(cell % p.width, (cell / p.width) % p.height, cell / (p.width * p.height)));
    if (h < 0) {
        return;
    }
    let at = u32(h) * 4u;
    atomicStore(&table[at + 1u], e.y);
    atomicStore(&table[at + 2u], e.z);
    atomicOr(&side[at + 3u], e.w ^ 0x80000000u);
}

// Every entry's fourth word: the host's (no emission when it gave none), its crown edges
// (unless it carries a vine cell's old tile) and its plant size (`voxel::emit_word`).
@compute @workgroup_size(64)
fn emit_finish(@builtin(global_invocation_id) id: vec3<u32>, @builtin(num_workgroups) groups: vec3<u32>) {
    let h = id.y * groups.x * 64u + id.x;
    if (h >= ep.cap) {
        return;
    }
    let at = h * 4u;
    if (atomicLoad(&table[at]) == 0u) {
        return;
    }
    var w = atomicLoad(&side[at + 3u]) ^ 0x80000000u;
    if ((w & 0xFF0000u) == 0u) {
        for (var e = 0u; e < 2u; e += 1u) {
            let v = atomicLoad(&side[at + e]);
            if (v != 0u) {
                w |= (256u - v) << (8u * e);
            }
        }
    }
    let size = atomicLoad(&side[at + 2u]);
    if (size != 0u) {
        w = (w & ~(0x7Fu << 24u)) | (min(size, 127u) << 24u);
    }
    atomicStore(&table[at + 3u], w);
}

@compute @workgroup_size(64)
fn reset_pages(@builtin(workgroup_id) wg: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let j = slotOf(wg, li);
    if (j < arrayLength(&jobs)) {
        let job = jobs[j];
        atomicStore(&bins[2u * job.x], job.y);
        atomicStore(&bins[2u * job.x + 1u], job.y);
    }
}

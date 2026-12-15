// SENSOR (the drone's sensor view, `render_core/sensor.rs`): where plants hide an animal, that
// spot of the picture drawn in the plan view's cyber look, as if the drone had switched to
// another sensor there. Composed after `rcore_plan.wgsl`, whose model look (`planInk`,
// `planInkFilled`, `planScan`) and inputs it shares: `look` the treatment's style (the solid
// one, as configured), `cam` the core's camera, `surface` the core's surface, `waterZ` the
// water's depth, `colour` the frame's colour read (the mask pass's; a placeholder for the
// composite) and `sceneOut` the frame's colour written (the composite's; a placeholder for the
// mask pass). Then `rcore_sensor_layout.wgsl`, the record's layout. Its own: the record
// (`sensorRec`, the animal passes' and these passes' state), the atlas (`sensorAtlas`: per rect
// pixel the surface as the terrain alone left it and the frame's colour before the composite,
// per rect cell the distance's three planes), its parameters and, for the two single-workgroup
// passes, the indirect arguments the others are dispatched with (group 1).
//
// Wrysk's option B made tight (SENSOR-PROTO-3): round each chosen animal the plants hide, the
// patch is the pixels within its reach `d` of the animal's silhouette (its recorded pixels,
// hidden and visible; `d` a share of its box's height, a few pixels at least). Inside: the
// model's look of the ground behind the plants, of the chosen animals over it (filled more, so
// they read as bodies), of any other animal in sight as the plan view draws it, and the plants'
// own outlines, faded, over all. The patch's outer band breaks into the cyber look's own
// scanlines, and the patch eases in and out by the same rows (Wrysk's Scan).
//
// Stage 2, the cost: everything is in the frame's rects (see the layout), and each pass is
// dispatched over the rects' tiles alone. A frame:
// - `sensorArm` (one thread): armed if last frame's boxes found a chosen animal hidden or
//   easing; the snapshot's arguments (the rects' pixel tiles, or none).
// - `sensorSnapshot` (armed): clears the record's planes and keeps the surface's three words
//   the model look reads, before the life passes draw over it.
// - the animal passes record the chosen animals' fragments (`rcore_sensor_record.wgsl`).
// - `sensorBoxes` (one workgroup): each slot's ease steps toward 1 while its animal is hidden
//   and toward 0 when it is not; the patches (slots on screen with ease above 0); drawn if armed
//   and any; the other passes' arguments (or none: then nothing more runs).
// - `sensorMask` (cells): the frame's colour into the atlas, and each cell's seed (the reach of
//   the patch whose animal has a pixel in it); `sensorRows`, `sensorColumns` (cells): the
//   separable exact distance transform within R cells of each rect's cells; `sensor` (pixels):
//   the composite, eased per animal, marking its pixels for the temporal resolves.
//
// SENSOR-TRIM: the tiled passes (snapshot, mask, rows, columns, composite) take the head's
// words they read (the CPU's rects and plan, the boxes pass's eases, reaches and patches, none
// of which changes during them) into workgroup memory once a workgroup, so a pixel's or a
// cell's many reads of them are not each a trip to the record (an atomic load); and the
// composite's counts are added up in workgroup memory, one atomic each a workgroup into the
// record, not one a pixel into one word.

@group(0) @binding(13) var<storage, read_write> sensorRec: array<atomic<u32>>;
// mode: x the palette (0 the cyber look's, 1 the player's one colour; SENSOR-LOOKS), y the
// cell (pixels), z the distance's reach R (cells). tune: x the reach's share of the animal's
// height, y its least (pixels at 1080 lines), z the edge band's share of the reach, w the
// plant outlines' strength. more: x the animal's fill (times the solid treatment's), yzw the
// player's colour (linear).
struct SensorParams { mode: vec4<u32>, tune: vec4<f32>, more: vec4<f32> }
@group(0) @binding(14) var<uniform> sensorU: SensorParams;
// Per rect pixel (capacity A, the record's SENSOR_CAP_PX): the terrain's surface words x, y, z
// at 3i, the frame's colour (two pack2x16float) at 3A + 2i; per rect cell (capacity C) the
// mask, the rows' nearest and the distance, two f32 each, at 5A + 2C k + 2i.
@group(0) @binding(15) var<storage, read_write> sensorAtlas: array<u32>;
@group(1) @binding(0) var<storage, read_write> sensorArgs: array<u32>;

// A cell no patch's animal reaches.
const SENSOR_FAR = 1e4;
const SENSOR_NO_FIGURE = 0xffffffffu;

fn sensorWord(i: u32) -> u32 { return atomicLoad(&sensorRec[i]); }

// SENSOR-TRIM: the head's words up to the patches' end, as the tiled passes read them
// ([`sensorLoadHead`] first); and the composite's counts a workgroup (the patch's, hidden and
// visible pixels, then each slot's hidden pixels).
const SENSOR_HEAD_READ = 489u;
const SENSOR_TALLIES = 19u;
const_assert SENSOR_HEAD_READ == SENSOR_PATCHES + 1u + 8u * SENSOR_SLOTS;
const_assert SENSOR_TALLIES == 3u + SENSOR_SLOTS;
var<workgroup> sensorHeadWords: array<u32, 489>;
var<workgroup> sensorTally: array<atomic<u32>, 19>;

// A tiled pass's first step, by each of its 64 threads (`lane`), in uniform control flow.
fn sensorLoadHead(lane: u32) {
    for (var i = lane; i < SENSOR_HEAD_READ; i += 64u) {
        sensorHeadWords[i] = atomicLoad(&sensorRec[i]);
    }
    if (lane < SENSOR_TALLIES) { atomicStore(&sensorTally[lane], 0u); }
    workgroupBarrier();
}

// A head word, as the workgroup loaded it (tiled passes only).
fn sensorHead(i: u32) -> u32 { return sensorHeadWords[i]; }

fn sensorCapPx() -> u32 { return sensorHead(SENSOR_CAP_PX); }
fn sensorCell() -> i32 { return max(1, i32(sensorU.mode.y)); }
fn sensorEaseOf(slot: u32) -> f32 { return bitcast<f32>(sensorHead(SENSOR_EASE + slot)); }
fn sensorReachOf(slot: u32) -> f32 { return bitcast<f32>(sensorHead(SENSOR_REACH + slot)); }

// One rect: its screen origin and size (pixels, whole cells), its bases in the planes (pixels
// and cells) and its first pixel and cell tiles.
struct SensorRect { origin: vec2<i32>, size: vec2<i32>, px: u32, cells: u32, pxTile: u32, cellTile: u32 }

fn sensorRectAt(k: u32) -> SensorRect {
    let r = SENSOR_RECT + SENSOR_RECT_WORDS * k;
    return SensorRect(vec2<i32>(i32(sensorHead(r)), i32(sensorHead(r + 1u))), vec2<i32>(i32(sensorHead(r + 2u)), i32(sensorHead(r + 3u))),
        sensorHead(r + 4u), sensorHead(r + 5u), sensorHead(r + 6u), sensorHead(r + 7u));
}

// A tiled dispatch's workgroup: whether it holds a pixel (or with `cells` a cell) of a rect,
// the rect, and that pixel's (cell's) place in the rect.
struct SensorTile { ok: bool, rect: SensorRect, local: vec2<i32> }

fn sensorTile(wid: vec3<u32>, lid: vec3<u32>, cells: bool) -> SensorTile {
    let tile = wid.x + wid.y * SENSOR_TILE_ROW;
    var out = SensorTile(false, sensorRectAt(0u), vec2(0));
    if (tile < sensorHead(select(SENSOR_PX_TILES, SENSOR_CELL_TILES, cells))) {
        let n = min(sensorHead(SENSOR_RECTS), SENSOR_MOST_RECTS);
        var k = 0u;
        for (var j = 1u; j < n; j++) {
            if (tile >= sensorHead(SENSOR_RECT + SENSOR_RECT_WORDS * j + select(6u, 7u, cells))) { k = j; }
        }
        let r = sensorRectAt(k);
        let dims = r.size / select(1, sensorCell(), cells);
        let across = (dims.x + 7) / 8;
        let t = i32(tile - select(r.pxTile, r.cellTile, cells));
        let local = vec2(t % across, t / across) * 8 + vec2<i32>(lid.xy);
        out = SensorTile(all(local < dims), r, local);
    }
    return out;
}

// Picture pixel `q` (held in the picture `dims` and in rect `r`): its index in the planes.
fn sensorIndex(r: SensorRect, q: vec2<i32>, dims: vec2<i32>) -> u32 {
    let l = clamp(clamp(q, vec2(0), dims - 1) - r.origin, vec2(0), r.size - 1);
    return r.px + u32(l.y) * u32(r.size.x) + u32(l.x);
}

// Rect-local cell `q` of rect `r` (held in it): its index in a cell plane.
fn sensorCellIndex(r: SensorRect, q: vec2<i32>) -> u32 {
    let dims = r.size / sensorCell();
    let l = clamp(q, vec2(0), dims - 1);
    return r.cells + u32(l.y) * u32(dims.x) + u32(l.x);
}

fn sensorPlane(k: u32) -> u32 { return 5u * sensorCapPx() + 2u * sensorHead(SENSOR_CAP_CELLS) * k; }

fn sensorCellAt(k: u32, i: u32) -> vec2<f32> {
    let b = sensorPlane(k) + 2u * i;
    return vec2(bitcast<f32>(sensorAtlas[b]), bitcast<f32>(sensorAtlas[b + 1u]));
}

fn sensorCellPut(k: u32, i: u32, v: vec2<f32>) {
    let b = sensorPlane(k) + 2u * i;
    sensorAtlas[b] = bitcast<u32>(v.x);
    sensorAtlas[b + 1u] = bitcast<u32>(v.y);
}

// The frame's colour at index `i`, as the mask pass kept it.
fn sensorBefore(i: u32) -> vec4<f32> {
    let b = 3u * sensorCapPx() + 2u * i;
    return vec4(unpack2x16float(sensorAtlas[b]), unpack2x16float(sensorAtlas[b + 1u]));
}

// The surface as the terrain alone left it at index `i` (the water's depth at `p`).
fn sensorGround(i: u32, p: vec2<i32>) -> Hit {
    return hitOf(vec4(sensorAtlas[3u * i], sensorAtlas[3u * i + 1u], sensorAtlas[3u * i + 2u], 0u), textureLoad(waterZ, p, 0).r);
}

// One pixel of the animals' record: the nearest chosen animal's fragment there (kind 3, or
// kind 0 for none), its unlit colour, whether the plants hid it, and its slot.
struct SensorPx {
    hit: Hit,
    colour: vec3<f32>,
    hidden: bool,
    slot: u32,
}

fn sensorAt(i: u32) -> SensorPx {
    let key = sensorWord(SENSOR_HEAD + i);
    var out = SensorPx(Hit(0u, 0u, 0u, 1e30), vec3(0.0), false, SENSOR_NONE);
    if (key != 0u) {
        let info = sensorWord(SENSOR_HEAD + sensorCapPx() + i);
        let c = vec3<f32>(vec3(info, info >> 7u, info >> 14u) & vec3(127u)) / 127.0;
        // The core's face numbering: a top, an x side, a z side (`rcore.wgsl`'s surface).
        let face = array(1u, 4u, 2u)[min((info >> 21u) & 3u, 2u)];
        out = SensorPx(Hit(0u, 3u, face, bitcast<f32>(~key)), c * c, ((info >> 23u) & 1u) != 0u, (info >> 24u) & 63u);
    }
    return out;
}

// The model's look of the chosen animal at `p` (`a`, kind 3): its neighbours from the record,
// every chosen animal one figure (`cell` 0) except across a break in depth, which the plan's
// `boundary` then edges as it edges two figures. Its faces filled `sensorU.more.x` times the
// solid treatment's, lit by face as the plan look lights them, so it reads as a body.
fn sensorAnimalInk(p: vec2<i32>, dims: vec2<i32>, r: SensorRect, a: SensorPx) -> vec3<f32> {
    let radius = planRadius(dims);
    var n: array<Hit, 4>;
    var others: array<vec3<f32>, 4>;
    for (var i = 0; i < 4; i++) {
        let o = sensorAt(sensorIndex(r, planNeighbour(p, i, radius, dims), dims));
        var h = o.hit;
        if (h.kind == 3u && abs(h.depth - a.hit.depth) > max(0.5, 0.015 * a.hit.depth)) { h.cell = 1u; }
        n[i] = h;
        others[i] = o.colour;
    }
    return planInkFilled(p, dims, a.hit, n, a.colour, others, sensorU.more.x);
}

// The model's look of what the terrain alone left at `p` (the ground behind the plants).
fn sensorGroundInk(p: vec2<i32>, dims: vec2<i32>, r: SensorRect, i: u32) -> vec3<f32> {
    let h = sensorGround(i, p);
    var ink = look.dark.rgb;
    if (h.kind != 0u) {
        let radius = planRadius(dims);
        var n: array<Hit, 4>;
        var others: array<vec3<f32>, 4>;
        for (var k = 0; k < 4; k++) {
            let q = planNeighbour(p, k, radius, dims);
            let j = sensorIndex(r, q, dims);
            n[k] = sensorGround(j, q);
            others[k] = sensorBefore(j).rgb;
        }
        ink = planInk(p, dims, h, n, sensorBefore(i).rgb, others);
    }
    return ink;
}

// The plan view's own look of a visible animal not chosen at `p` (`h`, the frame's surface),
// from the frame's surface and colour, as the plan view draws it.
fn sensorLifeInk(p: vec2<i32>, dims: vec2<i32>, r: SensorRect, i: u32, h: Hit) -> vec3<f32> {
    let radius = planRadius(dims);
    var n: array<Hit, 4>;
    var others: array<vec3<f32>, 4>;
    for (var k = 0; k < 4; k++) {
        let q = planNeighbour(p, k, radius, dims);
        n[k] = hit(q);
        others[k] = sensorBefore(sensorIndex(r, q, dims)).rgb;
    }
    return planInk(p, dims, h, n, sensorBefore(i).rgb, others);
}

// A plant's (or ground cover's) outline at `p`, 0 or 1: wherever the plan's `boundary` draws
// a line (a change of kind or face, and between two plant cells) and at a break in depth
// between it and its neighbour (the composite draws it at the plant outlines' strength).
fn sensorPlantEdge(p: vec2<i32>, dims: vec2<i32>, h: Hit) -> f32 {
    let radius = planRadius(dims);
    var edge = 0.0;
    for (var i = 0; i < 4; i++) {
        let n = hit(planNeighbour(p, i, radius, dims));
        let gap = abs(n.depth - h.depth) > max(0.5, 0.015 * h.depth);
        if (boundary(h, n) > 0.0 || gap) { edge = 1.0; }
    }
    return edge;
}

struct SensorPatch { lo: vec2<i32>, hi: vec2<i32>, slot: u32 }

fn sensorPatchCount() -> u32 { return min(sensorHead(SENSOR_PATCHES), SENSOR_SLOTS); }

fn sensorPatchAt(k: u32) -> SensorPatch {
    let b = SENSOR_PATCHES + 1u + 8u * k;
    let lo = vec2(bitcast<i32>(sensorHead(b)), bitcast<i32>(sensorHead(b + 1u)));
    let hi = vec2(bitcast<i32>(sensorHead(b + 2u)), bitcast<i32>(sensorHead(b + 3u)));
    return SensorPatch(lo, hi, sensorHead(b + 4u));
}

// Whether the pixels `lo` to `hi` (inclusive) meet a patch's grown box.
fn sensorNearPatch(lo: vec2<i32>, hi: vec2<i32>) -> bool {
    var near = false;
    for (var k = 0u; k < sensorPatchCount(); k++) {
        let pa = sensorPatchAt(k);
        if (all(hi >= pa.lo) && all(lo <= pa.hi)) { near = true; }
    }
    return near;
}

var<workgroup> sensorFound: atomic<u32>;
var<workgroup> sensorAny: atomic<u32>;

// A tiled dispatch's arguments for `n` tiles (none: no workgroup).
fn sensorTiled(at: u32, n: u32) {
    sensorArgs[at] = min(n, SENSOR_TILE_ROW);
    sensorArgs[at + 1u] = select(1u, (n + SENSOR_TILE_ROW - 1u) / SENSOR_TILE_ROW, n > 0u);
    sensorArgs[at + 2u] = 1u;
}

// Armed this frame if last frame's boxes found a chosen animal hidden or easing: the planes
// are cleared and written, and the snapshot runs (its arguments at 0).
@compute @workgroup_size(1)
fn sensorArm() {
    let armed = sensorWord(SENSOR_ACTIVE) != 0u;
    atomicStore(&sensorRec[SENSOR_ARMED], select(0u, 1u, armed));
    atomicStore(&sensorRec[SENSOR_DRAWN], 0u);
    sensorTiled(0u, select(0u, sensorWord(SENSOR_PX_TILES), armed));
}

// A rect pixel's planes cleared, and the surface's words the model look reads kept as the
// terrain alone left them (before the life passes).
@compute @workgroup_size(8, 8)
fn sensorSnapshot(@builtin(workgroup_id) wid: vec3<u32>, @builtin(local_invocation_id) lid: vec3<u32>,
    @builtin(local_invocation_index) lane: u32) {
    sensorLoadHead(lane);
    let t = sensorTile(wid, lid, false);
    if (!t.ok) { return; }
    let dims = vec2<i32>(textureDimensions(surface));
    let p = t.rect.origin + t.local;
    let i = t.rect.px + u32(t.local.y) * u32(t.rect.size.x) + u32(t.local.x);
    atomicStore(&sensorRec[SENSOR_HEAD + i], 0u);
    atomicStore(&sensorRec[SENSOR_HEAD + sensorCapPx() + i], 0u);
    var s = vec4(0u);
    if (all(p < dims)) { s = textureLoad(surface, p, 0); }
    sensorAtlas[3u * i] = s.x;
    sensorAtlas[3u * i + 1u] = s.y;
    sensorAtlas[3u * i + 2u] = s.z;
}

// Each slot's ease steps toward 1 while its animal has a hidden fragment and toward 0 while it
// has none or is no longer chosen; a slot on screen with ease above 0 has a patch: its reach (the tune's share of its
// box's height, at least the tune's least, at most R - 2 cells) and its box grown by the reach
// and two cells, in the picture. Drawn if armed and any; the other passes' arguments (cells at
// 3, pixels at 6). One workgroup.
@compute @workgroup_size(64)
fn sensorBoxes(@builtin(local_invocation_index) s: u32) {
    if (s == 0u) {
        atomicStore(&sensorFound, 0u);
        atomicStore(&sensorAny, 0u);
    }
    workgroupBarrier();
    let dims = vec2<i32>(textureDimensions(surface));
    if (s < SENSOR_SLOTS) {
        let b = SENSOR_BOXES + 4u * s;
        let on = sensorWord(b + 2u) != 0u;
        let wanted = ((sensorWord(SENSOR_WANTED) >> s) & 1u) != 0u;
        let hidden = wanted && sensorWord(SENSOR_HIDDEN_FRAGMENTS + s) != 0u;
        let step = bitcast<f32>(sensorWord(SENSOR_STEP));
        let ease = clamp(bitcast<f32>(sensorWord(SENSOR_EASE + s)) + select(-step, step, hidden), 0.0, 1.0);
        atomicStore(&sensorRec[SENSOR_EASE + s], bitcast<u32>(ease));
        if (hidden || ease > 0.0) { atomicStore(&sensorAny, 1u); }
        var reach = 0.0;
        if (on && ease > 0.0) {
            let lo = vec2<i32>(vec2(65535u - sensorWord(b), 65535u - sensorWord(b + 1u)));
            let hi = vec2<i32>(vec2(sensorWord(b + 2u), sensorWord(b + 3u))) - 1;
            let cell = f32(sensorCell());
            let most = f32(max(sensorU.mode.z, 3u) - 2u) * cell;
            let least = sensorU.tune.y * f32(dims.y) / 1080.0;
            reach = min(max(sensorU.tune.x * f32(hi.y - lo.y + 1), least), most);
            let grow = i32(ceil(reach + 2.0 * cell));
            let k = atomicAdd(&sensorFound, 1u);
            let e = SENSOR_PATCHES + 1u + 8u * k;
            let glo = max(lo - grow, vec2(0));
            let ghi = min(hi + grow, dims - 1);
            atomicStore(&sensorRec[e], bitcast<u32>(glo.x));
            atomicStore(&sensorRec[e + 1u], bitcast<u32>(glo.y));
            atomicStore(&sensorRec[e + 2u], bitcast<u32>(ghi.x));
            atomicStore(&sensorRec[e + 3u], bitcast<u32>(ghi.y));
            atomicStore(&sensorRec[e + 4u], s);
        }
        atomicStore(&sensorRec[SENSOR_REACH + s], bitcast<u32>(reach));
    }
    workgroupBarrier();
    if (s == 0u) {
        let found = atomicLoad(&sensorFound);
        let drawn = sensorWord(SENSOR_ARMED) != 0u && found > 0u;
        atomicStore(&sensorRec[SENSOR_PATCHES], found);
        atomicStore(&sensorRec[SENSOR_ACTIVE], atomicLoad(&sensorAny));
        atomicStore(&sensorRec[SENSOR_DRAWN], select(0u, 1u, drawn));
        sensorTiled(3u, select(0u, sensorWord(SENSOR_CELL_TILES), drawn));
        sensorTiled(6u, select(0u, sensorWord(SENSOR_PX_TILES), drawn));
    }
}

// A cell: the frame's colour of its pixels kept in the atlas (the composite reads it, and its
// neighbours', while it writes the frame), and its seed: the reach and slot (plus one) of the
// patch whose animal has a pixel in it (the most reach of them), else none.
@compute @workgroup_size(8, 8)
fn sensorMask(@builtin(workgroup_id) wid: vec3<u32>, @builtin(local_invocation_id) lid: vec3<u32>,
    @builtin(local_invocation_index) lane: u32) {
    sensorLoadHead(lane);
    let t = sensorTile(wid, lid, true);
    if (!t.ok) { return; }
    let dims = vec2<i32>(textureDimensions(surface));
    let c = sensorCell();
    let lo = t.rect.origin + t.local * c;
    let hi = min(lo + c, dims) - 1;
    let near = sensorNearPatch(lo, hi);
    var seed = vec2(0.0);
    for (var y = lo.y; y <= hi.y; y++) {
        for (var x = lo.x; x <= hi.x; x++) {
            let q = vec2(x, y);
            let i = sensorIndex(t.rect, q, dims);
            let rgba = textureLoad(colour, q, 0);
            let b = 3u * sensorCapPx() + 2u * i;
            sensorAtlas[b] = pack2x16float(rgba.rg);
            sensorAtlas[b + 1u] = pack2x16float(rgba.ba);
            if (near) {
                let a = sensorAt(i);
                if (a.hit.kind == 3u && a.slot < SENSOR_SLOTS) {
                    let reach = sensorReachOf(a.slot);
                    if (reach > seed.x) { seed = vec2(reach, f32(a.slot + 1u)); }
                }
            }
        }
    }
    sensorCellPut(0u, sensorCellIndex(t.rect, t.local), seed);
}

// Along a cell's row (in its rect), the seeded cell within R cells whose patch edge is
// nearest: its distance (cells) and its slot plus one (0: none).
@compute @workgroup_size(8, 8)
fn sensorRows(@builtin(workgroup_id) wid: vec3<u32>, @builtin(local_invocation_id) lid: vec3<u32>,
    @builtin(local_invocation_index) lane: u32) {
    sensorLoadHead(lane);
    let t = sensorTile(wid, lid, true);
    if (!t.ok) { return; }
    let c = sensorCell();
    let cells = t.rect.size / c;
    let at = t.rect.origin + t.local * c;
    var best = vec2(0.0);
    if (sensorNearPatch(at, at + c - 1)) {
        let reach = i32(sensorU.mode.z);
        var score = SENSOR_FAR;
        for (var x = max(t.local.x - reach, 0); x <= min(t.local.x + reach, cells.x - 1); x++) {
            let m = sensorCellAt(0u, sensorCellIndex(t.rect, vec2(x, t.local.y)));
            let away = f32(abs(x - t.local.x));
            if (m.x > 0.0 && away * f32(c) - m.x < score) {
                score = away * f32(c) - m.x;
                best = vec2(away, m.y);
            }
        }
    }
    sensorCellPut(1u, sensorCellIndex(t.rect, t.local), best);
}

// Along a cell's column (in its rect), of the rows' nearest within R cells: the least distance
// to a patch's edge (pixels, from cell centres; less than 0 inside) and that patch's slot plus
// one. Exact for one reach (one animal, or animals alike in height); with several, near enough.
@compute @workgroup_size(8, 8)
fn sensorColumns(@builtin(workgroup_id) wid: vec3<u32>, @builtin(local_invocation_id) lid: vec3<u32>,
    @builtin(local_invocation_index) lane: u32) {
    sensorLoadHead(lane);
    let t = sensorTile(wid, lid, true);
    if (!t.ok) { return; }
    let c = sensorCell();
    let cells = t.rect.size / c;
    let at = t.rect.origin + t.local * c;
    var best = vec2(SENSOR_FAR, 0.0);
    if (sensorNearPatch(at, at + c - 1)) {
        let reach = i32(sensorU.mode.z);
        for (var y = max(t.local.y - reach, 0); y <= min(t.local.y + reach, cells.y - 1); y++) {
            let r = sensorCellAt(1u, sensorCellIndex(t.rect, vec2(t.local.x, y)));
            if (r.y > 0.0) {
                let edge = f32(c) * length(vec2(r.x, f32(y - t.local.y))) - sensorReachOf(u32(r.y) - 1u);
                if (edge < best.x) { best = vec2(edge, r.y); }
            }
        }
    }
    sensorCellPut(2u, sensorCellIndex(t.rect, t.local), best);
}

// The distance to the patches' edge at rect-local pixel `l` of `r` (bilinear between cell
// centres; pixels, less than 0 inside) and the slot plus one of its nearest corner (0: none).
fn sensorField(r: SensorRect, l: vec2<i32>) -> vec2<f32> {
    let u = (vec2<f32>(l) + 0.5) / f32(sensorCell()) - 0.5;
    let i = vec2<i32>(floor(u));
    let f = u - floor(u);
    let a = sensorCellAt(2u, sensorCellIndex(r, i));
    let b = sensorCellAt(2u, sensorCellIndex(r, i + vec2(1, 0)));
    let d = sensorCellAt(2u, sensorCellIndex(r, i + vec2(0, 1)));
    let e = sensorCellAt(2u, sensorCellIndex(r, i + vec2(1, 1)));
    var slot = 0.0;
    var least = SENSOR_FAR;
    var corners = array(a, b, d, e);
    for (var k = 0; k < 4; k++) {
        let v = corners[k];
        if (v.y > 0.0 && v.x < least) {
            least = v.x;
            slot = v.y;
        }
    }
    return vec2(mix(mix(a.x, b.x, f.x), mix(d.x, e.x, f.x), f.y), slot);
}

// The scanline row `p` falls in, as its share of the edge (0..1, a fixed order of 8 rows of the
// plan view's own scan period, so neighbouring rows go far apart): the outer band keeps a row
// while `t` (0 at the band's inside, 1 at the patch's edge) is under it, and a patch easing in
// shows a row once its ease passes one minus it.
fn sensorRowKeep(p: vec2<i32>, dims: vec2<i32>) -> f32 {
    let period = max(2.0, 3.0 * f32(dims.y) / 1080.0);
    let row = u32(floor(f32(p.y) / period)) % 8u;
    var order = array(0.0, 4.0, 2.0, 6.0, 1.0, 5.0, 3.0, 7.0);
    return (order[row] + 0.5) / 8.0;
}

// Wrysk's edge, Scan (card 20261214-z6gb9): the patch breaks into the cyber look's own
// horizontal scanlines, like a sensor feed at its border, and eases in and out the same way.
// How much of row `keep`'s pixel a patch at `ease` shows over time: the rows come in one by one
// across the ease (the last 1/16 of each soft, so no row snaps), all of them at ease 1.
fn sensorRowEase(keep: f32, ease: f32) -> f32 {
    return smoothstep(1.0 - keep - 0.0625, 1.0 - keep + 0.0625, ease);
}

// How much of the patches covers `p` (x, 0..1) and the patch's ease there for its row (w). The
// band is the outer `tune.z` of the reach: across it whole rows of the cyber look give way to
// the normal picture, more toward the outside, in the fixed order of rows (no noise, the rows
// fixed to the screen like a monitor's).
fn sensorCover(p: vec2<i32>, dims: vec2<i32>, r: SensorRect, l: vec2<i32>) -> vec2<f32> {
    let f = sensorField(r, l);
    var out = vec2(0.0);
    if (f.y > 0.0 && f.x < 0.0) {
        let slot = u32(f.y) - 1u;
        let reach = sensorReachOf(slot);
        let band = max(sensorU.tune.z * reach, 1.0);
        let t = clamp((f.x + band) / band, 0.0, 1.0);
        let keep = sensorRowKeep(p, dims);
        let soft = 0.5 / band;
        let cover = 1.0 - smoothstep(keep - soft, keep + soft, t);
        out = vec2(cover, select(0.0, sensorRowEase(keep, sensorEaseOf(slot)), reach > 0.0));
    }
    return out;
}

// SENSOR-LOOKS (look question 5): the patch's colour `c` in the palette asked for. The
// cyber look's own; or the player's one colour, a monochrome feed: a tone of that colour of
// the cyber look's luminance, from black up to the colour itself (no brighter, so no tone
// goes toward white, which is taken).
fn sensorPalette(c: vec3<f32>) -> vec3<f32> {
    var out = c;
    if (sensorU.mode.x == 1u) {
        let ink = sensorU.more.yzw;
        let luma = vec3(0.2126, 0.7152, 0.0722);
        out = ink * clamp(dot(max(c, vec3(0.0)), luma) / max(dot(ink, luma), 1e-4), 0.0, 1.0);
    }
    return out;
}

@compute @workgroup_size(8, 8)
fn sensor(@builtin(workgroup_id) wid: vec3<u32>, @builtin(local_invocation_id) lid: vec3<u32>,
    @builtin(local_invocation_index) lane: u32) {
    sensorLoadHead(lane);
    sensorCompositeAt(wid, lid);
    workgroupBarrier();
    // The workgroup's counts into the record: the patch's, hidden and visible pixels at
    // SENSOR_COUNT_PATCH.., each slot's hidden pixels at SENSOR_HIDDEN_PIXELS.
    if (lane < SENSOR_TALLIES) {
        let n = atomicLoad(&sensorTally[lane]);
        if (n != 0u) { atomicAdd(&sensorRec[select(SENSOR_HIDDEN_PIXELS + lane - 3u, SENSOR_COUNT_PATCH + lane, lane < 3u)], n); }
    }
}

// The composite at one pixel (its counts into the workgroup's tallies).
fn sensorCompositeAt(wid: vec3<u32>, lid: vec3<u32>) {
    let t = sensorTile(wid, lid, false);
    let dims = vec2<i32>(textureDimensions(surface));
    let p = t.rect.origin + t.local;
    if (!t.ok || any(p >= dims)) { return; }
    let i = t.rect.px + u32(t.local.y) * u32(t.rect.size.x) + u32(t.local.x);
    let a = sensorAt(i);
    if (a.hit.kind == 3u) {
        if (a.hidden) {
            atomicAdd(&sensorTally[1], 1u);
            if (a.slot < SENSOR_SLOTS) { atomicAdd(&sensorTally[3u + a.slot], 1u); }
        } else {
            atomicAdd(&sensorTally[2], 1u);
        }
    }
    if (!sensorNearPatch(p, p)) { return; }
    var cover = sensorCover(p, dims, t.rect, t.local);
    // A patch's own animal is always inside it.
    if (a.hit.kind == 3u && a.slot < SENSOR_SLOTS && sensorReachOf(a.slot) > 0.0) {
        cover = vec2(1.0, sensorRowEase(sensorRowKeep(p, dims), sensorEaseOf(a.slot)));
    }
    if (cover.x > 0.0 && cover.y > 0.0) {
        atomicAdd(&sensorTally[0], 1u);
        atomicOr(&sensorRec[SENSOR_HEAD + sensorCapPx() + i], SENSOR_MARK_BIT);
        let normal = sensorBefore(i);
        var cyber = sensorGroundInk(p, dims, t.rect, i);
        if (a.hit.kind == 3u) { cyber = sensorAnimalInk(p, dims, t.rect, a); }
        let h = hit(p);
        // An animal not chosen, in sight and nearer than any chosen one here: the plan view's
        // own look of it, from the frame.
        let near = a.hit.kind != 3u || h.depth < a.hit.depth - max(0.5, 0.015 * a.hit.depth);
        if (h.kind == 3u && h.cell != SENSOR_NO_FIGURE && near) { cyber = sensorLifeInk(p, dims, t.rect, i, h); }
        // A plant, or ground cover or a building (a figure that names no animal): its
        // outline only, faded, in its own hue.
        let plant = h.kind == 2u || (h.kind == 3u && h.cell == SENSOR_NO_FIGURE);
        if (plant) {
            let edge = sensorPlantEdge(p, dims, h);
            let own = normal.rgb;
            let hue = mix(own / max(max(own.r, max(own.g, own.b)), 0.006), vec3(1.0), 0.075);
            cyber = mix(cyber, look.dark.rgb + hue * look.style.y, edge * sensorU.tune.w);
        }
        let rgb = mix(normal.rgb, sensorPalette(cyber * planScan(p.y, u32(dims.y))), cover.x * cover.y);
        textureStore(sceneOut, p, vec4(rgb, normal.a));
    }
}

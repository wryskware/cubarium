// SENSOR (the drone's sensor view, `render_core/sensor.rs`): where plants hide an animal, that
// spot of the picture drawn in the plan view's cyber look, as if the drone had switched to
// another sensor there. Composed after `rcore_plan.wgsl`, whose model look (`planInkFilled`,
// `planScan`) and inputs it shares: `look` the treatment's style (the solid one, as
// configured), `cam` the core's camera, `surface` the core's surface with the life passes'
// plants and figures, `waterZ` the water's depth, `colour` the frame's colour before this pass
// (a copy), and `sceneOut` the frame's colour, written here. Its own: the surface as the
// terrain alone left it (`groundSurface`, a copy taken before the life passes), the animals'
// record (`rcore_sensor_record.wgsl`, which says its layout), its parameters, and in group 1
// the two cell images a pass reads and writes.
//
// SENSOR-PROTO-3, Wrysk's option B made tight: round each chosen animal the plants hide, the
// patch is the pixels within its reach `d` of the animal's silhouette (its recorded pixels,
// hidden and visible; `d` a share of its box's height, a few pixels at least). Inside: the
// model's look of the ground behind the plants, of the animals (hidden and visible) over it,
// filled more so they read as bodies, and the plants' own outlines, faded, over all. The
// patch's outer band (a share of `d`) goes over to the normal picture one of three ways
// (`SensorEdge`, for Wrysk to pick from): a fade, the fade with a rim line, or scanlines.
//
// The distance, cheaply, at a cell of `c` pixels (4 at 1080 lines) and only inside each
// patch's grown box (`sensorBoxes` lists them): `sensorMask` marks the cells holding a pixel of
// a patch's animal (c*c record pixels a cell, at most 64), `sensorRows` finds along its row the
// nearest marked cell within `R` cells (2R+1 = 63 reads), `sensorColumns` the nearest by
// Euclidean distance along its column of those (63 reads), the separable exact distance
// transform within `R`; `sensor` reads it bilinearly (4 reads). The reach is clamped to
// R - 2 cells so the transform always sees past it.

@group(0) @binding(12) var groundSurface: texture_2d<u32>;
@group(0) @binding(13) var<storage, read_write> sensorRec: array<atomic<u32>>;
// mode: x the edge (0 a fade, 1 a rim, 2 scanlines), y the cell (pixels), z the distance's
// reach R (cells). tune: x the reach's share of the animal's height, y its least (pixels at
// 1080 lines), z the edge band's share of the reach, w the plant outlines' strength. more: x
// the animal's fill (times the solid treatment's).
struct SensorParams { mode: vec4<u32>, tune: vec4<f32>, more: vec4<f32> }
@group(0) @binding(14) var<uniform> sensorU: SensorParams;
// The cell image the pass reads (a cell pass's input, the composite's distance) and the one it
// writes (the composite writes none: it is bound an unused one).
@group(1) @binding(0) var cellIn: texture_2d<f32>;
@group(1) @binding(1) var cellOut: texture_storage_2d<rg32float, write>;

const SENSOR_SLOTS = 63u;
const SENSOR_BOXES = 64u;
const SENSOR_HIDDEN_FRAGMENTS = 320u;
const SENSOR_HIDDEN_PIXELS = 384u;
const SENSOR_COUNT_PATCH = 448u;
const SENSOR_COUNT_HIDDEN = 449u;
const SENSOR_COUNT_VISIBLE = 450u;
const SENSOR_HEAD = 1232u;
// This frame's patches (`sensorBoxes`): a count, then 8 words a patch: its grown box (first
// and last pixel, inclusive, as i32), its reach (f32 bits) and its slot.
const SENSOR_PATCHES = 720u;
// A cell no patch's animal reaches.
const SENSOR_FAR = 1e4;
const SENSOR_NO_FIGURE = 0xffffffffu;

// One pixel of the animals' record: the nearest animal fragment there (kind 3, or kind 0 for
// none), its unlit colour, whether the plants hid it, and its slot.
struct SensorPx {
    hit: Hit,
    colour: vec3<f32>,
    hidden: bool,
    slot: u32,
}

fn sensorAt(q: vec2<i32>, dims: vec2<i32>) -> SensorPx {
    let pixels = u32(dims.x) * u32(dims.y);
    let i = u32(q.y) * u32(dims.x) + u32(q.x);
    let key = atomicLoad(&sensorRec[SENSOR_HEAD + i]);
    var out = SensorPx(Hit(0u, 0u, 0u, 1e30), vec3(0.0), false, 63u);
    if (key != 0u) {
        let info = atomicLoad(&sensorRec[SENSOR_HEAD + pixels + i]);
        let c = vec3<f32>(vec3(info, info >> 7u, info >> 14u) & vec3(127u)) / 127.0;
        // The core's face numbering: a top, an x side, a z side (`rcore.wgsl`'s surface).
        let face = array(1u, 4u, 2u)[min((info >> 21u) & 3u, 2u)];
        out = SensorPx(Hit(0u, 3u, face, bitcast<f32>(~key)), c * c, ((info >> 23u) & 1u) != 0u, (info >> 24u) & 63u);
    }
    return out;
}

// The model's look of the animal at `p` (`a`, kind 3): its neighbours from the record, every
// animal one figure (`cell` 0) except across a break in depth, which the plan's `boundary`
// then edges as it edges two figures. Its faces filled `sensorU.more.x` times the solid
// treatment's, lit by face as the plan look lights them, so it reads as a body.
fn sensorAnimalInk(p: vec2<i32>, dims: vec2<i32>, a: SensorPx) -> vec3<f32> {
    let radius = planRadius(dims);
    var n: array<Hit, 4>;
    var others: array<vec3<f32>, 4>;
    for (var i = 0; i < 4; i++) {
        let r = sensorAt(planNeighbour(p, i, radius, dims), dims);
        var h = r.hit;
        if (h.kind == 3u && abs(h.depth - a.hit.depth) > max(0.5, 0.015 * a.hit.depth)) { h.cell = 1u; }
        n[i] = h;
        others[i] = r.colour;
    }
    return planInkFilled(p, dims, a.hit, n, a.colour, others, sensorU.more.x);
}

// The model's look of what the terrain alone left at `p` (the ground behind the plants).
fn sensorGroundInk(p: vec2<i32>, dims: vec2<i32>) -> vec3<f32> {
    let h = hitOf(textureLoad(groundSurface, p, 0), textureLoad(waterZ, p, 0).r);
    var ink = look.dark.rgb;
    if (h.kind != 0u) {
        let radius = planRadius(dims);
        var n: array<Hit, 4>;
        var others: array<vec3<f32>, 4>;
        for (var i = 0; i < 4; i++) {
            let q = planNeighbour(p, i, radius, dims);
            n[i] = hitOf(textureLoad(groundSurface, q, 0), textureLoad(waterZ, q, 0).r);
            others[i] = textureLoad(colour, q, 0).rgb;
        }
        ink = planInk(p, dims, h, n, textureLoad(colour, p, 0).rgb, others);
    }
    return ink;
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

struct SensorPatch { lo: vec2<i32>, hi: vec2<i32>, reach: f32, slot: u32 }

fn sensorPatchCount() -> u32 { return min(atomicLoad(&sensorRec[SENSOR_PATCHES]), SENSOR_SLOTS); }

fn sensorPatchAt(k: u32) -> SensorPatch {
    let b = SENSOR_PATCHES + 1u + 8u * k;
    let lo = vec2(bitcast<i32>(atomicLoad(&sensorRec[b])), bitcast<i32>(atomicLoad(&sensorRec[b + 1u])));
    let hi = vec2(bitcast<i32>(atomicLoad(&sensorRec[b + 2u])), bitcast<i32>(atomicLoad(&sensorRec[b + 3u])));
    return SensorPatch(lo, hi, bitcast<f32>(atomicLoad(&sensorRec[b + 4u])), atomicLoad(&sensorRec[b + 5u]));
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

// The reach of the patch whose animal has slot `slot` (0: none).
fn sensorReachOf(slot: u32) -> f32 {
    var reach = 0.0;
    for (var k = 0u; k < sensorPatchCount(); k++) {
        let pa = sensorPatchAt(k);
        if (pa.slot == slot) { reach = pa.reach; }
    }
    return reach;
}

fn sensorCell() -> i32 { return max(1, i32(sensorU.mode.y)); }

var<workgroup> sensorFound: atomic<u32>;

// The patches this frame: each slot with a hidden fragment, its reach (the tune's share of its
// box's height, at least the tune's least, at most R - 2 cells) and its box grown by the reach
// and two cells, in the picture. One workgroup.
@compute @workgroup_size(64)
fn sensorBoxes(@builtin(local_invocation_index) s: u32) {
    if (s == 0u) { atomicStore(&sensorFound, 0u); }
    workgroupBarrier();
    let dims = vec2<i32>(textureDimensions(surface));
    if (s < SENSOR_SLOTS && atomicLoad(&sensorRec[SENSOR_HIDDEN_FRAGMENTS + s]) != 0u) {
        let b = SENSOR_BOXES + 4u * s;
        let lo = vec2<i32>(vec2(65535u - atomicLoad(&sensorRec[b]), 65535u - atomicLoad(&sensorRec[b + 1u])));
        let hi = vec2<i32>(vec2(atomicLoad(&sensorRec[b + 2u]), atomicLoad(&sensorRec[b + 3u]))) - 1;
        let cell = f32(sensorCell());
        let most = f32(max(sensorU.mode.z, 3u) - 2u) * cell;
        let least = sensorU.tune.y * f32(dims.y) / 1080.0;
        let reach = min(max(sensorU.tune.x * f32(hi.y - lo.y + 1), least), most);
        let grow = i32(ceil(reach + 2.0 * cell));
        let k = atomicAdd(&sensorFound, 1u);
        let e = SENSOR_PATCHES + 1u + 8u * k;
        let glo = max(lo - grow, vec2(0));
        let ghi = min(hi + grow, dims - 1);
        atomicStore(&sensorRec[e], bitcast<u32>(glo.x));
        atomicStore(&sensorRec[e + 1u], bitcast<u32>(glo.y));
        atomicStore(&sensorRec[e + 2u], bitcast<u32>(ghi.x));
        atomicStore(&sensorRec[e + 3u], bitcast<u32>(ghi.y));
        atomicStore(&sensorRec[e + 4u], bitcast<u32>(reach));
        atomicStore(&sensorRec[e + 5u], s);
    }
    workgroupBarrier();
    if (s == 0u) { atomicStore(&sensorRec[SENSOR_PATCHES], atomicLoad(&sensorFound)); }
}

// A cell: the reach of the patch whose animal has a pixel in it (the most of them), else 0.
// Reads its c*c record pixels only inside a patch's grown box.
@compute @workgroup_size(8, 8)
fn sensorMask(@builtin(global_invocation_id) gid: vec3<u32>) {
    let q = vec2<i32>(gid.xy);
    if (any(q >= vec2<i32>(textureDimensions(cellOut)))) { return; }
    let dims = vec2<i32>(textureDimensions(surface));
    let c = sensorCell();
    let lo = q * c;
    let hi = min(lo + c, dims) - 1;
    var seed = 0.0;
    if (sensorNearPatch(lo, hi)) {
        for (var y = lo.y; y <= hi.y; y++) {
            for (var x = lo.x; x <= hi.x; x++) {
                let r = sensorAt(vec2(x, y), dims);
                if (r.hit.kind == 3u && r.slot < SENSOR_SLOTS) { seed = max(seed, sensorReachOf(r.slot)); }
            }
        }
    }
    textureStore(cellOut, q, vec4(seed, 0.0, 0.0, 0.0));
}

// Along a cell's row, the marked cell (`cellIn`, the mask) within R cells whose patch edge is
// nearest: its distance (cells) and its reach (0: none).
@compute @workgroup_size(8, 8)
fn sensorRows(@builtin(global_invocation_id) gid: vec3<u32>) {
    let q = vec2<i32>(gid.xy);
    let cells = vec2<i32>(textureDimensions(cellOut));
    if (any(q >= cells)) { return; }
    let c = sensorCell();
    var best = vec2(0.0);
    if (sensorNearPatch(q * c, q * c + c - 1)) {
        let reach = i32(sensorU.mode.z);
        var score = SENSOR_FAR;
        for (var dx = -reach; dx <= reach; dx++) {
            let x = q.x + dx;
            if (x >= 0 && x < cells.x) {
                let m = textureLoad(cellIn, vec2(x, q.y), 0).x;
                let at = f32(abs(dx));
                if (m > 0.0 && at * f32(c) - m < score) {
                    score = at * f32(c) - m;
                    best = vec2(at, m);
                }
            }
        }
    }
    textureStore(cellOut, q, vec4(best, 0.0, 0.0));
}

// Along a cell's column, of the rows' nearest (`cellIn`) within R cells: the least distance to
// a patch's edge (pixels, from cell centres; less than 0 inside) and that patch's reach. Exact
// for one reach (one animal, or animals alike in height); with several, near enough.
@compute @workgroup_size(8, 8)
fn sensorColumns(@builtin(global_invocation_id) gid: vec3<u32>) {
    let q = vec2<i32>(gid.xy);
    let cells = vec2<i32>(textureDimensions(cellOut));
    if (any(q >= cells)) { return; }
    let c = sensorCell();
    var best = vec2(SENSOR_FAR, 0.0);
    if (sensorNearPatch(q * c, q * c + c - 1)) {
        let reach = i32(sensorU.mode.z);
        for (var dy = -reach; dy <= reach; dy++) {
            let y = q.y + dy;
            if (y >= 0 && y < cells.y) {
                let r = textureLoad(cellIn, vec2(q.x, y), 0).xy;
                let edge = f32(c) * length(vec2(r.x, f32(dy))) - r.y;
                if (r.y > 0.0 && edge < best.x) { best = vec2(edge, r.y); }
            }
        }
    }
    textureStore(cellOut, q, vec4(best, 0.0, 0.0));
}

// The distance to the patches' edge at `p` (bilinear between cell centres; pixels, less than 0
// inside) and the reach there (0: no patch).
fn sensorField(p: vec2<i32>) -> vec2<f32> {
    let cells = vec2<i32>(textureDimensions(cellIn));
    let u = (vec2<f32>(p) + 0.5) / f32(sensorCell()) - 0.5;
    let i = vec2<i32>(floor(u));
    let f = u - floor(u);
    let a = textureLoad(cellIn, clamp(i, vec2(0), cells - 1), 0).xy;
    let b = textureLoad(cellIn, clamp(i + vec2(1, 0), vec2(0), cells - 1), 0).xy;
    let d = textureLoad(cellIn, clamp(i + vec2(0, 1), vec2(0), cells - 1), 0).xy;
    let e = textureLoad(cellIn, clamp(i + vec2(1, 1), vec2(0), cells - 1), 0).xy;
    return vec2(mix(mix(a.x, b.x, f.x), mix(d.x, e.x, f.x), f.y), max(max(a.y, b.y), max(d.y, e.y)));
}

// How much of the patches covers `p` (x) and, for the rim, its dark line (y) and its glow (z).
// The band is the outer `tune.z` of the reach: the fade eases out across it; the rim is that
// fade with a dark line at the band's inner edge and a thin glow in the cyber blue on it; the
// scanlines drop whole rows of the cyber look across it, more toward the outside, in a fixed
// order of rows (no noise, nothing moving).
fn sensorCover(p: vec2<i32>, dims: vec2<i32>) -> vec3<f32> {
    let f = sensorField(p);
    if (f.y <= 0.0 || f.x >= 0.0) { return vec3(0.0); }
    let scale = f32(dims.y) / 1080.0;
    let band = max(sensorU.tune.z * f.y, 1.0);
    let t = clamp((f.x + band) / band, 0.0, 1.0);
    var cover = 1.0 - smoothstep(0.0, 1.0, t);
    var line = 0.0;
    var glow = 0.0;
    if (sensorU.mode.x == 1u) {
        let at = abs(f.x + band);
        let dark = max(1.5, 3.0 * scale);
        let thin = max(1.0, scale);
        line = 1.0 - smoothstep(0.5 * dark - 0.5, 0.5 * dark + 0.5, at);
        glow = 1.0 - smoothstep(0.5 * thin - 0.5, 0.5 * thin + 0.5, at);
    } else if (sensorU.mode.x == 2u) {
        let period = max(2.0, 3.0 * scale);
        let row = u32(floor(f32(p.y) / period)) % 8u;
        var order = array(0.0, 4.0, 2.0, 6.0, 1.0, 5.0, 3.0, 7.0);
        let keep = (order[row] + 0.5) / 8.0;
        let soft = 0.5 / band;
        cover = 1.0 - smoothstep(keep - soft, keep + soft, t);
    }
    return vec3(cover, line, glow);
}

@compute @workgroup_size(8, 8)
fn sensor(@builtin(global_invocation_id) gid: vec3<u32>) {
    let dims = vec2<i32>(textureDimensions(surface));
    let p = vec2<i32>(gid.xy);
    if (any(p >= dims)) { return; }
    let normal = textureLoad(colour, p, 0);
    let a = sensorAt(p, dims);
    if (a.hit.kind == 3u) {
        if (a.hidden) {
            atomicAdd(&sensorRec[SENSOR_COUNT_HIDDEN], 1u);
            if (a.slot < SENSOR_SLOTS) { atomicAdd(&sensorRec[SENSOR_HIDDEN_PIXELS + a.slot], 1u); }
        } else {
            atomicAdd(&sensorRec[SENSOR_COUNT_VISIBLE], 1u);
        }
    }
    var rgb = normal.rgb;
    if (sensorNearPatch(p, p)) {
        var cover = sensorCover(p, dims);
        // A patch's own animal is always inside it.
        if (a.hit.kind == 3u && a.slot < SENSOR_SLOTS && sensorReachOf(a.slot) > 0.0) { cover = vec3(1.0, 0.0, 0.0); }
        if (cover.x > 0.0 || cover.y > 0.0) {
            atomicAdd(&sensorRec[SENSOR_COUNT_PATCH], 1u);
            var cyber = sensorGroundInk(p, dims);
            if (a.hit.kind == 3u) { cyber = sensorAnimalInk(p, dims, a); }
            let h = hit(p);
            // A plant, or ground cover or a building (a figure that names no animal): its
            // outline only, faded, in its own hue.
            let plant = h.kind == 2u || (h.kind == 3u && h.cell == SENSOR_NO_FIGURE);
            if (plant) {
                let edge = sensorPlantEdge(p, dims, h);
                let own = textureLoad(colour, p, 0).rgb;
                let hue = mix(own / max(max(own.r, max(own.g, own.b)), 0.006), vec3(1.0), 0.075);
                cyber = mix(cyber, look.dark.rgb + hue * look.style.y, edge * sensorU.tune.w);
            }
            rgb = mix(normal.rgb, cyber * planScan(p.y, u32(dims.y)), cover.x);
            rgb = mix(rgb, look.dark.rgb, 0.85 * cover.y) + look.blue.rgb * 0.4 * cover.z;
        }
    }
    textureStore(sceneOut, p, vec4(rgb, normal.a));
}

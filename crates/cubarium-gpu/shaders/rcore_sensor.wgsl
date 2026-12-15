// SENSOR (the drone's sensor view, stage 1, `render_core/sensor.rs`): where plants hide an
// animal, that spot of the picture drawn in the plan view's cyber look, as if the drone had
// switched to another sensor there. Composed after `rcore_plan.wgsl`, whose model look
// (`planInk`, `planScan`) and inputs it shares: `look` the treatment's style (the solid one,
// as configured), `cam` the core's camera, `surface` the core's surface with the life passes'
// plants and figures, `waterZ` the water's depth, `colour` the frame's colour before this pass
// (a copy), and `sceneOut` the frame's colour, written here. Its own: the surface as the
// terrain alone left it (`groundSurface`, a copy taken before the life passes), the animals'
// record (`rcore_sensor_record.wgsl`, which says its layout), and which option draws.
//
// - 1, the animal: each pixel where the nearest animal fragment is one the plants hide is the
//   model's look of that animal (its own hue, edges at its outline and at breaks in its colour
//   or depth, fill by its face's axis), the scanlines over it.
// - 2, a patch with the plants' outlines, and 3, a patch without them: round each chosen
//   animal the plants hide, its box grown by 30 % of its size (12 px at least at 1080 lines),
//   an ellipse round that box feathered over 15 % of its smaller radius. Inside: the model's
//   look of the ground behind the plants, of the animals (hidden and visible) over it, and in
//   2 the plants' own outlines (their silhouettes, face breaks, the lines between their cells
//   and breaks in their depth; no fill) over all.

@group(0) @binding(12) var groundSurface: texture_2d<u32>;
@group(0) @binding(13) var<storage, read_write> sensorRec: array<atomic<u32>>;
// x: the option (1 the animal, 2 a patch with the plants' outlines, 3 a patch without them).
@group(0) @binding(14) var<uniform> sensorU: vec4<u32>;

const SENSOR_SLOTS = 63u;
const SENSOR_BOXES = 64u;
const SENSOR_HIDDEN_FRAGMENTS = 320u;
const SENSOR_HIDDEN_PIXELS = 384u;
const SENSOR_COUNT_PATCH = 448u;
const SENSOR_COUNT_HIDDEN = 449u;
const SENSOR_COUNT_VISIBLE = 450u;
const SENSOR_HEAD = 720u;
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
// then edges as it edges two figures.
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
    return planInk(p, dims, a.hit, n, a.colour, others);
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
// between it and its neighbour, all at full strength, so the plants' shapes read.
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

// How much of the patches covers `p`: each slot with a hidden fragment, its box grown, an
// ellipse round it (through the grown box's corners), feathered inward over 15 % of the
// ellipse's smaller radius. INTERIM: the patch's final edge is a later look question for
// Wrysk; this is a neutral stand-in.
fn sensorPatch(p: vec2<i32>, dims: vec2<i32>) -> f32 {
    let scale = f32(dims.y) / 1080.0;
    let at = vec2<f32>(p) + 0.5;
    var cover = 0.0;
    for (var s = 0u; s < SENSOR_SLOTS; s++) {
        if (atomicLoad(&sensorRec[SENSOR_HIDDEN_FRAGMENTS + s]) != 0u) {
            let b = SENSOR_BOXES + 4u * s;
            let lo = vec2<f32>(vec2(65535u - atomicLoad(&sensorRec[b]), 65535u - atomicLoad(&sensorRec[b + 1u])));
            let hi = vec2<f32>(vec2(atomicLoad(&sensorRec[b + 2u]), atomicLoad(&sensorRec[b + 3u])));
            let size = max(hi - lo, vec2(1.0));
            let half = 0.5 * size + max(0.3 * size, vec2(12.0 * scale));
            let radii = half * 1.41421356;
            let small = min(radii.x, radii.y);
            // The distance outside the ellipse, in pixels, near enough at its edge.
            let sdf = (length((at - 0.5 * (lo + hi)) / radii) - 1.0) * small;
            cover = max(cover, 1.0 - smoothstep(-0.15 * small, 0.0, sdf));
        }
    }
    return cover;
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
    let scan = planScan(p.y, u32(dims.y));
    var rgb = normal.rgb;
    if (sensorU.x == 1u) {
        if (a.hit.kind == 3u && a.hidden) { rgb = sensorAnimalInk(p, dims, a) * scan; }
    } else {
        let cover = sensorPatch(p, dims);
        if (cover > 0.0) {
            atomicAdd(&sensorRec[SENSOR_COUNT_PATCH], 1u);
            var cyber = sensorGroundInk(p, dims);
            if (a.hit.kind == 3u) { cyber = sensorAnimalInk(p, dims, a); }
            let h = hit(p);
            // A plant, or ground cover or a building (a figure that names no animal).
            let plant = h.kind == 2u || (h.kind == 3u && h.cell == SENSOR_NO_FIGURE);
            if (sensorU.x == 2u && plant) {
                let edge = sensorPlantEdge(p, dims, h);
                let own = textureLoad(colour, p, 0).rgb;
                let hue = mix(own / max(max(own.r, max(own.g, own.b)), 0.006), vec3(1.0), 0.075);
                cyber = mix(cyber, look.dark.rgb + hue * look.style.y, edge);
            }
            rgb = mix(normal.rgb, cyber * scan, cover);
        }
    }
    textureStore(sceneOut, p, vec4(rgb, normal.a));
}

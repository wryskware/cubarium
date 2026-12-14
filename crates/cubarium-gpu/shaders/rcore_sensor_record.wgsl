// SENSOR (the drone's sensor view, stage 1): where plants hide an animal, the animal's own
// fragments, which the figure and fine passes rasterise and then drop behind the occluder,
// are kept for the sensor view's composite (`rcore_sensor.wgsl`) before they are dropped; so
// are the animal's visible fragments, so that the composite draws the whole animal from one
// record (its faces and colours alike on both sides of a leaf's edge). Composed after
// `rcore_life.wgsl` into the animal passes' modules (`rcore_figure.wgsl`, `rcore_fine.wgsl`);
// its two images sit beside the occluder in their group 3 (`render_core/life.rs`'s
// `figure_images_layout`).
//
// The record (`render_core/sensor.rs` allocates it at the picture's size and clears it each
// frame; with the sensor off a 16-byte placeholder is bound and nothing is written), words:
// - 0..63: the animal in each of 63 box slots (its figure id in the composite's numbering, 0
//   a free slot), claimed by the first fragment of it to come;
// - 64..316: each slot's box: 65535 less its first x and y, then its last x and y plus one
//   (atomic max all four, so a cleared slot is empty);
// - 320..383: each slot's hidden fragments (a slot without any shows no patch);
// - 384..452: the composite's counts (`SENSOR_COUNT_*`);
// - from `SENSOR_HEAD`, a word a pixel: the nearest kept fragment's view depth (its bits
//   inverted, atomic max: 0 is none); then a word a pixel: that fragment's unlit colour (7 bits
//   a channel, square root, bits 0-20), its face's axis (bits 21-22: 0 a top or bottom, 1 an x
//   side, 2 a z side), whether the occluder hid it (bit 23) and its slot (bits 24-29; 63 none).

@group(3) @binding(31) var sensorTerrain: texture_2d<f32>;
@group(3) @binding(32) var<storage, read_write> sensorRec: array<atomic<u32>>;

// 63 slots (0..62); a pixel's slot 63 is none.
const SENSOR_SLOTS = 63u;
const SENSOR_BOXES = 64u;
const SENSOR_HIDDEN_FRAGMENTS = 320u;
const SENSOR_HEAD = 464u;
const SENSOR_COUNT_NO_SLOT = 451u;

// Whether the sensor's record is bound (else the 16-byte placeholder: the sensor is off).
fn lifeSensorOn() -> bool { return arrayLength(&sensorRec) > SENSOR_HEAD; }

// The axis of a face with normal `n`: 0 a top (or bottom), 1 an x side, 2 a z side.
fn lifeSensorAxis(n: vec3<f32>) -> u32 {
    let a = abs(n);
    return select(select(2u, 1u, a.x >= a.z), 0u, a.y >= max(a.x, a.z));
}

// Keep an animal's fragment at picture pixel `px`, view depth `z`, of figure `fig` (the
// composite's numbering, from 1), unlit colour `base`, face normal `n`, and whether the
// occluder `hidden` it: only on the camera's pass, with the sensor's record bound, and where
// the terrain alone does not hide it (an animal behind a hill is not the sensor's).
fn lifeSensorRecord(px: vec2<i32>, z: f32, fig: u32, base: vec3<f32>, n: vec3<f32>, hidden: bool) {
    let size = vec2<i32>(life.k.zw);
    let pixels = u32(size.x) * u32(size.y);
    let bound = lifeSensorOn() && arrayLength(&sensorRec) >= SENSOR_HEAD + 2u * pixels;
    if (SUN_CASTER == 0u && bound && fig != 0u && all(px >= vec2(0)) && all(px < size)
        && !(z > textureLoad(sensorTerrain, px, 0).r + life.k.y)) {
        // The animal's slot: its own, or the first free one after its hash.
        var slot = 63u;
        var k = fig % SENSOR_SLOTS;
        for (var t = 0u; t < 2u * SENSOR_SLOTS; t++) {
            let r = atomicCompareExchangeWeak(&sensorRec[k], 0u, fig);
            if (r.exchanged || r.old_value == fig) {
                slot = k;
                break;
            }
            // A weak exchange may fail with the slot still free: try it again.
            if (r.old_value != 0u) { k = (k + 1u) % SENSOR_SLOTS; }
        }
        let i = u32(px.y) * u32(size.x) + u32(px.x);
        let key = ~bitcast<u32>(max(z, 0.0));
        let c = vec3<u32>(round(sqrt(clamp(base, vec3(0.0), vec3(1.0))) * 127.0));
        let info = c.x | (c.y << 7u) | (c.z << 14u) | (lifeSensorAxis(n) << 21u)
            | (select(0u, 1u, hidden) << 23u) | (slot << 24u);
        let old = atomicMax(&sensorRec[SENSOR_HEAD + i], key);
        // Two fragments at one depth race for the colour: either is right.
        if (key >= old) { atomicStore(&sensorRec[SENSOR_HEAD + pixels + i], info); }
        if (slot < SENSOR_SLOTS) {
            let b = SENSOR_BOXES + 4u * slot;
            atomicMax(&sensorRec[b], 65535u - u32(px.x));
            atomicMax(&sensorRec[b + 1u], 65535u - u32(px.y));
            atomicMax(&sensorRec[b + 2u], u32(px.x) + 1u);
            atomicMax(&sensorRec[b + 3u], u32(px.y) + 1u);
            if (hidden) { atomicAdd(&sensorRec[SENSOR_HIDDEN_FRAGMENTS + slot], 1u); }
        } else {
            atomicAdd(&sensorRec[SENSOR_COUNT_NO_SLOT], 1u);
        }
    }
}

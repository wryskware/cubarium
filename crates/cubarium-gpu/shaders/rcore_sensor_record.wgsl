// SENSOR (the drone's sensor view): where plants hide a chosen animal, its own fragments, which
// the figure and fine passes rasterise and then drop behind the occluder, are kept for the
// sensor view's passes (`rcore_sensor.wgsl`) before they are dropped; so are its visible
// fragments, so that the composite draws the whole animal from one record (its faces and
// colours alike on both sides of a leaf's edge). Only the chosen animals' fragments are kept
// (stage 2): an animal not chosen inside a patch is drawn from the frame's own surface and
// colour, as the plants are. Composed after `rcore_life.wgsl` and `rcore_sensor_layout.wgsl`
// (which says the record's layout) into the animal passes' modules (`rcore_figure.wgsl`,
// `rcore_fine.wgsl`); its two bindings sit beside the occluder in their group 3
// (`render_core/life.rs`'s `figure_images_layout`).
//
// Only fragments inside the frame's rects are kept (each rect stores its pixels at its own
// base). Each chosen fragment there counts in its slot's box and hidden fragments; its depth
// and colour are written only on an armed frame (one after a frame that found a chosen animal
// hidden or easing), so while every chosen animal is in plain sight the record is a few atomic
// counts. With the sensor off a 16-byte placeholder is bound and nothing is written.
//
// SENSOR-TRIM: every chosen fragment widens its slot's box, four words all its animal's
// fragments share: an atomic max there from each would queue them all on those words, so a
// fragment reads each first and writes only where it widens it (the box comes out the same).
// The rect and map walks stop at the first match (the rects do not overlap; a figure has one
// pair).

@group(3) @binding(31) var sensorTerrain: texture_2d<f32>;
@group(3) @binding(32) var<storage, read_write> sensorRec: array<atomic<u32>>;

// Whether the sensor's record is bound (else the 16-byte placeholder: the sensor is off).
fn lifeSensorOn() -> bool { return arrayLength(&sensorRec) > SENSOR_HEAD; }

// The axis of a face with normal `n`: 0 a top (or bottom), 1 an x side, 2 a z side.
fn lifeSensorAxis(n: vec3<f32>) -> u32 {
    let a = abs(n);
    return select(select(2u, 1u, a.x >= a.z), 0u, a.y >= max(a.x, a.z));
}

// The slot of figure `fig` if its animal is chosen (the CPU's map), else SENSOR_NONE: a walk
// of at most 32 pairs, to the first that names it.
fn lifeSensorSlot(fig: u32) -> u32 {
    let count = min(atomicLoad(&sensorRec[SENSOR_MAP]), SENSOR_MAP_PAIRS);
    var slot = SENSOR_NONE;
    for (var k = 0u; k < count; k++) {
        if (atomicLoad(&sensorRec[SENSOR_MAP + 1u + 2u * k]) == fig) {
            slot = min(atomicLoad(&sensorRec[SENSOR_MAP + 2u + 2u * k]), SENSOR_NONE);
            break;
        }
    }
    return slot;
}

// Raise word `i` to `v` if it is below (an atomic max only where it widens the word).
fn lifeSensorWiden(i: u32, v: u32) {
    if (atomicLoad(&sensorRec[i]) < v) { atomicMax(&sensorRec[i], v); }
}

// Picture pixel `px`'s place in the rects' planes, or 0xffffffff outside every rect.
fn lifeSensorPlace(px: vec2<i32>) -> u32 {
    var at = 0xffffffffu;
    let lo = vec2<i32>(i32(atomicLoad(&sensorRec[SENSOR_UNION])), i32(atomicLoad(&sensorRec[SENSOR_UNION + 1u])));
    let hi = vec2<i32>(i32(atomicLoad(&sensorRec[SENSOR_UNION + 2u])), i32(atomicLoad(&sensorRec[SENSOR_UNION + 3u])));
    if (all(px >= lo) && all(px < hi)) {
        let n = min(atomicLoad(&sensorRec[SENSOR_RECTS]), SENSOR_MOST_RECTS);
        for (var k = 0u; k < n; k++) {
            let r = SENSOR_RECT + SENSOR_RECT_WORDS * k;
            let q = px - vec2<i32>(i32(atomicLoad(&sensorRec[r])), i32(atomicLoad(&sensorRec[r + 1u])));
            let size = vec2<i32>(i32(atomicLoad(&sensorRec[r + 2u])), i32(atomicLoad(&sensorRec[r + 3u])));
            if (all(q >= vec2(0)) && all(q < size)) {
                at = atomicLoad(&sensorRec[r + 4u]) + u32(q.y) * u32(size.x) + u32(q.x);
                break;
            }
        }
    }
    return at;
}

// Keep an animal's fragment at picture pixel `px`, view depth `z`, of figure `fig` (the
// animal passes' numbering, from 1), unlit colour `base`, face normal `n`, and whether the
// occluder `hidden` it: only on the camera's pass, with the sensor's record bound, inside a
// rect, for a chosen animal, and where the terrain alone does not hide it (an animal behind a
// hill is not the sensor's), unless its slot's bit in SENSOR_GROUND says it is
// (`[sensor] through_ground`, SENSOR-LOOKS; never set while the switch is off, so the
// terrain-hidden fragments then go as before, after one more load each).
fn lifeSensorRecord(px: vec2<i32>, z: f32, fig: u32, base: vec3<f32>, n: vec3<f32>, hidden: bool) {
    let size = vec2<i32>(life.k.zw);
    if (SUN_CASTER == 0u && lifeSensorOn() && fig != 0u && all(px >= vec2(0)) && all(px < size)) {
        let ground = z > textureLoad(sensorTerrain, px, 0).r + life.k.y;
        var through = 0u;
        if (ground) { through = atomicLoad(&sensorRec[SENSOR_GROUND]); }
        var at = 0xffffffffu;
        if (!ground || through != 0u) { at = lifeSensorPlace(px); }
        if (at != 0xffffffffu) {
            let slot = lifeSensorSlot(fig);
            if (slot >= SENSOR_SLOTS) {
                if (hidden && !ground) { atomicAdd(&sensorRec[SENSOR_COUNT_UNCHOSEN], 1u); }
            } else if (ground && ((through >> slot) & 1u) == 0u) {
                // A chosen animal the terrain hides, whose terrain-hidden fragments are not
                // recorded: as before, nothing.
            } else {
                let b = SENSOR_BOXES + 4u * slot;
                lifeSensorWiden(b, 65535u - u32(px.x));
                lifeSensorWiden(b + 1u, 65535u - u32(px.y));
                lifeSensorWiden(b + 2u, u32(px.x) + 1u);
                lifeSensorWiden(b + 3u, u32(px.y) + 1u);
                if (hidden) { atomicAdd(&sensorRec[SENSOR_HIDDEN_FRAGMENTS + slot], 1u); }
                let cap = atomicLoad(&sensorRec[SENSOR_CAP_PX]);
                if (atomicLoad(&sensorRec[SENSOR_ARMED]) != 0u && at < cap) {
                    let key = ~bitcast<u32>(max(z, 0.0));
                    let c = vec3<u32>(round(sqrt(clamp(base, vec3(0.0), vec3(1.0))) * 127.0));
                    let info = c.x | (c.y << 7u) | (c.z << 14u) | (lifeSensorAxis(n) << 21u)
                        | (select(0u, 1u, hidden) << 23u) | (slot << 24u);
                    let old = atomicMax(&sensorRec[SENSOR_HEAD + at], key);
                    // Two fragments at one depth race for the colour: either is right.
                    if (key >= old) { atomicStore(&sensorRec[SENSOR_HEAD + cap + at], info); }
                }
            }
        }
    }
}

// TAA-2: the development temporal resolve (`render_core/temporal.rs` says what history trusts
// and why). One thread per output pixel before atmosphere. Read the jittered colour, surface
// and active coverage textures. Each of four reprojected taps reads facts, then colour if
// accepted. The optional Catmull-Rom filter adds five bilinear reads. Only running water
// reads its eight neighbours' colours. Write the resolved colour and the pixel's facts.
//
// Facts (rg32uint): x holds half-float sample depth and a surface key and flags (MIXED for
// a stationary footprint spanning surfaces); y holds the frames of history n (0: none,
// never read as history) | the square-root luma envelope's low code << 8 | high code << 20.
// Upsampling uses four bytes instead: n, accumulated kernel mass in sixteenths, low/high luma.
//
// GLOW-EDGE: the same pass, built with GLOW_PASS, resolves the glow the bloom is made from (the
// emitters' light each surface sample carries in `ids.w`, as the atmosphere reads it) into a
// history of its own, by the very rules the picture's colour follows: so the bloom comes from
// the resolved glow, not the frame's jittered samples.
override GLOW_PASS: bool = false;

struct Params {
    previous: mat4x4f,
    origin: vec4f,      // the centred rays at pixel (0, 0) and their steps; origin.w: change
    ox: vec4f,          // w: zoom limit
    oy: vec4f,          // w: history filter (0 bilinear, 1 Catmull-Rom)
    dir: vec4f,
    dx: vec4f,
    dy: vec4f,
    forward: vec4f,     // w: the previous footprint over this one (a voxel of depth, or a pixel)
    oldEye: vec4f,      // the previous camera, carried across the seam; w: perspective
    oldForward: vec4f,  // w: frames the camera has been unchanged
    blend: vec4f,       // 1 / still frames, 1 / moving frames, 1 / live frames, depth tolerance
    flags: vec4f,       // camera unchanged, life clock moved, history exists, jitter period
    jitter: vec4f,      // xy in scene texels
}
@group(0) @binding(0) var scene: texture_2d<f32>;
@group(0) @binding(1) var ids: texture_2d<u32>;
@group(0) @binding(2) var history: texture_2d<f32>;
@group(0) @binding(3) var facts: texture_2d<u32>;
@group(0) @binding(4) var outColour: texture_storage_2d<rgba16float, write>;
@group(0) @binding(5) var outFacts: texture_storage_2d<rg32uint, write>;
@group(0) @binding(6) var<uniform> u: Params;
@group(0) @binding(10) var plantOccluder: texture_2d<f32>;
@group(0) @binding(9) var coverage: texture_2d<f32>;
@group(0) @binding(8) var linear: sampler;
// SENSOR: the drone sensor view's record (a placeholder while it is off), whose marks say
// which pixels its patch covers (`rcore_sensor_mark.wgsl`'s `sensorMarked`, composed first).
@group(0) @binding(11) var<storage, read> sensorMark: array<u32>;

// Lanes: pixels, history fact taps, figure/plant coverage reads, neighbour colour reads (live
// water), history colour taps, pixels started cold although history existed.
struct Counts { on: u32, pad0: u32, pad1: u32, pad2: u32, lanes: array<atomic<u32>, 6> }
@group(0) @binding(7) var<storage, read_write> counts: Counts;

const SKY_D = 64000.0;   // a sky sample's depth (an f16 holds it)
const SKY_SEEN = 8192.0; // an envelope reaching this saw sky
const FAR_D = 30000.0;   // a surface's depth is kept below it

fn tally(lane: u32, n: u32) {
    if (counts.on != 0u) { atomicAdd(&counts.lanes[lane], n); }
}

// GLOW-EDGE: surface sample `s`'s glow, linear, times its glow strength (`rcore_sky.wgsl`'s
// read of the surface word: `rcore.wgsl`'s `rcLinear` and `rcHazeOf`), alpha 1 where it emits
// (resolved: the share of the pixel that is an emitter, which the bloom keeps crisp).
fn glowOf(s: vec4<u32>) -> vec4f {
    let c = unpack4x8unorm(s.w).rgb;
    let lin = select(pow((c + 0.055) / 1.055, vec3f(2.4)), c / 12.92, c <= vec3f(0.04045));
    let wet = (s.w >> 31u) != 0u;
    let b = (s.w >> 24u) ^ select(0u, 255u, wet);
    return vec4f(lin * (1.0 + f32(b & 127u) / 16.0), select(0.0, 1.0, any(c > vec3f(0.0))));
}

// The frame's sample at scene texel `q`: its colour, or under GLOW_PASS its glow.
fn sceneAt(q: vec2i) -> vec4f {
    if (GLOW_PASS) { return glowOf(textureLoad(ids, q, 0)); }
    return textureLoad(scene, q, 0);
}

fn depthOf(s: vec4<u32>) -> f32 {
    var d = SKY_D;
    if ((s.y & 7u) != 7u) { d = clamp(bitcast<f32>(s.z), 1e-3, FAR_D); }
    return d;
}

// Square-root luma over 0..8 linear, 12 bits.
fn lumaCode(c: vec3f) -> i32 {
    let l = dot(max(c, vec3f(0.0)), vec3f(0.2126, 0.7152, 0.0722));
    return i32(round(sqrt(clamp(l / 8.0, 0.0, 1.0)) * 4095.0));
}

// History between texels by Catmull-Rom in five bilinear reads (the corners dropped), at
// `was` (texel centres at whole numbers).
fn catmullRom(was: vec2f, size: vec2f) -> vec4f {
    let t1 = floor(was) + 0.5;
    let f = was + 0.5 - t1;
    let w0 = f * (-0.5 + f * (1.0 - 0.5 * f));
    let w1 = 1.0 + f * f * (-2.5 + 1.5 * f);
    let w2 = f * (0.5 + f * (2.0 - 1.5 * f));
    let w3 = f * f * (-0.5 + 0.5 * f);
    let w12 = w1 + w2;
    let t0 = (t1 - 1.0) / size;
    let t3 = (t1 + 2.0) / size;
    let t12 = (t1 + w2 / w12) / size;
    let c = textureSampleLevel(history, linear, vec2f(t12.x, t0.y), 0.0) * (w12.x * w0.y)
        + textureSampleLevel(history, linear, vec2f(t0.x, t12.y), 0.0) * (w0.x * w12.y)
        + textureSampleLevel(history, linear, t12, 0.0) * (w12.x * w12.y)
        + textureSampleLevel(history, linear, vec2f(t3.x, t12.y), 0.0) * (w3.x * w12.y)
        + textureSampleLevel(history, linear, vec2f(t12.x, t3.y), 0.0) * (w12.x * w3.y);
    return c / (w12.x * w0.y + w0.x * w12.y + w12.x * w12.y + w3.x * w12.y + w12.x * w3.y);
}

// Coplanar terrain texels can share a footprint even when they belong to different cells.
// Face codes follow rcFace. Other surfaces use their kind and linear depth.
const MIXED = 32767u;
fn surfaceKey(s: vec4u) -> u32 {
    let face = s.y & 7u;
    let kind = (s.y >> 11u) & 3u;
    var key = 0x7000u + kind;
    if (face == 7u) {
        key = 0x7004u;
    } else if (kind == 1u) {
        var plane = s.x >> 21u;
        if (face == 1u || face == 5u) { plane = (s.x >> 12u) & 511u; }
        if (face == 3u || face == 4u) { plane = s.x & 4095u; }
        key = (face << 12u) | plane;
    }
    return key;
}

@compute @workgroup_size(8, 8)
fn resolve(@builtin(global_invocation_id) id: vec3u) {
    let size = vec2i(textureDimensions(outColour));
    let lowSize = vec2i(textureDimensions(scene));
    let p = vec2i(id.xy);
    if (any(p >= size)) { return; }
    tally(0u, 1u);
    let upscale = any(size != lowSize);
    var low = p;
    var confidence = 1.0;
    if (upscale) {
        let lowCentre = (vec2f(p) + 0.5) * vec2f(lowSize) / vec2f(size);
        low = clamp(vec2i(floor(lowCentre - u.jitter.xy)), vec2i(0), lowSize - 1);
        // Distance from this sample's actual location, in output pixels.
        let delta = (vec2f(low) + 0.5 + u.jitter.xy - lowCentre) * vec2f(size) / vec2f(lowSize);
        // A stationary pixel can wait a whole cycle for closer samples. Moving pixels
        // need support from the current frame and use the wider kernel below.
        let falloff = select(5.0, 10.0, u.flags.x != 0.0);
        confidence = max(1.0 / 255.0, exp(-falloff * dot(delta, delta)));
    }
    let s = textureLoad(ids, low, 0);
    let z = depthOf(s);
    let sky = z >= SKY_SEEN;
    let kind = (s.y >> 11u) & 3u;
    // The wet flag (`rcore.wgsl`'s `rcWet`: the high byte's other bits are a glow strength).
    let water = (s.w >> 31u) != 0u;
    var figure = 0.0;
    if (u.jitter.z != 0.0) {
        figure = textureLoad(coverage, low, 0).r;
        tally(2u, 1u);
    }
    var touched = figure > 0.75;
    var meadow = figure > 0.0 && !touched;
    let uv = (vec2f(p) + 0.5) / vec2f(size) - u.jitter.xy / vec2f(lowSize);
    if (u.dir.w != 0.0 && u.jitter.z != 0.0 && figure == 0.0 && kind == 1u && !water) {
        // At a terrace lip a jitter step can uncover the rock behind a blade.
        // If the reconstructed pixel still includes meadow, keep its plant
        // history through that step. An isolated terrain footprint stays still.
        let taps = textureGather(0, coverage, linear, uv);
        meadow = any((taps > vec4f(0.0)) & (taps < vec4f(0.75)));
        tally(2u, 1u);
    }
    let lifeMoves = select(u.flags.y != 0.0, u.dir.w != 0.0, meadow);
    // Fine figures already resolve four spatial samples per scene texel. A
    // short history cannot average away the jitter of high-contrast blade edges.
    // Reconstruct this live meadow sample at the output centre before blending.
    var cur: vec4f;
    if (meadow && lifeMoves && !GLOW_PASS) {
        cur = textureSampleLevel(scene, linear, uv, 0.0);
    } else {
        cur = sceneAt(low);
    }
    // SENSOR: a pixel the drone sensor view's patch covers is drawn over the plants' depth, so
    // history reprojected by that depth is not its own: while the camera or the life clock
    // moves it takes its sample alone, as an animal does.
    let sensed = (u.flags.x == 0.0 || u.flags.y != 0.0) && sensorMarked(low);
    let animal = (lifeMoves && touched) || sensed;
    var plant = kind == 2u || meadow;
    if (u.jitter.w != 0.0 && !plant && !touched) {
        // Plant shading lowers the occluder for any covered sample, including
        // fractional coverage that leaves the original pick beneath the canopy.
        plant = textureLoad(plantOccluder, low, 0).r < z;
        tally(2u, 1u);
    }
    let contact = u32(plant) | (u32(water) << 1u);
    var storedContact = contact;
    let live = lifeMoves && !animal && contact != 0u;
    let still = u.flags.x != 0.0;
    let period = u.flags.w;
    let code = lumaCode(cur.rgb);

    var result = cur;
    var n = 1u;
    var mass = confidence;
    let key = surfaceKey(s);
    var storedKey = key;
    var lum = vec2i(code, code);
    var calibrated = false;
    if (!animal && u.flags.z != 0.0) {
        // Where this pixel's surface was: itself on an unchanged camera, else by depth.
        var was = vec2f(p);
        var k = 1.0;
        var inside = true;
        if (!still) {
            let q = vec2f(p) + 0.5;
            let o = u.origin.xyz + q.x * u.ox.xyz + q.y * u.oy.xyz;
            let d = normalize(u.dir.xyz + q.x * u.dx.xyz + q.y * u.dy.xyz);
            var clip = u.previous * vec4f(d, 0.0);
            if (sky) {
                inside = u.forward.w <= u.ox.w;
                // Parallel sky rays name one direction everywhere: the same pixel.
                if (clip.w == 0.0) { clip = vec4f(q / vec2f(size) * vec2f(2.0, -2.0) + vec2f(-1.0, 1.0), 0.0, 1.0); }
            } else {
                let world = o + d * (z / max(dot(d, u.forward.xyz), 1e-6));
                clip = u.previous * vec4f(world, 1.0);
                let old = dot(world - u.oldEye.xyz, u.oldForward.xyz);
                k = max(old, 1e-3) / z;
                let mag = select(u.forward.w, u.forward.w * k, u.oldEye.w != 0.0);
                inside = old > 0.0 && mag <= u.ox.w;
            }
            was = (clip.xy / max(clip.w, 1e-6) * vec2f(0.5, -0.5) + 0.5) * vec2f(size) - 0.5;
            inside = inside && clip.w > 0.0 && all(was >= vec2f(-0.5)) && all(was < vec2f(size) - 0.5);
        }
        if (inside) {
            let base = vec2i(floor(was));
            let f = was - floor(was);
            var sum = vec4f(0.0);
            var weight = 0.0;
            var frames = 0.0;
            var weightedMass = 0.0;
            var mixed = false;
            var l = vec2i(4095, 0);
            var tlo = vec4f(1e9);
            var thi = vec4f(-1e9);
            for (var t = 0; t < 4; t++) {
                let o2 = vec2i(t & 1, t >> 1u);
                let w = select(1.0 - f.x, f.x, o2.x == 1) * select(1.0 - f.y, f.y, o2.y == 1);
                if (w > 0.0) {
                    let at = clamp(base + o2, vec2i(0), size - 1);
                    let m = textureLoad(facts, at, 0);
                    tally(1u, 1u);
                    let tn = m.y & 255u;
                    let oldKey = (m.x >> 16u) & 32767u;
                    let oldAnimal = (m.x >> 31u) != 0u;
                    let oldDepth = unpack2x16float(m.x & 32764u).x;
                    let oldContact = m.x & 3u;
                    let matches = oldKey == key && (kind == 1u || abs(oldDepth - z*k) <= u.blend.w*z*k || sky);
                    // A stationary mixed edge can integrate all its jitter phases.
                    // It cannot lend its mixture to either surface during reprojection.
                    if (tn != 0u && !(lifeMoves && (oldAnimal || oldContact != contact)) && (still || matches)) {
                        calibrated = still && (m.x & 32768u) != 0u;
                        tally(4u, 1u);
                        let h = textureLoad(history, at, 0);
                        sum += w * h;
                        tlo = min(tlo, h);
                        thi = max(thi, h);
                        weight += w;
                        frames += w * f32(tn);
                        mixed = mixed || oldKey != key;
                        touched = touched || oldAnimal;
                        storedContact |= oldContact;
                        if (upscale) {
                            weightedMass += w * f32((m.y >> 8u) & 255u) / 16.0;
                            l = vec2i(min(l.x, i32((m.y >> 16u) & 255u) * 16),
                                      max(l.y, i32(m.y >> 24u) * 16 + 15));
                        } else {
                            l = vec2i(min(l.x, i32((m.y >> 8u) & 4095u)), max(l.y, i32(m.y >> 20u)));
                        }
                    }
                }
            }
            if (weight > 0.0) {
                var hist = sum / weight;
                // A moving camera's history between texels, where all four held, by Catmull-Rom
                // (kept inside their range, so it cannot ring).
                if (!still && weight > 0.999 && u.oy.w > 0.5) {
                    hist = clamp(catmullRom(was, vec2f(size)), tlo, thi);
                    tally(4u, 5u);
                }
                let hn = frames / weight;
                var a = max(1.0 / (hn + 1.0), u.blend.y);
                if (still) { a = select(u.blend.x, 1.0 / (hn + 1.0), hn < period); }
                if (upscale) {
                    // Accumulate a normalized, narrow reconstruction kernel over one cycle.
                    // The previous mass is in sixteenths, independent of the sample count.
                    mass = weightedMass / weight + confidence;
                    if (still) {
                        a = select(confidence * u.blend.x, confidence / mass, min(hn, u.oldForward.w) < period);
                    } else {
                        // Expected Gaussian mass per scene texel (integral pi/5).
                        let expected = 0.62832 * f32(lowSize.x) / f32(size.x) * f32(lowSize.y) / f32(size.y);
                        a = confidence / (confidence + expected * (1.0 / a - 1.0));
                    }
                }
                if (live) { a = max(a, u.blend.z); }
                // A partly rejected footprint trusts history by the share that held.
                a = 1.0 - (1.0 - a) * weight;
                // Still and settled: a sample outside the pixel's own jitter envelope changed.
                let slack = max(1, i32(u.origin.w * f32(code)));
                // Learn a complete repeating cycle (the first cold sample was centred).
                calibrated = still && !live && (calibrated || min(hn, u.oldForward.w) > period);
                let changed = calibrated && (code < l.x - slack || code > l.y + slack);
                if (water && live) {
                    var cl = cur.rgb;
                    var ch = cur.rgb;
                    for (var y = -1; y <= 1; y++) {
                        for (var x = -1; x <= 1; x++) {
                            if (x != 0 || y != 0) {
                                let c = sceneAt(clamp(low + vec2i(x, y), vec2i(0), lowSize - 1)).rgb;
                                cl = min(cl, c);
                                ch = max(ch, c);
                            }
                        }
                    }
                    tally(3u, 8u);
                    hist = vec4f(clamp(hist.rgb, cl, ch), hist.a);
                }
                if (upscale && (!still || live)) {
                    // Only the mass that survived the moving/live blend carries into a stop.
                    mass = confidence / max(a, 1e-6);
                }
                if (changed) {
                    // Keep the learned within-pixel variation while the illumination changes.
                    // Relearning it from a moving stripe would turn its travel into permanent slack.
                    let shift = code - lumaCode(hist.rgb);
                    lum = clamp(l + vec2i(shift), vec2i(0), vec2i(4095));
                } else {
                    result = mix(hist, cur, a);
                    n = min(u32(hn + 0.5) + 1u, 255u);
                    if (mixed) { storedKey = MIXED; }
                    if (still) {
                        lum = select(vec2i(min(code, l.x), max(code, l.y)), l, calibrated);
                    }
                }
            }
        }
        if (n == 1u) { tally(5u, 1u); }
    }
    if (animal) { n = 0u; }
    textureStore(outColour, p, result);
    var packed = n | (u32(lum.x) << 8u) | (u32(lum.y) << 20u);
    if (upscale) {
        let m = u32(clamp(round(16.0 * select(mass, confidence, n <= 1u)), 1.0, 255.0));
        packed = n | (m << 8u) | ((u32(lum.x) >> 4u) << 16u) | ((u32(lum.y) >> 4u) << 24u);
    }
    textureStore(outFacts, p, vec4u(((pack2x16float(vec2f(z, 0.0)) & 32764u) | storedContact | (u32(calibrated) << 15u) | (storedKey << 16u) | (u32(touched) << 31u)), packed, 0u, 0u));
}

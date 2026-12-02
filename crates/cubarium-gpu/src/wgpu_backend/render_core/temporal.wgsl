// TAA-2: the development temporal resolve (`render_core/temporal.rs` says what history trusts
// and why). One thread a pixel, before the atmosphere. Reads: the world's jittered colour and
// surface at the pixel, the surface at its eight neighbours (their depths), and at most four
// history taps (facts, and colour where the facts hold); water while the life clock runs also
// reads its eight neighbours' colour. Writes the resolved colour and the pixel's facts.
//
// Facts (rg32uint): x the depth envelope, pack2x16float(nearest, farthest) view depth its
// samples saw, in the camera that wrote it (SKY_D for sky); y the frames of history n (0: none,
// never read as history) | the square-root luma envelope's low code << 8 | high code << 20.
// Upsampling uses four bytes instead: n, accumulated kernel mass in sixteenths, low/high luma.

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
@group(0) @binding(8) var linear: sampler;

// Lanes: pixels, history fact taps, neighbour surface reads, neighbour colour reads (live
// water), history colour taps, pixels started cold although history existed.
struct Counts { on: u32, pad0: u32, pad1: u32, pad2: u32, lanes: array<atomic<u32>, 6> }
@group(0) @binding(7) var<storage, read_write> counts: Counts;

const SKY_D = 64000.0;   // a sky sample's depth (an f16 holds it)
const SKY_SEEN = 8192.0; // an envelope reaching this saw sky
const FAR_D = 30000.0;   // a surface's depth is kept below it

fn tally(lane: u32, n: u32) {
    if (counts.on != 0u) { atomicAdd(&counts.lanes[lane], n); }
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

// An envelope depth carried into this camera (sky stays sky), and let go toward `z` by `a`.
fn carried(e: f32, k: f32, z: f32, a: f32) -> f32 {
    var d = SKY_D;
    if (e < SKY_SEEN) { d = e / k; }
    return exp2(mix(log2(max(d, 1e-3)), log2(z), a));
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
    let cur = textureLoad(scene, low, 0);
    let s = textureLoad(ids, low, 0);
    let z = depthOf(s);
    let sky = z >= SKY_SEEN;
    let kind = (s.y >> 11u) & 3u;
    let water = (s.w >> 24u) != 0u;
    let lifeMoves = u.flags.y != 0.0;
    let animal = lifeMoves && kind == 3u;
    let live = lifeMoves && !animal && (kind == 2u || water);
    let still = u.flags.x != 0.0;
    let period = u.flags.w;
    let code = lumaCode(cur.rgb);

    var result = cur;
    var n = 1u;
    var mass = confidence;
    var env = vec2f(z, z);
    var lum = vec2i(code, code);
    if (!animal && u.flags.z != 0.0) {
        // The depths this pixel's footprint holds now: its 3x3 neighbourhood's.
        var near = z;
        var far = z;
        for (var y = -1; y <= 1; y++) {
            for (var x = -1; x <= 1; x++) {
                if (x != 0 || y != 0) {
                    let d = depthOf(textureLoad(ids, clamp(low + vec2i(x, y), vec2i(0), lowSize - 1), 0));
                    near = min(near, d);
                    far = max(far, d);
                }
            }
        }
        tally(2u, 8u);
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
            let tol = u.blend.w;
            var lo = near * k * (1.0 - tol);
            var hi = far * k * (1.0 + tol);
            if (near >= SKY_SEEN) { lo = SKY_SEEN; }
            if (far >= SKY_SEEN) { hi = 1e9; }
            let base = vec2i(floor(was));
            let f = was - floor(was);
            var sum = vec4f(0.0);
            var weight = 0.0;
            var frames = 0.0;
            var weightedMass = 0.0;
            var e = vec2f(1e9, 0.0);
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
                    let te = unpack2x16float(m.x);
                    // The tap's samples met the depths this footprint holds now.
                    if (tn != 0u && te.y >= lo && te.x <= hi) {
                        tally(4u, 1u);
                        let h = textureLoad(history, at, 0);
                        sum += w * h;
                        tlo = min(tlo, h);
                        thi = max(thi, h);
                        weight += w;
                        frames += w * f32(tn);
                        e = vec2f(min(e.x, te.x), max(e.y, te.y));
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
                let slack = i32(u.origin.w * 4095.0);
                let settled = still && !live && min(hn, u.oldForward.w) >= period;
                let changed = settled && (code < l.x - slack || code > l.y + slack);
                if (water && live) {
                    var cl = cur.rgb;
                    var ch = cur.rgb;
                    for (var y = -1; y <= 1; y++) {
                        for (var x = -1; x <= 1; x++) {
                            if (x != 0 || y != 0) {
                                let c = textureLoad(scene, clamp(low + vec2i(x, y), vec2i(0), lowSize - 1), 0).rgb;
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
                if (!changed) {
                    result = mix(hist, cur, a);
                    n = min(u32(hn + 0.5) + 1u, 255u);
                    // The envelope in this camera's terms; a moving camera lets go of it as
                    // its colour lets go of history.
                    let r = select(a, 0.0, still);
                    env = vec2f(min(z, carried(e.x, k, z, r)), max(z, carried(e.y, k, z, r)));
                    if (still) {
                        // Settled, the envelope follows the mean's slow drift (the day's light);
                        // while a cycle comes in it is the samples' own range.
                        let moved = select(0, lumaCode(result.rgb) - lumaCode(hist.rgb), hn >= period);
                        lum = vec2i(min(code, clamp(l.x + moved, 0, 4095)), max(code, clamp(l.y + moved, 0, 4095)));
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
    textureStore(outFacts, p, vec4u(pack2x16float(env), packed, 0u, 0u));
}

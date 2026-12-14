// RC-SKY (colony game, 2026-10-20): everything above and around the ground for the render
// core, after the core's passes (`rcore.wgsl`) and over its outputs: today's lit sky
// (`voxel.wgsl`'s `litSky`: the gradient, the twilight band, the stars, the clouds, the
// lightning's lift) put in for the core's placeholder sky by each pixel's sky share, and
// today's weather (`weatherAt`: the ground fog, the rain's veil, splashes and streaks, the
// bolt) laid over it, premultiplied, as today's weather pass lays it over the raster. The
// pixel's emission goes on to the bloom (`rcore_bloom.wgsl`), the stars' share added.
//
// Composed after `rcore.wgsl` into the core's module (the `atmos` entry point), so it reads
// the same world inputs, camera and helpers. Where a free camera needs a rule today's fixed
// view never had, it takes the smallest one that keeps today's picture (each a study choice
// named in `render_core/sky.rs`):
// - the sky is a backdrop behind the world (today's): its rows are the picture's (`t` down
//   the picture, as down the raster), and turning the camera turns it round the horizon;
//   `SkyMap::Dome` takes the rows from the ray's elevation instead;
// - a sky raster pixel is as wide as today's at the study's 2x comparison, the sky's ring
//   wrapped a whole number of times round the horizon, so the clouds and stars meet
//   themselves;
// - thin things (stars, rain streaks, splash rings, the bolt's core) keep today's width in
//   those pixels; world-sized things (streak lengths, lanes, splash radii) keep their size
//   in voxels;
// - the fog and the rain's veil run along the pixel's ray through the strip; the rain's
//   three layers sit at today's shares of the strip's depth behind the haze's start
//   (`cam.haze.x`), facing the camera; the bolt stands in the vertical plane through the
//   struck column facing the camera.

struct SkyCam {
    right: vec4<f32>,  // the camera's right (unit, level); w: radians a picture pixel (the
                       // virtual camera's for parallel rays)
    up: vec4<f32>,     // the picture's up (unit); w: the sky's map (0 backdrop, 1 dome)
    eye: vec4<f32>,    // the eye (perspective), or the picture's centre on the ray plane;
                       // w: perspective (1) or parallel rays (0)
    k: vec4<f32>,      // x: radians a sky raster pixel; y: sky raster pixels round the
                       // horizon; z: the camera's yaw (radians, from +z toward +x); w: weather
    v: vec4<f32>,      // x: voxels a pixel (parallel rays); y: weather anchor; z, w: -
    // CLOUDS (`render_core/clouds.rs` `Clouds::rows`, `rcore_clouds.wgsl`):
    c0: vec4<f32>,     // the slab's floor and top (world y), a cell's height, the look (2
                       // blocky, 3 decks; 0 the painted sky's)
    c1: vec4<f32>,     // the cells' faces drawn this frame (1; 0: none in view, set by the
                       // sky pass), the view (0 solid, 1 clear-view,
                       // 2 off, 3 under), the shadow's strength, the far deck (1 on)
    c2: vec4<f32>,     // clear-view's cone (a share of the half-height), the focus's view
                       // depth, the shadows' source (0 smooth, 1 cells), the reach (ground voxels)
    c3: vec4<f32>,     // CLOUD-VOXELS: a cell's x and z sides, the columns in x and z
}

// The colour and the surface (its depth's bits and the emission packed in: the world's
// inputs leave this pass room for two images).
@group(2) @binding(9) var atColour: texture_2d<f32>;
@group(2) @binding(11) var atSurface: texture_2d<u32>;
// GLOW-EDGE: the glow the temporal resolve made for the bloom, picture-sized, linear times its
// glow strength (`temporal.wgsl`'s GLOW_PASS); one texel where no resolve made one, and the
// glow is then the surface sample's, as before.
@group(2) @binding(12) var atGlow: texture_2d<f32>;
@group(2) @binding(13) var outLit: texture_storage_2d<rgba16float, write>;
@group(2) @binding(14) var outBloom: texture_storage_2d<rgba16float, write>;
@group(2) @binding(15) var<uniform> sk: SkyCam;

const SK_TAU: f32 = 6.28318530718;

fn skPerspective() -> bool { return sk.eye.w > 0.5; }

// The pixel's ray direction for the sky: its own, or for parallel rays the virtual
// perspective camera's.
fn skSkyRay(q: vec2<f32>) -> vec3<f32> {
    if (skPerspective()) {
        return normalize(cam.dir.xyz + q.x * cam.dirX.xyz + q.y * cam.dirY.xyz);
    }
    let size = vec2<f32>(rcSize());
    let o = (q - 0.5 * size) * sk.right.w;
    return normalize(cam.fwd.xyz + o.x * sk.right.xyz - o.y * sk.up.xyz);
}

// Voxels a picture pixel spans at view depth `z`.
fn skVpp(z: f32) -> f32 {
    if (skPerspective()) { return max(z, 1e-3) * sk.right.w; }
    return sk.v.x;
}

// Picture pixels a pixel of today's raster spans (2 at the study's comparison): what thin
// things are measured in.
fn skPxScale() -> f32 { return sk.k.x / sk.right.w; }

// How much of a box `2 half` wide centred `d` from a pixel `fp` wide the pixel covers.
fn skOver(d: f32, half: f32, fp: f32) -> f32 {
    return max(0.0, min(d + 0.5 * fp, half) - max(d - 0.5 * fp, -half)) / fp;
}

// --- the sky ----------------------------------------------------------------------------

// The pixel's place on the sky: x and y in sky raster pixels (x round the horizon), and `t`,
// how far down the sky it is (today's raster's `t`).
fn skCoords(q: vec2<f32>, d: vec3<f32>) -> vec3<f32> {
    let ring = sk.k.y;
    if (sk.up.w < 0.5) {
        let size = vec2<f32>(rcSize());
        let phi = sk.k.z + (q.x - 0.5 * size.x) * sk.right.w;
        return vec3(fract(phi / SK_TAU) * ring, q.y * sk.right.w / sk.k.x, q.y / size.y);
    }
    let phi = atan2(d.x, d.z);
    let e = asin(clamp(d.y, -1.0, 1.0));
    // The placeholder's elevation to `t` (`rcSkyDir`).
    let t = clamp(0.6 * (1.0 - e / 0.9), 0.0, 1.0) + 0.4 * clamp(-e / 0.5, 0.0, 1.0);
    return vec3(fract(phi / SK_TAU) * ring, (0.5 * 3.14159265 - e) / sk.k.x, t);
}

// `starAt` on the sky's continuous pixels: the same draws per cell, the square and the
// bright ones' cross covering the picture pixel as boxes (`fp` sky pixels a picture pixel).
fn skStar(sx: f32, sy: f32, t: f32, fp: f32) -> vec4<f32> {
    let C = max(4, i32(f32(S) * STAR_CELL + 0.5));
    let cell = vec2<i32>(floor(vec2(sx, sy) / f32(C)));
    let h = cellHash(cell.x, cell.y, 0, 71);
    if (f32(h & 0xFFFFu) / 65536.0 >= STAR_SHARE) { return vec4(0.0); }
    let g = cellHash(cell.x, cell.y, 1, 72);
    let f = cellHash(cell.x, cell.y, 2, 73);
    let r = (f32(f & 0xFFFFu) + 1.0) / 65536.0;
    let b = min(STAR_MIN * pow(r, -1.0 / STAR_POWER), STAR_MAX);
    let sz = select(1, 2, S >= 10);
    let span = max(C - sz - 1, 1);
    let spot = vec2(1 + i32(g % u32(span)), 1 + i32((g >> 8u) % u32(span)));
    let dd = vec2(sx, sy) - (vec2<f32>(cell * C + spot) + 0.5 * f32(sz));
    let hs = 0.5 * f32(sz);
    let sq = skOver(dd.x, hs, fp) * skOver(dd.y, hs, fp);
    var k = sq;
    if (b > STAR_BRIGHT) {
        let cross = skOver(dd.x, hs + 1.0, fp) * skOver(dd.y, hs, fp)
                  + skOver(dd.x, hs, fp) * skOver(dd.y, hs + 1.0, fp) - 2.0 * sq;
        k += 0.22 * min((b - STAR_BRIGHT) / STAR_BRIGHT, 1.0) * cross;
    }
    if (k <= 0.0) { return vec4(0.0); }
    let w1 = 6.28318530718 * f32(720u + (g >> 16u) % 2520u) / 3600.0;
    let w2 = 6.28318530718 * f32(250u + (f >> 16u) % 830u) / 3600.0;
    let ph1 = f32(h >> 16u) * 0.0000958738;
    let ph2 = f32(g >> 24u) * 0.0245436926;
    let wave = 0.5 + 0.5 * (0.65 * sin(u.cloudK.w * w1 + ph1) + 0.35 * sin(u.cloudK.w * w2 + ph2));
    let faint = 1.0 - smoothstep(STAR_MIN, STAR_BRIGHT, b);
    let depth = clamp(mix(0.18, 0.55, faint) * (1.0 + 1.2 * smoothstep(0.1, 0.5, t)), 0.0, 0.9);
    let tw = 1.0 - depth * wave;
    let temp = f32((f >> 16u) & 0xFFu) / 255.0;
    var c = select(mix(vec3(1.0), vec3(1.0, 0.82, 0.62), (temp - 0.55) / 0.45),
                   mix(vec3(0.72, 0.84, 1.0), vec3(1.0), temp / 0.55), temp < 0.55);
    let rare = (f >> 24u) % 16u;
    if (rare == 0u) { c = mix(c, u.lightC.rgb / max(max(u.lightC.r, u.lightC.g), max(u.lightC.b, 1e-3)), 0.5); }
    if (rare == 1u) { c = mix(c, u.bandB.rgb / max(max(u.bandB.r, u.bandB.g), max(u.bandB.b, 1e-3)), 0.4); }
    return vec4(c * (b * tw * k), k * max(b - STAR_BRIGHT, 0.0) / (STAR_MAX - STAR_BRIGHT));
}

// The strike's column, the copy round the ring nearest the eye.
fn skStrike() -> vec3<f32> {
    var x = u.strikeK.x;
    x += f32(W) * round((sk.eye.x - x) / f32(W));
    var z = u.strikeK.z;
    if (WRAP_Z) { z += f32(D) * round((sk.eye.z - z) / f32(D)); }
    return vec3(x, u.strikeK.y + 1.0, z);
}

// `litSky` at the pixel: the gradient, the band, the stars, the flash, the clouds. `.a` is the
// light it sends the bloom.
fn skSky(q: vec2<f32>) -> vec4<f32> {
    let d = skSkyRay(q);
    let at = skCoords(q, d);
    let sx = at.x;
    let sy = at.y;
    let t = at.z;
    let gradient = u.roofK.w > 0.5;
    var sky = select(u.skyC.rgb, mix(u.skyC.rgb, u.skyHorizon.rgb, t), gradient);
    let day = u.dayA.w;
    if (day > 0.0) {
        let b = smoothstep(0.04, 0.56, t);
        let warm = mix(mix(u.bandA.rgb, u.bandB.rgb, smoothstep(0.0, 0.5, b)), u.bandC.rgb,
                       smoothstep(0.5, 1.0, b));
        sky = mix(sky, mix(warm, daySkyAt(t), smoothstep(0.0, 1.0, day)), day);
    }
    if (gradient && u.dayK.w > 0.0) {
        // The band, a little brighter toward the sun's side of the ring (+x).
        let xs = d.x / max(length(d.xz), 1e-4);
        sky += bandAt(t) * (1.0 + 0.4 * u.sunLean.w * xs);
    }
    var glow = 0.0;
    // YEAR-SUN: the red sun's disc where the ray meets it (`sunDisc`: toward it, its angular
    // radius; `dayL.z` its light, the distance season's), an orange-white core edged by a pixel
    // and a soft magenta-orange glow round it, both from the palette's twilight band.
    if (u.sunDisc.w > 0.0 && u.dayL.z > 0.0) {
        let a = acos(clamp(dot(d, u.sunDisc.xyz), -1.0, 1.0));
        let r = u.sunDisc.w;
        let px = max(sk.right.w, 1e-5);
        let core = 1.0 - smoothstep(r - px, r + px, a);
        let halo = 0.35 * exp(-max(a - r, 0.0) / (1.2 * r));
        let hot = mix(u.bandC.rgb, vec3(1.0), 0.35);
        let rim = mix(u.bandB.rgb, u.bandC.rgb, 0.5);
        sky += (core * hot + (1.0 - core) * halo * rim) * u.dayL.z;
        glow += 0.5 * core * u.dayL.z;
    }
    if (u.cloudBody.w > 0.001) {
        let st = skStar(sx, sy, t, 1.0 / skPxScale()) * (u.cloudBody.w * (1.0 - smoothstep(0.25, 0.6, t)));
        sky += st.rgb * STAR_GAIN;
        glow += st.a * u.dayB.w;
    }
    let flash = u.flashC.w;
    var nearStrike = 0.0;
    if (flash > 0.0) {
        // How far round the horizon from the strike, in sky voxels.
        let sp = skStrike() - sk.eye.xyz;
        var dphi = atan2(d.x, d.z) - atan2(sp.x, sp.z);
        dphi -= SK_TAU * round(dphi / SK_TAU);
        let dx = abs(dphi) / (sk.k.x * f32(S)) / 28.0;
        nearStrike = exp(-dx * dx);
        sky += u.flashC.rgb * (0.04 + 0.06 * nearStrike);
    }
    // CLOUDS: the volumes take the painted clouds' place.
    let cover = select(u.cloudK.x, 0.0, CLOUD_VOLUME);
    if (cover < 0.001) { return vec4(sky, glow); }
    let storm = u.cloudK.z;
    let env = 1.0 - smoothstep(mix(0.22, 0.5, storm), mix(0.52, 0.8, storm), t);
    if (env <= 0.0) { return vec4(sky, glow); }
    let qn = vec2(sx / f32(S) + u.cloudK.y, sy / f32(S) * CLOUD_FLAT);
    let n = cloudNoise(qn);
    let thr = mix(0.74, 0.36, cover) - 0.16 * storm;
    let dens = smoothstep(thr, thr + 0.08, n) * env * smoothstep(0.0, 0.2, cover);
    if (dens <= 0.0) { return vec4(sky, glow); }
    // Lit where the cloud thins toward the sun: its side across the picture, and above.
    let toSun = normalize(vec2(dot(u.sunK.xyz, sk.right.xyz), -max(u.sunK.y, 0.25) * CLOUD_FLAT));
    let n2 = cloudNoise(qn + toSun * 2.0);
    let edge = clamp((n - n2) * 10.0 + 0.2, 0.0, 1.0);
    let lit = edge * u.cloudLit.w;
    let body = u.cloudBody.rgb * (1.15 - 0.45 * dens * (1.0 - lit)) * (1.0 - 0.5 * storm);
    var col = body + u.cloudLit.rgb * lit;
    if (day > 0.0) {
        let sunward = clamp(edge * 2.0 + 0.3 - 0.4 * cover * cover, 0.0, 1.0) * (1.0 - 0.7 * storm);
        let dayCol = mix(u.cloudShade.rgb, u.cloudDay.rgb, sunward) * (1.0 - 0.72 * storm);
        col = mix(col, dayCol, day);
    }
    if (flash > 0.0) {
        col += u.flashC.rgb * (0.12 + 0.5 * nearStrike) * (0.4 + 0.6 * dens);
    }
    return vec4(mix(sky, col, dens * 0.92), glow * (1.0 - dens));
}

// --- the weather -------------------------------------------------------------------------

// Where the ray is inside the strip (0 <= z <= D) and above its floor (y >= 0): its first
// and last t.
fn skStrip(o: vec3<f32>, d: vec3<f32>) -> vec2<f32> {
    var r = vec2(0.0, 1e30);
    if (WRAP_Z) {
        // A torus has no front or back: the ray is in the world's z everywhere.
    } else if (abs(d.z) < 1e-7) {
        if (o.z < 0.0 || o.z > f32(D)) { return vec2(1.0, 0.0); }
    } else {
        let a = (0.0 - o.z) / d.z;
        let b = (f32(D) - o.z) / d.z;
        r = vec2(max(min(a, b), 0.0), max(a, b));
    }
    if (abs(d.y) < 1e-7) {
        if (o.y < 0.0) { return vec2(1.0, 0.0); }
    } else {
        let t0 = (0.0 - o.y) / d.y;
        if (d.y < 0.0) { r.y = min(r.y, t0); } else { r.x = max(r.x, t0); }
    }
    return r;
}

struct FogSpan {
    entry: f32,   // where the ray reaches the band (the segment's end if it never does)
    band: f32,    // its length in the band
    above: f32,   // the exponential tail's integral over the rest
}

// `fogSpan` and `fogDepth`'s tail for segment [ta, tb] of any ray, the band's top at `top`.
fn skFogSpan(o: vec3<f32>, d: vec3<f32>, ta: f32, tb: f32, top: f32) -> FogSpan {
    var s: FogSpan;
    s.entry = tb;
    s.band = 0.0;
    s.above = 0.0;
    // One `return` (CORE-3070: see rcProbeFrom).
    if (!(tb <= ta)) {
        let fw = max(u.fogK.w, 1e-3);
        if (abs(d.y) < 1e-5) {
            let y = o.y + d.y * ta;
            if (y <= top) { s.band = tb - ta; s.entry = ta; }
            else { s.above = (tb - ta) * exp(-(y - top) / fw); }
        } else {
            let tt = (top - o.y) / d.y;
            var b0 = ta;
            var b1 = min(tb, tt);
            var a0 = max(ta, tt);
            var a1 = tb;
            if (d.y < 0.0) {
                b0 = max(ta, tt);
                b1 = tb;
                a0 = ta;
                a1 = min(tb, tt);
            }
            if (b1 > b0) {
                s.band = b1 - b0;
                s.entry = b0;
            }
            if (a1 > a0) {
                let y0 = o.y + d.y * a0;
                let y1 = o.y + d.y * a1;
                s.above = fw / abs(d.y) * abs(exp(-(y0 - top) / fw) - exp(-(y1 - top) / fw));
            }
        }
    }
    return s;
}

// The fog's optical depth over [ta, tb]: `fogDepth`, or `fogDepthDeep` (its billowing top,
// the density where the ray reaches the band and where it ends) in mode 3.
fn skFogDepth(o: vec3<f32>, d: vec3<f32>, ta: f32, tb: f32) -> f32 {
    let base = u.fogK.y + u.fogK.z;
    if (i32(u.fogM.x + 0.5) == 3) {
        let flatTop = skFogSpan(o, d, ta, tb, base);
        let pb = o + d * flatTop.entry;
        let nb = fogNoise(pb.x, pb.z);
        let s = skFogSpan(o, d, ta, tb, base + FOG_BILLOW * (nb - 1.0));
        let pe = o + d * tb;
        let ne = fogNoise(pe.x, pe.z);
        return u.fogK.x * (nb * (s.above + 0.5 * s.band) + ne * 0.5 * s.band);
    }
    let s = skFogSpan(o, d, ta, tb, base);
    let pm = o + d * (s.entry + 0.5 * s.band);
    return u.fogK.x * fogNoise(pm.x, pm.z) * (s.above + s.band);
}

// `splashAt` on a top at world point w (x, z), in voxels, its ring and dot in picture pixels
// (`vpp` voxels a pixel there).
fn skSplash(w: vec2<f32>, copy: i32, vpp: f32) -> f32 {
    let tt = wxTime() / SPLASH_SLOT + 0.5 * f32(copy);
    let slot = floor(tt);
    let phase = tt - slot;
    let c = vec2<i32>(floor(w + 0.5 * f32(copy)));
    let h = cellHash(wrapI(c.x, W), wrapZ(c.y), i32(slot), 180 + copy);
    let chance = dot(u.rainK.xyz, SPLASH_CHANCE);
    let hv = f32(h & 0xFFFFu) / 65535.0;
    if (hv >= chance) { return 0.0; }
    let age = (phase - f32((h >> 16u) & 0xFFu) / 255.0 * (1.0 - SPLASH_LIFE)) / SPLASH_LIFE;
    if (age <= 0.0 || age >= 1.0) { return 0.0; }
    let spot = vec2(0.2) + 0.6 * vec2(f32((h >> 24u) & 0xFu), f32((h >> 28u) & 0xFu)) / 15.0;
    let px = skPxScale();
    let dpx = length(w + 0.5 * f32(copy) - vec2<f32>(c) - spot) / vpp;
    let rpx = (0.08 + 0.22 * sqrt(age)) / vpp;
    let ring = max(1.0 - abs(dpx - rpx) / (0.9 * px), 0.0) * (1.0 - age);
    let dot_ = max(1.0 - dpx / (1.2 * px), 0.0) * (1.0 - smoothstep(0.0, 0.35, age));
    let fade = smoothstep(0.0, 0.08, age) * clamp((chance - hv) / 0.08, 0.0, 1.0);
    return max(ring, dot_) * fade;
}

// Whether rain falls at world point p: open to the sky straight up, or outside the strip.
fn skRainOpen(p: vec3<f32>) -> bool {
    if (p.y >= f32(H) || (!WRAP_Z && (p.z < 0.0 || p.z >= f32(D)))) { return true; }
    if (p.y < 0.0) { return false; }
    let c = vec3<i32>(floor(p));
    return !solidAt(c.x, c.y, c.z) && roofGap(c.x, c.y, c.z) == 0;
}

// `rainStreak` at a layer's point (px, py: today's raster pixels on the layer, y down), its
// width in picture pixels and its length covering the pixel (`fp` raster pixels a picture
// pixel there).
fn skRainStreak(px: f32, py: f32, fp: f32, mode: i32, layer: i32) -> f32 {
    let Sf = f32(S);
    let speed = RAIN_SPEED[mode] * RAIN_LAYER_SPEED[layer];
    let len = RAIN_LEN[mode] * mix(1.0, RAIN_LAYER_SPEED[layer], 0.6);
    let period = len / 0.4;
    let ringPx = f32(W) * Sf;
    let lanes = max(1.0, floor(ringPx / (RAIN_LANE[mode] * Sf) + 0.5));
    let laneW = ringPx / lanes;
    let xs = px - RAIN_SLANT[mode] * py;
    let lf = floor(xs / laneW);
    let lane = wrapI(i32(lf), i32(lanes));
    let h = cellHash(lane, layer, mode, 170);
    let off = (0.15 + 0.7 * f32(h & 0xFFu) / 255.0) * laneW;
    let width = max(1.0, Sf / 10.0) * skPxScale();
    let cx = skOver((xs - lf * laneW - off) / fp, 0.5 * width, 1.0);
    if (cx <= 0.0) { return 0.0; }
    let s = wholeIn3600(speed * (0.85 + 0.3 * f32((h >> 8u) & 0xFFu) / 255.0), period);
    let yp = py / Sf - wxTime() * s + period * f32((h >> 16u) & 0xFFu) / 255.0;
    let cell = floor(yp / period);
    let hc = cellHash(lane, i32(cell), layer * 3 + mode, 171);
    if (f32(hc & 0xFFFFu) / 65535.0 >= RAIN_FILL[mode]) { return 0.0; }
    let pos = yp - cell * period;
    let l = len * (0.75 + 0.5 * f32((hc >> 16u) & 0xFFu) / 255.0);
    let cy = skOver(pos - 0.5 * l, 0.5 * l, max(fp / Sf, 1e-4));
    return cx * cy * (0.35 + 0.65 * clamp(pos / l, 0.0, 1.0));
}

// Periodise the camera-facing rain plane over the torus. Projecting onto `right`
// alone is not periodic in either world axis at an arbitrary yaw. Blend the four
// translated planes: opposite edges (and their slopes) meet, with today's streak
// widths, speeds and slant. Rings call the original plane exactly as before.
fn skRainAt(p: vec3<f32>, fp: f32, mode: i32, layer: i32) -> f32 {
    let Sf = f32(S);
    let py = -p.y * Sf;
    if (!WRAP_Z) { return skRainStreak(dot(p, sk.right.xyz) * Sf, py, fp, mode, layer); }
    let size = vec2(f32(W), f32(D));
    let q = p.xz - floor(p.xz / size) * size;
    let blend = smoothstep(vec2(0.0), size, q);
    let a = vec3(q.x, p.y, q.y);
    let dx = vec3(f32(W), 0.0, 0.0);
    let dz = vec3(0.0, 0.0, f32(D));
    let r00 = skRainStreak(dot(a, sk.right.xyz) * Sf, py, fp, mode, layer);
    let r10 = skRainStreak(dot(a - dx, sk.right.xyz) * Sf, py, fp, mode, layer);
    let r01 = skRainStreak(dot(a - dz, sk.right.xyz) * Sf, py, fp, mode, layer);
    let r11 = skRainStreak(dot(a - dx - dz, sk.right.xyz) * Sf, py, fp, mode, layer);
    return mix(mix(r00, r10, blend.x), mix(r01, r11, blend.x), blend.y);
}

// `boltAt` in the vertical plane through the struck column facing the camera: the light the
// bolt adds at this pixel (ray o + t d, the surface `depth` along the view axis).
const BOLT_ABOVE: f32 = 32.0;
fn skBolt(o: vec3<f32>, d: vec3<f32>, depth: f32) -> vec3<f32> {
    let sp = skStrike();
    var nh = vec3(cam.fwd.x, 0.0, cam.fwd.z);
    if (length(nh) < 1e-3) { nh = vec3(sk.up.x, 0.0, sk.up.z); }
    nh = normalize(nh);
    let den = dot(d, nh);
    if (abs(den) < 1e-4) { return vec3(0.0); }
    let tb = dot(sp - o, nh) / den;
    let zb = tb * dot(d, cam.fwd.xyz);
    if (tb <= 0.0 || zb > depth) { return vec3(0.0); }
    let pw = o + d * tb;
    let p = vec2(dot(pw - sp, sk.right.xyz), -pw.y);
    let end = vec2(0.0, -sp.y);
    if (abs(p.x - end.x) > 24.0 || p.y > end.y + 2.0) { return vec3(0.0); }
    let top = vec2(boltHash(0, 192) * 8.0, -(f32(H) + BOLT_ABOVE));
    let segH = (end.y - top.y) / f32(BOLT_SEGS);
    let swing = BOLT_SWING * segH * 2.0;
    var drift = 0.0;
    for (var j = 1; j <= BOLT_SEGS; j++) { drift += boltHash(j, 190) * swing; }
    let forkAt0 = 3 + i32((boltHash(0, 193) + 0.5) * 5.0);
    let forkAt1 = forkAt0 + 3 + i32((boltHash(1, 193) + 0.5) * 5.0);
    var fork0 = top;
    var fork1 = top;
    var dist = 1e9;
    var a = top;
    var walk = 0.0;
    for (var i = 1; i <= BOLT_SEGS; i++) {
        walk += boltHash(i, 190) * swing;
        let f = f32(i) / f32(BOLT_SEGS);
        var y = top.y + segH * f32(i);
        if (i < BOLT_SEGS) { y += boltHash(i, 191) * 0.5 * segH; }
        let b = vec2(top.x + walk + (end.x - top.x - drift) * f, y);
        if (abs(p.y - 0.5 * (a.y + b.y)) < segH + 2.0) {
            dist = min(dist, kinkDist(p, a, b, boltHash(i, 197) * 2.0 * BOLT_KINK * segH));
        }
        if (i == forkAt0) { fork0 = b; }
        if (i == forkAt1) { fork1 = b; }
        a = b;
    }
    var fd = 1e9;
    for (var f = 0; f < 2; f++) {
        let side = select(1.0, -1.0, boltHash(f, 194) < 0.0);
        var fa = select(fork1, fork0, f == 0);
        for (var j = 1; j <= FORK_SEGS; j++) {
            let fb = fa + vec2(side * (0.3 + 0.9 * (boltHash(10 * f + j, 195) + 0.5)) * 0.6 * segH,
                               segH * (0.45 + 0.4 * (boltHash(10 * f + j, 196) + 0.5)));
            fd = min(fd, kinkDist(p, fa, fb, boltHash(10 * f + j, 198) * 0.3 * segH)
                             + f32(j) * 0.4 / f32(S));
            fa = fb;
        }
    }
    let vpp = skVpp(zb);
    let w = max(0.75, f32(S) / 9.0) * skPxScale();
    let core = clamp(w + 0.5 - dist / vpp, 0.0, 1.0) + 0.55 * clamp(0.5 * w + 0.5 - fd / vpp, 0.0, 1.0);
    let glow = exp(-dist / 0.9) + 0.4 * exp(-fd / 0.6);
    let coreC = vec3(0.92, 0.9, 1.0);
    let glowC = mix(u.lightC.rgb, vec3(0.62, 0.42, 1.0), 0.6);
    return u.strikeK.w * (2.2 * core * coreC + 0.6 * glow * glowC);
}

// The haze at today's z `z` (the core's switch on, by world z whatever its rule: the layers
// and the veil are placed by it already).
fn skHazeAt(z: f32) -> f32 { return select(0.0, hazeAt(z), HAZE_ON && !WRAP_Z); }

// `weatherAt` for the pixel's ray o + t d ending at view depth `depth` (SKY_DEPTH: none), over
// colour `bg`; premultiplied (colour, coverage).
fn skWeather(o: vec3<f32>, d: vec3<f32>, depth: f32, surface: vec4<u32>, bg: vec3<f32>) -> vec4<f32> {
    var c = vec3(0.0);
    var a = 0.0;
    let along = max(dot(d, cam.fwd.xyz), 1e-4);
    let torusHaze = WRAP_Z && HAZE_ON && cam.haze.z > 0.0;
    let fullT = select(SKY_DEPTH, rcGroundExit(o, d, sk.eye.xyz, cam.haze.z), torusHaze);
    let full = select(SKY_DEPTH, fullT * along, torusHaze);
    let sky = depth >= full;
    let strip = skStrip(o, d);
    let endDepth = min(depth, full);
    let tEnd = min(select(depth / along, cam.originY.w, depth >= SKY_DEPTH), fullT);
    let d0 = select(cam.haze.x, sk.v.y, WRAP_Z);

    if (!VOLUMETRIC && u.fogK.x > 0.0) {
        let ta = strip.x;
        let tb = min(strip.y, tEnd);
        if (tb > ta) {
            let tr = exp(-skFogDepth(o, d, ta, tb));
            if (tr < 0.999) {
                var fl = u.fogC.rgb + u.rainC.w * sunInAirC();
                if (GLOW && u.fogC.w > 0.0) {
                    var pg = o + d * max(tb - 1.5, ta);
                    pg.y = max(pg.y, 0.5);
                    fl += u.fogC.w * glowAt(pg);
                }
                over(&c, &a, fl, 1.0 - tr);
            }
        }
    }

    let wsum = u.rainK.x + u.rainK.y + u.rainK.z;
    if (wsum > 0.0 || u.rainH.x + u.rainH.y + u.rainH.z > 0.0) {
        // Today's z of the end: by world z, or (the haze by distance) its depth behind d0.
        var zEq = f32(D);
        if (!sky) {
            let pe = o + d * tEnd;
            zEq = select(clamp(pe.z, 0.0, f32(D)), clamp(endDepth - d0, 0.0, f32(D)), cam.haze.y > 0.5 || WRAP_Z);
        }
        var gust = 1.0;
        if (u.rainK.z > 0.0 || u.rainH.z > 0.0) {
            let p0 = o + d * (d0 / along);
            gust = gustAt(p0.x - 0.24 * p0.y);
        }
        var curtain = vec3(0.0);
        var dark = 0.0;
        if (sky) {
            const Y = vec3(0.2126, 0.7152, 0.0722);
            dark = 1.0 - smoothstep(0.0, RAIN_CURTAIN_RAMP, dot(u.rainC.rgb, Y) - dot(bg, Y));
            curtain = bg * RAIN_CURTAIN;
        }
        let veil = dot(u.rainH.xyz, RAIN_VEIL * vec3(1.0, 1.0, gust)) * zEq / f32(max(D, 1));
        if (veil > 0.0) { over(&c, &a, mix(hazed(u.rainC.rgb, 0.5), curtain, dark), veil); }
        // Splashes where the ray ended on an open solid top.
        let kind = (surface.y >> 11u) & 3u;
        if (!sky && kind == 1u && (surface.y & 7u) == 1u) {
            let cx = i32(surface.x & 0xFFFu);
            let cy = i32((surface.x >> 12u) & 0x1FFu);
            let cz = i32(surface.x >> 21u);
            if (cy + 1 < TOP && !solidAt(cx, cy + 1, cz) && roofGap(cx, cy, cz) == 0) {
                let pe = o + d * tEnd;
                let vpp = skVpp(depth);
                let sp = max(skSplash(pe.xz, 0, vpp), skSplash(pe.xz, 1, vpp));
                if (sp > 0.0) {
                    let sc = hazed(mix(u.rainC.rgb, vec3(u.dayL.x), 0.15), skHazeAt(zEq));
                    over(&c, &a, sc, 0.5 * sp);
                }
            }
        }
        // The streaks, far layers first.
        for (var l = 2; l >= 0; l--) {
            let zl = RAIN_DEPTH[l] * f32(D);
            let L = d0 + zl;
            if (L <= 0.0 || endDepth <= L) { continue; }
            let pl = o + d * (L / along);
            if (!skRainOpen(pl)) { continue; }
            let rc = mix(hazed(u.rainC.rgb, skHazeAt(zl)), curtain, dark);
            let fp = skVpp(L) * f32(S);
            for (var m = 0; m < 3; m++) {
                let wm = u.rainK[m];
                if (wm <= 0.0) { continue; }
                let st = skRainAt(pl, fp, m, l);
                if (st <= 0.0) { continue; }
                let g = select(1.0, gust, m == 2);
                let cover = st * wm * g * RAIN_ALPHA[m] * RAIN_LAYER_ALPHA[l];
                over(&c, &a, rc, clamp(cover * mix(1.0, RAIN_CURTAIN_ALPHA, dark), 0.0, 1.0));
            }
        }
    }

    if (u.strikeK.w > 0.0) {
        c += skBolt(o, d, endDepth);
    }
    return vec4(c, a);
}

// --- the pass ----------------------------------------------------------------------------

// The pass's work at pixel `gid`. CLOUD-VOXELS: `shadow` darkens what was drawn here (the
// cloud cells' shadow at its point) and `cloud` (premultiplied) is the cells' faces laid over it,
// both from `atmosClouds`; the plain `atmos` passes none, so it binds none of their inputs.
fn skAtmosAt(gid: vec3<u32>, shadow: f32, cloud: vec4<f32>) {
    let size = rcSize();
    let p = vec2<i32>(gid.xy);
    let q = vec2<f32>(gid.xy) + 0.5;
    let c = textureLoad(atColour, p, 0);
    var rgb = c.rgb;
    let surface = textureLoad(atSurface, rcScenePixel(p, size, textureDimensions(atSurface), sk.v.zw), 0);
    // GLOW-HAZE: the emitter's light times its glow strength (1 but for a fine plant's own).
    let resolvedGlow = all(textureDimensions(atGlow) == size);
    // A resolved glow is a blend of capped samples: its cap is the strongest glow strength.
    let haze = select(rcHazeOf(surface.w), 1.0 + 127.0 / RC_HAZE_STEPS, resolvedGlow);
    var emit = rcLinear(unpack4x8unorm(surface.w).rgb) * haze;
    // GLOW-EDGE: under a resolve, the emitters' share of the pixel (the resolved glow's alpha)
    // keeps the bloom's crisp emitters anti-aliased too (`rcore_bloom.wgsl`'s add); without one
    // the add keeps its own test of the drawn emission.
    var skEmitShare = 0.0;
    if (resolvedGlow) {
        let g = textureLoad(atGlow, p, 0);
        emit = g.rgb;
        skEmitShare = clamp(g.a, 0.0, 1.0);
    }
    let o = cam.origin.xyz + q.x * cam.originX.xyz + q.y * cam.originY.xyz;
    let d = normalize(cam.dir.xyz + q.x * cam.dirX.xyz + q.y * cam.dirY.xyz);
    // The whole sky for the core's placeholder, by the pixel's sky share.
    let share = 1.0 - clamp(c.a, 0.0, 1.0);
    if (share > 0.0) {
        let full = skSky(q);
        rgb += share * (full.rgb - rcSkyDir(d));
        emit += vec3(share * full.a);
        if (share * full.a > 0.0) { skEmitShare = 1.0; }
    }
    // All world passes have completed, including hardware sun and water composition.
    // Use this pixel's actual sky sample, including the horizon gradient and weather's
    // current illumination, so a fully hazed surface and an empty ray have no seam.
    // Reconstruct the drawn surface position; copies keep their own coordinates.
    let depth = bitcast<f32>(surface.z);
    let point = o + d * (depth / max(dot(d, cam.fwd.xyz), 1e-6));
    // CLOUDS: the shadow on whatever was drawn here.
    if (CLOUD_VOLUME && c.a > 0.0 && depth < 0.5 * SKY_DEPTH) {
        rgb *= 1.0 - clamp(c.a, 0.0, 1.0) * shadow;
    }
    let fullHaze = rcFullHaze(rcGroundDistance(point, sk.eye.xyz));
    if (fullHaze > 0.0 && c.a > 0.0) {
        let horizon = skSky(q);
        rgb = mix(rgb, horizon.rgb, fullHaze);
        emit = mix(emit, vec3(horizon.a), fullHaze);
        skEmitShare = mix(skEmitShare, select(0.0, 1.0, horizon.a > 0.0), fullHaze);
    }
    // CLOUDS: the far deck behind (over the sky, and over land as it fades into the sky), then
    // the cloud cells' faces in front of what the ray met (their own pass kept only what is in
    // front of it, or behind land as much as the land fades into the sky).
    if (CLOUD_VOLUME) {
        let sky = depth >= 0.5 * SKY_DEPTH || c.a <= 0.0;
        let behind = select((1.0 - clamp(c.a, 0.0, 1.0)) + clamp(c.a, 0.0, 1.0) * fullHaze, 1.0, sky);
        let far = clFar(d);
        let k = far.a * behind;
        rgb = mix(rgb, far.rgb, k);
        emit *= 1.0 - k;
        rgb = rgb * (1.0 - cloud.a) + cloud.rgb;
        emit *= 1.0 - cloud.a;
        skEmitShare *= (1.0 - k) * (1.0 - cloud.a);
    }
    if (sk.k.w > 0.5) {
        let depth = bitcast<f32>(surface.z);
        let w = skWeather(o, d, depth, surface, rgb);
        rgb = rgb * (1.0 - w.a) + w.rgb;
    }
    textureStore(outLit, p, vec4(rgb, 1.0));
    // Alpha: what share of the halo the add gives the pixel under a resolve (1 without one).
    textureStore(outBloom, p, vec4(min(emit, vec3(haze)), 1.0 - skEmitShare));
}

@compute @workgroup_size(8, 8)
fn atmos(@builtin(global_invocation_id) gid: vec3<u32>) {
    rcSetup();
    let size = rcSize();
    if (gid.x < size.x && gid.y < size.y) {
        skAtmosAt(gid, 0.0, vec4(0.0));
    }
}

// CLOUD-VOXELS: the atmosphere with the cloud cells (`CLOUD_VOLUME`; any look but the painted
// sky's): their shadow at what the pixel met, and their faces over it.
@compute @workgroup_size(8, 8)
fn atmosClouds(@builtin(global_invocation_id) gid: vec3<u32>) {
    rcSetup();
    let size = rcSize();
    if (gid.x < size.x && gid.y < size.y) {
        let p = vec2<i32>(gid.xy);
        let q = vec2<f32>(gid.xy) + 0.5;
        let surface = textureLoad(atSurface, rcScenePixel(p, size, textureDimensions(atSurface), sk.v.zw), 0);
        let depth = bitcast<f32>(surface.z);
        let o = cam.origin.xyz + q.x * cam.originX.xyz + q.y * cam.originY.xyz;
        let d = normalize(cam.dir.xyz + q.x * cam.dirX.xyz + q.y * cam.dirY.xyz);
        var shadow = 0.0;
        if (depth < 0.5 * SKY_DEPTH) {
            shadow = clShadowAt(o + d * (depth / max(dot(d, cam.fwd.xyz), 1e-6)));
        }
        skAtmosAt(gid, shadow, clComposite(p));
    }
}

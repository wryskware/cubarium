// RC-WATER's kernels (after `rcore.wgsl` and `rcore_water.wgsl`): the water pass and the
// refine where water is near.

// --- the water pass: after the primary, before the flag ------------------------------------
//
// Each pixel whose walk passed a 4^3 brick holding water (the surface output's high byte)
// walks its centre ray's water from the eye to what it met, over the primary's colour; every
// other pixel's colour is copied. Writes the colour the flag pass reads (a: 1 where the ray
// met water, which is something met), where the ray met water, and the surface again with
// that in its w (the view depth's bits, 0 for none) for the refine passes.

@group(2) @binding(16) var wetOut: texture_storage_2d<rgba16float, write>;
@group(2) @binding(17) var waterOut: texture_storage_2d<r32float, write>;
@group(2) @binding(18) var dryIn: texture_2d<f32>;
@group(2) @binding(19) var surfaceIn: texture_2d<u32>;
@group(2) @binding(20) var wetSurfaceOut: texture_storage_2d<rgba32uint, write>;

@compute @workgroup_size(8, 8)
fn water(@builtin(global_invocation_id) gid: vec3<u32>) {
    rcSetup();
    let size = rcSize();
    if (gid.x >= size.x || gid.y >= size.y) { return; }
    let p = vec2<i32>(gid.xy);
    var c = textureLoad(dryIn, p, 0);
    var wd = SKY_DEPTH;
    let s = textureLoad(surfaceIn, p, 0);
    if (rcWaterNear(s)) {
        let q = vec2<f32>(gid.xy) + 0.5;
        let d = rcRayD(q);
        RC_SEEN = BIT_WATER;
        let w = rcWater(rcRayO(q), d, 0.0, rcTOf(bitcast<f32>(s.z), d), c.rgb);
        if (w.t >= 0.0) {
            c = vec4(w.rgb, 1.0);
            wd = w.t * dot(d, cam.fwd.xyz);
        }
    }
    textureStore(wetOut, p, c);
    textureStore(waterOut, p, vec4(wd, 0.0, 0.0, 0.0));
    textureStore(wetSurfaceOut, p, vec4(s.xyz, select(0u, bitcast<u32>(wd), wd < SKY_DEPTH)));
}

// --- the refine where water is near (`rcore.wgsl`'s `refine` leaves these pixels) ----------
//
// Its own kernel, so the water's code costs the dry refine nothing. For the listed pixels
// whose neighbourhood's centre rays met water (`centreSurface` is the water pass's copy, w
// where the ray met water). As `refine`: the neighbourhood's centre texels and their colours
// before the water (`centreColour` is the primary's) are reused, and each of the nine
// samples walks its own water over its colour from a margin before the nearest water there,
// the entry's surface terms shared between samples through one face texel.

@compute @workgroup_size(64)
fn refineWater(@builtin(global_invocation_id) gid: vec3<u32>) {
    rcSetup();
    if (gid.x >= refineList.args.w) { return; }
    let packed = refineList.px[gid.x];
    let p = vec2<i32>(vec2(packed & 0xFFFFu, packed >> 16u));
    let size = vec2<i32>(rcSize());
    let px = vec2<f32>(p);
    var keys: array<vec2<u32>, 13>;
    var cols: array<vec3<f32>, 13>;
    var known = 0;
    var nearest = SKY_DEPTH;
    var near = false;
    var waterNearest = SKY_DEPTH;
    var centreC = vec3(0.0);
    var centreS = vec4(0u);
    for (var j = -1; j <= 1; j++) {
        for (var i = -1; i <= 1; i++) {
            let q = clamp(p + vec2(i, j), vec2(0), size - 1);
            let surface = textureLoad(centreSurface, q, 0);
            if (surface.w != 0u) {
                near = true;
                waterNearest = min(waterNearest, bitcast<f32>(surface.w));
            }
            let key = surface.xy;
            let c = textureLoad(centreColour, q, 0).rgb;
            if (i == 0 && j == 0) { centreC = c; centreS = surface; }
            if ((key.y & 7u) != 7u) {
                keys[known] = vec2(key.x, key.y & KEY_TEXEL);
                cols[known] = c;
                known++;
                nearest = min(nearest, bitcast<f32>(surface.z));
            }
        }
    }
    if (!near) { return; }
    // The last two entry texels' surface terms, shared by the next samples through them; and the
    // mirror's image, traced once a pixel (the first sample on a surface's), the rest of the
    // terms by texel.
    var lastKey = vec2(0xFFFFFFFFu);
    var lastTerms: RcTerms;
    var prevKey = vec2(0xFFFFFFFFu);
    var prevTerms: RcTerms;
    var mirrored = false;
    var image = vec3(0.0);
    var sum = vec3(0.0);
    var hits = 0.0;
    // The centre first (its colour and depth are the primary's), then the other eight.
    for (var s = 0; s < 10; s++) {
        let ij = select(vec2((s - 1) / 3, (s - 1) % 3), vec2(1, 1), s == 0);
        if (s == 5) { continue; }   // the centre's place in the grid
        let q = px + (vec2(f32(ij.y), f32(ij.x)) + 0.5) / 3.0;
        var o: vec3<f32>;
        var d: vec3<f32>;
        var tEnd: f32;
        var c: vec3<f32>;
        var met: bool;
        let tFrom = max(waterNearest / max(dot(rcRayD(q), cam.fwd.xyz), 1e-3) - REFINE_MARGIN, 0.0);
        if (s == 0) {
            o = rcRayO(q);
            d = rcRayD(q);
            tEnd = rcTOf(bitcast<f32>(centreS.z), d);
            c = centreC;
            met = (centreS.y & 7u) != 7u;
        } else {
            var tStart = 0.0;
            if (nearest < SKY_DEPTH) {
                tStart = max(nearest / max(dot(rcRayD(q), cam.fwd.xyz), 1e-3) - REFINE_MARGIN, 0.0);
            }
            let pr = rcProbeFrom(q, tStart);
            let key = rcKey(pr);
            var found = -1;
            if (pr.kind != KIND_SKY) {
                for (var k = 0; k < known; k++) {
                    if (all(keys[k] == key)) { found = k; }
                }
            }
            if (found >= 0) {
                c = cols[found];
            } else {
                c = rcShade(pr).rgb;
                if (known < 13 && pr.kind != KIND_SKY) {
                    keys[known] = key;
                    cols[known] = c;
                    known++;
                }
            }
            o = pr.o;
            d = pr.d;
            tEnd = pr.t;
            met = pr.kind != KIND_SKY;
        }
        RC_SEEN = BIT_WATER;
        let w = rcWaterWalk(o, d, tFrom, tEnd);
        if (w.t >= 0.0) {
            met = true;
            if (rcStreamLook() != SL_FLAT && (w.mode == WM_FALLING || w.mode == WM_SMOOTH)) {
                // RC-STREAM: a candidate's falling water takes its terms at each sample (no
                // texel steps), the mirror's image still traced once a pixel.
                var tr = rcWaterTerms(o, d, w, !mirrored);
                if (!mirrored && tr.f > 0.0) {
                    mirrored = true;
                    image = tr.refl;
                }
                tr.refl = image;
                c = rcWaterCompose(w, tr, c);
            } else if (cam.opts2.y != 0u) {
                c = rcWaterCompose(w, rcWaterTerms(o, d, w, true), c);
            } else {
                let wk = rcWaterKey(o, d, w);
                if (all(wk == prevKey)) {
                    // The texel before last: swap the two.
                    let k = lastKey;
                    let t = lastTerms;
                    lastKey = prevKey;
                    lastTerms = prevTerms;
                    prevKey = k;
                    prevTerms = t;
                } else if (any(wk != lastKey)) {
                    prevKey = lastKey;
                    prevTerms = lastTerms;
                    lastTerms = rcWaterTerms(o, d, w, !mirrored);
                    lastKey = wk;
                    if (!mirrored && lastTerms.f > 0.0) {
                        mirrored = true;
                        image = lastTerms.refl;
                    }
                    lastTerms.refl = image;
                }
                c = rcWaterCompose(w, lastTerms, c);
            }
        }
        sum += c;
        hits += select(0.0, 1.0, met);
    }
    textureStore(refineOut, p, vec4(sum / 9.0, hits / 9.0));
}

// CLOUDS (Wrysk, 2026-12-06: "include them as actual volumetric objects in the world ... in
// like a virtual layer above the actual sim volume"): a look trial of clouds as volumes in a
// slab above the map, drawn by the atmosphere pass (`rcore_sky.wgsl`'s `atmos`) over what the
// world passes drew. See `render_core/clouds.rs`. Composed after `rcore_sky.wgsl` into the
// core's module; its code runs only in the pipeline built with `CLOUD_VOLUME` (any look but
// the painted sky's), so today's atmosphere pipeline carries none of it.
//
// The slab: world y from `sk.c0.x` to `sk.c0.y`, every lap of the torus, drawn under the curve
// as the land is (`rcBendDrop`). Over the sky it reaches `clReach()` from the eye (past the
// land's draw distance: from the ground the clouds go on down to the horizon), fading out
// over the reach's far half; in front of land it stops at what the ray met.

override CLOUD_VOLUME: bool = false;

// The march's caps (`clouds::SOFT_STEPS`, `clouds::CELL_STEPS`).
const CL_SOFT_STEPS: i32 = 48;
const CL_CELL_STEPS: i32 = 192;
// Optical depth a voxel through a full soft cloud, and through a cell.
const CL_SOFT_SIGMA: f32 = 0.09;
const CL_CELL_SIGMA: f32 = 0.5;
const CL_SALT: i32 = 150;

fn clLook() -> i32 { return i32(sk.c0.w + 0.5); }
fn clView() -> i32 { return i32(sk.c1.y + 0.5); }
fn clH() -> f32 { return max(sk.c0.y - sk.c0.x, 1.0); }
// CLOUDS-R2: how far from the eye clouds are drawn, ground voxels (`Clouds::reach`).
fn clReach() -> f32 { return max(sk.c2.w, 0.0) * f32(max(W, D)); }
// The noise the field is made from (fbm, every octave looping with the torus; mean about
// 0.51, spread about 0.12 at the defaults).
fn clNoise(q: vec2<f32>) -> f32 {
    let f = 1.0 / max(sk.c1.x, 1.0);
    let lap = f32(D);
    return 0.5333 * vnoiseZ(q, f, 0, CL_SALT, lap) + 0.2667 * vnoiseZ(q, 2.0 * f, 1, CL_SALT, lap)
         + 0.1333 * vnoiseZ(q, 4.0 * f, 2, CL_SALT, lap) + 0.0667 * vnoiseZ(q, 8.0 * f, 3, CL_SALT, lap);
}

// --- the field ---------------------------------------------------------------------------

// THE FIELD: how much cloud stands over ground column `xz` (world voxels), 0..1: the share of
// the slab's thickness its cloud fills. Made up here: fbm value noise whose every octave is a
// whole number of periods round x and z (`vnoiseZ`), so it meets itself at the wrap; drifting
// along +x with the painted clouds (`cloudK.y`, voxels, wrapped at the ring's width); its
// amount from the weather's cover and storm (`cloudK.x`, `cloudK.z`). Cover 0: none.
//
// SIM-FED (later): a coarse grid of cloud thickness per coarse column, fed like the world's
// planes, replaces this body and nothing else: read it at (xz.x - drift, xz.y) / the column's
// size, bilinear for `soft`, nearest for the cell looks.
fn clField(xz: vec2<f32>) -> f32 {
    let cover = clamp(u.cloudK.x, 0.0, 1.0);
    var t = 0.0;
    if (cover > 0.0) {
        let q = vec2(xz.x - u.cloudK.y, xz.y);
        let n = clNoise(q);
        // CLOUDS-R2: the threshold is the noise's quantile at 1 - cover (a normal's, Tukey's
        // lambda approximation of its inverse), so about `cover` of the columns carry cloud
        // (round 1's 0.75 - cover / 2 left a third of them at the patchy preset's 0.4). The
        // storm thickens it.
        let p = clamp(1.0 - cover, 0.002, 0.998);
        let z = 4.91 * (pow(p, 0.14) - pow(1.0 - p, 0.14));
        let thr = 0.51 + 0.122 * z - 0.03 - 0.1 * u.cloudK.z;
        t = smoothstep(thr, thr + 0.18, n) * smoothstep(0.0, 0.1, cover);
        // CLOUDS-R2: a closed sky keeps its relief: past half cover the columns' thickness
        // follows the noise (thin and thick stretches, a lumpy underside) rather than all
        // filling the slab, more so in a storm.
        let relief = smoothstep(0.5, 1.0, cover) * (0.6 + 0.4 * u.cloudK.z);
        t *= mix(1.0, 0.2 + 0.8 * smoothstep(0.35, 0.65, n), relief);
    }
    return t;
}

// A column's cloud: a nearly flat floor and a domed roof, both meeting at a fifth of the
// slab's height as the field thins to nothing. CLOUDS-R2: a storm's floor hangs in lumps
// (a finer noise, looping as the field does): rolls of dark cloud under the deck.
fn clFloor(xz: vec2<f32>, f: f32) -> f32 {
    var lo = sk.c0.x + clH() * 0.2 * (1.0 - f);
    let storm = u.cloudK.z;
    if (storm > 0.0) {
        let q = vec2(xz.x - u.cloudK.y, xz.y);
        let bump = vnoiseZ(q, 3.0 / max(sk.c1.x, 1.0), 5, CL_SALT + 2, f32(D));
        lo += clH() * 0.3 * storm * smoothstep(0.35, 0.75, bump) * f;
    }
    return lo;
}
fn clRoof(f: f32) -> f32 { return sk.c0.x + clH() * (0.2 + 0.8 * f); }

// `soft`: the density (0..1) at world point `p` in a column of field `f`: the column's
// shape, its surface pushed in by billows (a finer noise, looping as the field does).
fn clSoftAt(p: vec3<f32>, f: f32) -> f32 {
    var dens = 0.0;
    if (f > 0.002) {
        let lo = clFloor(p.xz, f);
        let hi = clRoof(f);
        let q = vec2(p.x - u.cloudK.y + 0.71 * p.y, p.z + 0.43 * p.y);
        let det = vnoiseZ(q, 6.0 / max(sk.c1.x, 1.0), 4, CL_SALT + 1, f32(D));
        let inside = min(p.y - lo, hi - p.y) - 0.35 * (hi - lo) * (1.0 - det);
        dens = smoothstep(0.0, 0.25 * (hi - lo) + 1.0, inside);
    }
    return dens;
}

// The cloud's colour: `lit` the sun reaching it (0..1), `up` how high in the cloud (0..1,
// the sky's light). By day the painted clouds' body and shaded underside (storm-coloured as
// today); at night a dark shape against the sky, no glow; a flash lights it.
// CLOUDS-R2: `thick`, the column's field (0..1): a storm darkens its thick stretches most and
// keeps some light in its thin ones and on its sunward sides (round 1 darkened every face of a
// storm alike, to a flat dark sheet); the colours stay the weather's.
fn clColour(lit: f32, up: f32, thick: f32) -> vec3<f32> {
    let storm = u.cloudK.z;
    let sunUp = smoothstep(0.0, 0.15, u.sunK.y);
    let sunward = clamp(0.2 + 0.8 * lit * sunUp + 0.15 * up, 0.0, 1.0) * (1.0 - 0.45 * storm);
    let dayCol = mix(u.cloudShade.rgb, u.cloudDay.rgb, sunward) * (1.0 - storm * (0.3 + 0.6 * thick));
    let nightCol = mix(u.skyC.rgb, u.skyHorizon.rgb, 0.5) * (0.45 + 0.15 * up) * (1.0 - 0.5 * storm);
    return mix(nightCol, dayCol, u.dayA.w) + u.flashC.rgb * (0.12 + 0.3 * up);
}

// --- where a ray meets the slab ------------------------------------------------------------

// The span [x, y] of ray o + t d (drawn) the clouds can be on: inside the slab (lowered by
// the curve's largest drop within the reach), from `tFrom`, before `tEnd` and the reach.
// Empty: y <= x. CLOUDS-R2: over the sky the clouds go past the land's draw distance (round 1
// stopped them there, `rcGroundExit`: from a camera on the ground, tilted up, only rays
// steeper than about 20 degrees met the slab before it, so the sky below was empty).
fn clSpan(o: vec3<f32>, d: vec3<f32>, tFrom: f32, tEnd: f32) -> vec2<f32> {
    let reach = clReach();
    let bendR = length(sk.eye.xz - cam.bend.xy) + reach;
    let lo = sk.c0.x - rcBendDrop(cam.bend, vec3(cam.bend.x + bendR, 0.0, cam.bend.y));
    let hi = sk.c0.y;
    var r = vec2(tFrom, tEnd);
    if (abs(d.y) < 1e-6) {
        if (o.y < lo || o.y > hi) { r = vec2(1.0, 0.0); }
    } else {
        let a = (lo - o.y) / d.y;
        let b = (hi - o.y) / d.y;
        r = vec2(max(min(a, b), tFrom), min(max(a, b), tEnd));
    }
    if (WRAP_Z) {
        r.y = min(r.y, rcGroundExit(o, d, sk.eye.xyz, reach));
    } else {
        // A ring's clouds stand over its strip; past it the backdrop stays.
        let s = skStrip(o, d);
        r = vec2(max(r.x, s.x), min(r.y, s.y));
    }
    // An orthographic view under the layer: its rays start far behind the picture, as if
    // above the clouds; only the clouds past the focus's depth are drawn.
    if (clView() == 3 && !skPerspective()) {
        r.x = max(r.x, sk.c2.y);
    }
    // No reach: at most four maps of cloud.
    r.y = min(r.y, r.x + 4.0 * f32(max(W, D)));
    return r;
}

// CLOUDS-COST: the world height along drawn ray o + t d (its drawn height lifted by the curve's
// drop), and its slope. Along a line the drop `k max(0, r - flat)^2` is convex in t, so the
// height falls (or not at all) and then only rises: a level is crossed at most twice, and the
// height's highest point over a stretch is at one of its ends (`clouds::ray_height`).
fn clRayY(o: vec3<f32>, d: vec3<f32>, t: f32) -> f32 {
    let p = o + d * t;
    return p.y + rcBendDrop(cam.bend, p);
}
fn clRaySlope(o: vec3<f32>, d: vec3<f32>, t: f32) -> f32 {
    let rel = o.xz + d.xz * t - cam.bend.xy;
    let r = length(rel);
    var s = d.y;
    if (r > cam.bend.w) {
        s += 2.0 * cam.bend.z * (1.0 - cam.bend.w / r) * dot(rel, d.xz);
    }
    return s;
}

// How finely the bend's crossings are found: a span halved this many times (2048 voxels of
// ray to an eighth of a voxel or less).
const CL_HALVINGS: i32 = 16;

// Where in [a, b] the world height crosses `level`, the height on one side at `a` and on the
// other at `b` (one crossing between): the bracket [x, y] round it, `a`'s side at x.
fn clCross(o: vec3<f32>, d: vec3<f32>, a: f32, b: f32, level: f32) -> vec2<f32> {
    var lo = a;
    var hi = b;
    let under = clRayY(o, d, a) < level;
    for (var i = 0; i < CL_HALVINGS; i++) {
        let m = 0.5 * (lo + hi);
        if ((clRayY(o, d, m) < level) == under) { lo = m; } else { hi = m; }
    }
    return vec2(lo, hi);
}

// The height's lowest point in [a, b]: the bracket [x, y] round it (the slope only grows).
fn clLowest(o: vec3<f32>, d: vec3<f32>, a: f32, b: f32) -> vec2<f32> {
    var lo = a;
    var hi = b;
    for (var i = 0; i < CL_HALVINGS; i++) {
        let m = 0.5 * (lo + hi);
        if (clRaySlope(o, d, m) < 0.0) { lo = m; } else { hi = m; }
    }
    return vec2(lo, hi);
}

// CLOUDS-COST: **the part of span `s` where the ray's world height is within [y0, y1]**: from
// the first such point to the last (a ray that dips under the band and climbs back in keeps
// the stretch between), never short of either and at most a bracket's width past them. Empty:
// y < x. The span `clSpan` gives lowers the floor by the curve's largest drop out to the reach,
// which is often under the eye: every land pixel used to march from the eye to the ground
// through empty air (`clouds::band_span`).
fn clBand(o: vec3<f32>, d: vec3<f32>, s: vec2<f32>, y0: f32, y1: f32) -> vec2<f32> {
    let g0 = clRayY(o, d, s.x);
    let g1 = clRayY(o, d, s.y);
    var r = vec2(1.0, 0.0);
    if (g0 >= y0 || g1 >= y0) {
        if (g0 > y1 && g1 > y1) {
            // Above the band at both ends: in it only round the lowest point, if that is low
            // enough (the tangent at the bracket's start bounds the height from below).
            let m = clLowest(o, d, s.x, s.y);
            let floorAt = clRayY(o, d, m.x) + min(clRaySlope(o, d, m.x), 0.0) * (m.y - m.x);
            if (floorAt <= y1) {
                let mid = 0.5 * (m.x + m.y);
                if (clRayY(o, d, mid) <= y1) {
                    r = vec2(clCross(o, d, s.x, mid, y1).x, clCross(o, d, mid, s.y, y1).y);
                } else {
                    r = m;
                }
            }
        } else {
            // In from the start, or in from above (down through y1), or in from below (up
            // through y0); out symmetrically. Each a single crossing of [s.x, s.y].
            var a = s.x;
            if (g0 > y1) {
                a = clCross(o, d, s.x, s.y, y1).x;
            } else if (g0 < y0) {
                a = clCross(o, d, s.x, s.y, y0).x;
            }
            var b = s.y;
            if (g1 > y1) {
                b = clCross(o, d, s.x, s.y, y1).y;
            } else if (g1 < y0) {
                b = clCross(o, d, s.x, s.y, y0).y;
            }
            r = vec2(a, b);
        }
    }
    return r;
}

// How much of the cloud at drawn point `p` is drawn: the land's fade at the draw distance,
// and `clear-view`'s cone round the line from the eye to the focus (inside it, in front of
// the focus, the clouds thin out; elsewhere they stay).
fn clKeep(p: vec3<f32>) -> f32 {
    let reach = clReach();
    var keep = 1.0 - smoothstep(0.5 * reach, reach, rcGroundDistance(p, sk.eye.xyz));
    if (clView() == 1) {
        let rel = p - sk.eye.xyz;
        let z = dot(rel, cam.fwd.xyz);
        let focus = sk.c2.y;
        if (z > 0.0 && z < focus) {
            let r = length(rel - cam.fwd.xyz * z);
            let half = 0.5 * f32(rcSize().y) * sk.c2.x;
            let edge = select(half * sk.v.x, half * sk.right.w * z, skPerspective());
            let inCone = 1.0 - smoothstep(0.7 * edge, 1.3 * edge, r);
            keep *= 1.0 - inCone * (1.0 - smoothstep(0.85 * focus, focus, z));
        }
    }
    return keep;
}

// --- soft: a march -------------------------------------------------------------------------

fn clSoft(o: vec3<f32>, d: vec3<f32>, span: vec2<f32>, px: vec2<u32>) -> vec4<f32> {
    let len = span.y - span.x;
    let n = clamp(i32(ceil(len / max(clH() / 6.0, 4.0))), 1, CL_SOFT_STEPS);
    let dt = len / f32(n);
    // Each pixel's samples start at its own offset (interleaved gradient noise): no bands.
    let j = fract(52.9829189 * fract(0.06711056 * f32(px.x) + 0.00583715 * f32(px.y)));
    let L = u.sunK.xyz;
    var tr = 1.0;
    var col = vec3(0.0);
    // CLOUDS-COST: the same samples, taken only where the ray is in the slab (a voxel's margin):
    // a sample outside it has no density (`clSoftAt`: the column's cloud lies within the slab),
    // so the ones skipped drew nothing.
    let band = clBand(o, d, span, sk.c0.x - 1.0, sk.c0.y + 1.0);
    let i0 = max(i32(floor((band.x - span.x) / dt - j)), 0);
    var i1 = min(i32(ceil((band.y - span.x) / dt - j)) + 1, n);
    if (band.y < band.x) { i1 = 0; }
    for (var i = i0; i < i1; i++) {
        if (tr < 0.01) { break; }
        var p = o + d * (span.x + (f32(i) + j) * dt);
        let keep = clKeep(p);
        p.y += rcBendDrop(cam.bend, p);
        // Under or over the slab (where a ray dips out of it and back): no noise.
        if (p.y < sk.c0.x || p.y > sk.c0.y) { continue; }
        let f = clField(p.xz);
        if (f <= 0.002 || keep <= 0.0) { continue; }
        let dens = clSoftAt(p, f);
        if (dens <= 0.0) { continue; }
        let lo = clFloor(p.xz, f);
        let hi = clRoof(f);
        let lit = exp(-CL_SOFT_SIGMA * 0.6 * max(hi - p.y, 0.0) / max(L.y, 0.2));
        let up = clamp((p.y - lo) / max(hi - lo, 1.0), 0.0, 1.0);
        let a = 1.0 - exp(-CL_SOFT_SIGMA * dens * keep * dt);
        col += tr * a * clColour(lit, up, f);
        tr *= 1.0 - a;
    }
    return vec4(col, 1.0 - tr);
}

// --- blocky and decks: a DDA over cells --------------------------------------------------

// A cell's size: `sk.c0.z` voxels, stretched along x (and z on a torus) to a whole number a
// lap, so the cells meet themselves at the wrap.
fn clCellSize() -> vec3<f32> {
    let c = max(sk.c0.z, 1.0);
    var cs = vec3(c);
    cs.x = f32(W) / max(round(f32(W) / c), 1.0);
    if (WRAP_Z) { cs.z = f32(D) / max(round(f32(D) / c), 1.0); }
    return cs;
}

// Whether world cell `c` holds cloud (x: 1 or 0), and its column's field (y), read at the
// cell's middle. `blocky`: the cells inside the column's cloud. `decks`: two rows of cells,
// at three tenths and eight tenths of the slab; the upper one only where the field is over a
// half (big clouds reach it).
fn clCellAt(c: vec3<i32>, cs: vec3<f32>) -> vec2<f32> {
    let centre = (vec3<f32>(c) + 0.5) * cs;
    let f = clField(centre.xz);
    var lo = 0.0;
    if (f > 0.002 && clLook() != 3) { lo = clFloor(centre.xz, f); }
    return vec2(select(0.0, 1.0, clCellIn(c, cs, f, lo)), f);
}
// Whether cell `c` of a column of field `f` (its floor `lo`, `clFloor`; unused for decks) holds
// cloud: `clCellAt` with the column's field and floor already known.
fn clCellIn(c: vec3<i32>, cs: vec3<f32>, f: f32, lo: f32) -> bool {
    var occ = false;
    if (f > 0.002) {
        if (clLook() == 3) {
            let row0 = i32(floor((sk.c0.x + 0.3 * clH()) / cs.y));
            let row1 = i32(floor((sk.c0.x + 0.8 * clH()) / cs.y));
            occ = (c.y == row0 && f > 0.04) || (c.y == row1 && f > 0.5);
        } else {
            let y = (f32(c.y) + 0.5) * cs.y;
            occ = y >= lo && y <= clRoof(f);
        }
    }
    return occ;
}
// CLOUDS-COST: the rows of cells that can hold cloud, [x, y]: a blocky cell's middle lies in
// the slab (`clFloor` and `clRoof` stay within it), and both decks' rows lie in these too.
fn clCellRows(cs: vec3<f32>) -> vec2<i32> {
    return vec2(i32(floor(sk.c0.x / cs.y)), i32(floor(sk.c0.y / cs.y)));
}

// A cell face's colour (normal `n`): soft light, the sun on the face as deep as it reaches
// into the column, the sky's light from above.
fn clCellColour(n: vec3<f32>, c: vec3<i32>, cs: vec3<f32>, f: f32) -> vec3<f32> {
    let L = u.sunK.xyz;
    let top = (f32(c.y) + 1.0) * cs.y;
    var lit = 1.0;
    var up = 1.0;
    if (clLook() == 3) {
        let lower = c.y == i32(floor((sk.c0.x + 0.3 * clH()) / cs.y));
        lit = select(1.0, 0.45, lower && f > 0.5);
        up = select(1.0, 0.6, lower);
    } else {
        let lo = clFloor((vec2<f32>(c.xz) + 0.5) * cs.xz, f);
        let hi = clRoof(f);
        lit = exp(-CL_SOFT_SIGMA * 0.6 * max(hi - top, 0.0) / max(L.y, 0.2));
        up = clamp((top - lo) / max(hi - lo, 1.0), 0.0, 1.0);
    }
    let facing = clamp(dot(n, L), 0.0, 1.0);
    let skyward = 0.5 + 0.5 * n.y;
    return clColour(lit * (0.35 + 0.65 * facing), clamp(0.5 * up + 0.5 * skyward, 0.0, 1.0), f);
}

// CLOUDS-R2: the march steps through the WORLD's cells: x and z as drawn (the curve moves
// only heights), and the rows by the world height along the ray, `y + rcBendDrop` (taken as
// straight within each x, z cell). Round 1 stepped flat rows of the drawn picture and read
// the world's row at each one's middle, so under the curve a deck's underside drew as flat
// terraces in rings round the eye.
fn clWorldY(p: vec3<f32>) -> f32 { return p.y + rcBendDrop(cam.bend, p); }

// CLOUDS-COST: the rows the true world height passes over from row `ra` at `a` to row `rb` at
// `b`: straight, or down to its lowest and back up (it falls, then only rises).
fn clRowsCrossed(o: vec3<f32>, d: vec3<f32>, a: f32, b: f32, ra: i32, rb: i32, h: f32) -> i32 {
    var n = abs(rb - ra);
    if (clRaySlope(o, d, a) < 0.0 && clRaySlope(o, d, b) > 0.0) {
        let m = clLowest(o, d, a, b);
        let rm = i32(floor(clRayY(o, d, 0.5 * (m.x + m.y)) / h));
        n = max(ra - rm, 0) + max(rb - rm, 0);
    }
    return n;
}

fn clCells(o: vec3<f32>, d: vec3<f32>, span: vec2<f32>) -> vec4<f32> {
    let cs = clCellSize();
    let p0 = o + d * (span.x + 1e-3);
    var c = vec3<i32>(floor(p0 / cs));
    c.y = i32(floor(clWorldY(p0) / cs.y));
    let pos = d >= vec3(0.0);
    let st = select(vec3(-1), vec3(1), pos);
    let dd = select(d, select(vec3(-1e-9), vec3(1e-9), pos), abs(d) < vec3(1e-9));
    let inv = 1.0 / dd;
    let tDelta = abs(cs * inv);
    // Entered through the slab's floor or roof; from inside, lit as if facing the eye.
    var n = select(vec3(0.0, -sign(d.y), 0.0), -d, span.x <= 0.0);
    var t = span.x;
    // CLOUDS-COST: the walk is the one it always was, started where it reaches the rows that
    // can hold cloud (a voxel's margin) and stopped once past them. It starts at the x, z cell
    // it reaches them in, as it entered it (the face, and the cells it had walked so far
    // counted against the cap), and every cell it no longer walks was out of those rows, so
    // empty. A cell out of them is passed without reading the field; a column's field and
    // floor are read once, not again for each row the walk climbs in it.
    let rows = clCellRows(cs);
    let band = clBand(o, d, span, f32(rows.x) * cs.y - 1.0, f32(rows.y + 1) * cs.y + 1.0);
    var first = 0;
    if (band.y < band.x) {
        first = CL_CELL_STEPS;
    } else if (band.x > span.x) {
        let cb = vec2<i32>(floor((o.xz + d.xz * band.x) / cs.xz));
        let enter = ((vec2<f32>(cb) + select(vec2(1.0), vec2(0.0), pos.xz)) * cs.xz - o.xz) * inv.xz;
        let tJ = max(enter.x, enter.y);
        if (tJ > span.x) {
            let cy = i32(floor(clWorldY(o + d * (tJ + 1e-3)) / cs.y));
            first = abs(cb.x - c.x) + abs(cb.y - c.z) + clRowsCrossed(o, d, span.x, tJ, c.y, cy, cs.y);
            c = vec3(cb.x, cy, cb.y);
            t = tJ;
            n = select(vec3(0.0, 0.0, -f32(st.z)), vec3(-f32(st.x), 0.0, 0.0), enter.x >= enter.y);
        }
    }
    var tMax = ((vec3<f32>(c) + select(vec3(0.0), vec3(1.0), pos)) * cs - o) * inv;
    // CLOUDS-R2: the face the ray came into the cloud through. A run of filled cells is lit
    // by the face it was entered by: the faces between two filled cells are inside the cloud
    // and are not drawn (round 1 lit each cell by the face it was entered through, so the
    // inner faces' shade showed as dark lines along every cell edge, a tiled floor from above).
    var entry = n;
    var inside = false;
    var tr = 1.0;
    var col = vec3(0.0);
    var fxz = vec2<i32>(-2147483647, -2147483647);
    var fCol = 0.0;
    var loCol = 0.0;
    for (var i = first; i < CL_CELL_STEPS; i++) {
        if (t >= span.y || t > band.y || tr < 0.01) { break; }
        // This x, z cell's stretch of the ray, and the world height along it.
        let tXZ = min(tMax.x, tMax.z);
        let tSeg = max(min(tXZ, span.y), t + 1e-4);
        let ya = clWorldY(o + d * t);
        let slope = (clWorldY(o + d * tSeg) - ya) / (tSeg - t);
        var tY = 3.0e38;
        if (slope > 1e-6) {
            tY = t + max((f32(c.y + 1) * cs.y - ya) / slope, 0.0);
        } else if (slope < -1e-6) {
            tY = t + max((f32(c.y) * cs.y - ya) / slope, 0.0);
        }
        let tOut = min(min(tY, tXZ), span.y);
        let mid = o + d * (0.5 * (t + tOut));
        var filled = false;
        if (c.y >= rows.x && c.y <= rows.y) {
            if (any(c.xz != fxz)) {
                fxz = c.xz;
                let xz = (vec2<f32>(c.xz) + 0.5) * cs.xz;
                fCol = clField(xz);
                loCol = 0.0;
                if (fCol > 0.002 && clLook() != 3) { loCol = clFloor(xz, fCol); }
            }
            filled = clCellIn(c, cs, fCol, loCol);
        }
        if (filled) {
            if (!inside) { entry = n; }
            inside = true;
            let a = (1.0 - exp(-CL_CELL_SIGMA * max(tOut - t, 0.0))) * clKeep(mid);
            col += tr * a * clCellColour(entry, c, cs, fCol);
            tr *= 1.0 - a;
        } else {
            inside = false;
        }
        if (tY <= tXZ) {
            t = tY;
            let up = slope > 0.0;
            c.y += select(-1, 1, up);
            n = vec3(0.0, select(1.0, -1.0, up), 0.0);
        } else if (tMax.x <= tMax.z) {
            t = tMax.x;
            c.x += st.x;
            tMax.x += tDelta.x;
            n = vec3(-f32(st.x), 0.0, 0.0);
        } else {
            t = tMax.z;
            c.z += st.z;
            tMax.z += tDelta.z;
            n = vec3(0.0, 0.0, -f32(st.z));
        }
    }
    return vec4(col, 1.0 - tr);
}

// --- what the atmosphere pass calls ----------------------------------------------------------

// The volumes along ray o + t d up to `tSurface` (what it met; SKY_DEPTH none), premultiplied
// (colour, coverage). Nothing for `off`, the painted sky's look, or a clear sky.
fn clVolume(o: vec3<f32>, d: vec3<f32>, tFrom: f32, tSurface: f32, px: vec2<u32>) -> vec4<f32> {
    var r = vec4(0.0);
    let look = clLook();
    if (clView() != 2 && look > 0 && u.cloudK.x > 0.0) {
        let span = clSpan(o, d, tFrom, tSurface);
        if (span.y > span.x) {
            if (look == 1) {
                r = clSoft(o, d, span, px);
            } else {
                r = clCells(o, d, span);
            }
        }
    }
    return r;
}

// How much a cloud's shadow darkens drawn point `point` (drawn, so lifted by the curve's drop
// to the world's): the same field along the sun ray through the slab, times the shadow's
// strength, the day and the sun's height. Whatever the view (`off` keeps its shadows).
// CLOUDS-R2: cast from the smooth shapes (`sk.c2.z` 0, the default, whatever the look: soft
// edges that drift with the clouds) or from the look's cells (1). Each soft sample is the
// column's share of cloud at that height, so a cloud's core casts a full shadow and its edges
// fade over the field's own soft margin. A shadow takes the sun's share of the light (the
// weather's `sun_strength`, `dayL.y`: fading as the sun sets, and with the cover; round 1
// scaled it by the day sky's share and a steep ramp on the sun's height instead, which left
// almost nothing of it in an afternoon light); only while the day sky shows (no moon
// shadows). As the cover closes in the shadows ease out: the weather's light already dims an
// overcast day, and a shadow over all of it would only add gloom.
fn clShadowAt(point: vec3<f32>) -> f32 {
    var s = 0.0;
    let L = u.sunK.xyz;
    let cover = u.cloudK.x;
    let sunShare = clamp(u.dayL.y, 0.0, 1.0) * smoothstep(0.0, 0.3, u.dayA.w);
    let strength = sk.c1.z * sunShare * (1.0 - smoothstep(0.55, 0.97, cover));
    var pw = point;
    pw.y += rcBendDrop(cam.bend, point);
    if (strength > 0.0 && L.y > 0.02 && cover > 0.0 && clLook() > 0 && pw.y < sk.c0.x) {
        let h = clH();
        if (clLook() == 1 || sk.c2.z < 0.5) {
            var tau = 0.0;
            for (var k = 0; k < 4; k++) {
                let y = sk.c0.x + h * (f32(k) + 0.5) / 4.0;
                let xz = pw.xz + L.xz * ((y - pw.y) / L.y);
                let f = clField(xz);
                if (f > 0.002) {
                    let lo = clFloor(xz, f);
                    let hi = clRoof(f);
                    // The column's cloud at this height, its edges a quarter of its depth soft.
                    let inside = min(y - lo, hi - y);
                    tau += 1.2 * smoothstep(-0.25 * (hi - lo) - 2.0, 0.25 * (hi - lo) + 2.0, inside) * smoothstep(0.0, 0.3, f);
                }
            }
            s = 1.0 - exp(-tau);
        } else {
            let cs = clCellSize();
            let r0 = i32(floor(sk.c0.x / cs.y));
            let r1 = i32(floor((sk.c0.y - 1e-3) / cs.y));
            var tr = 1.0;
            for (var r = r0; r <= min(r1, r0 + 23); r++) {
                let y = (f32(r) + 0.5) * cs.y;
                let xz = pw.xz + L.xz * ((y - pw.y) / L.y);
                let c = vec3<i32>(floor(vec3(xz.x, y, xz.y) / cs));
                if (clCellAt(c, cs).x > 0.0) { tr *= exp(-CL_CELL_SIGMA * cs.y / L.y); }
            }
            s = 1.0 - tr;
        }
    }
    return s * strength;
}

// The far deck: past the reach the field goes on, unresolved, as a layer at the slab's middle
// height. A ray that would meet it beyond the reach (low in the sky) takes its mean colour, by
// how much of the sky the cover fills; nothing when the eye is above it. CLOUDS-R2: flat land
// ends only: under the curve the slab sinks to the horizon within the reach.
fn clFar(d: vec3<f32>) -> vec4<f32> {
    var r = vec4(0.0);
    let cover = u.cloudK.x;
    let rise = 0.5 * (sk.c0.x + sk.c0.y) - sk.eye.y;
    let reach = clReach();
    if (sk.c1.w > 0.5 && clView() != 2 && clLook() > 0 && cover > 0.0 && rise > 0.0
        && WRAP_Z && reach > 0.0 && cam.bend.z <= 0.0) {
        let tanE = d.y / max(length(d.xz), 1e-4);
        let at = rise / reach;
        let a = smoothstep(0.1, 0.9, cover) * (1.0 - smoothstep(0.7 * at, 1.15 * at, tanE));
        r = vec4(clColour(0.55, 0.5, 0.7), a);
    }
    return r;
}

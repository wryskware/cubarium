// RC-WATER (2026-10-20): today's lit water in the render core. Appended after `rcore.wgsl`.
//
// Today's rules (`voxel.wgsl`: `waterAtLit`, `litWaterFinish`), traced along the core's
// rays instead of the slab walk's rows:
// - The water is a volume: each wet open cell holds a box from its floor up to its fill
//   level, the fill in drawn rows (`fillPxQ`: S a voxel, as today). A ray enters water
//   through a box's top (the surface) or through its side above whatever stands beside it,
//   which is today's front-face rule (the body rows down to the nearer cell's skin) on
//   every side.
// - Depth: each cell's piece of the ray absorbs by Beer-Lambert (sigma = absorb x -ln(deep
//   colour)) and scatters in the palette's surface colour at the surface to its deep colour
//   at depth, the depth as the view ray's path to it; the in-scatter is lit by the ladder at
//   the entry as a ratio to open sunlit sky.
// - The surface (the ray's first water came in through a top): an animated, quantised normal
//   (`rippleNormal`: lines along x, tilted along z, carried by the flow, `flowAt`), Fresnel
//   with a reflection traced through the core's bricks (`rcReflect`: the cap, the 5-texel
//   glyph rule, faces shaded without edge treatments), then rain rings, foam and glints.
// - The lake's cut face at the world's edge in z, and falling water, take the flat tier's
//   rule (palette colours and opacities, off the ladder); falls get their streaks.
// - Pore water darkening wet ground is the solid face's own (`blockBody`).
// Thin water: `rcThin` is the one place the water-fade branch's film rule drops in.
// The functions are here (no bindings: the life passes compose them with `rcore.wgsl`). The
// water layer that draws them (WATER-RASTER, `mesh_core/water.rs`): the water's surfaces
// built on the GPU and rastered (`mesh_water.wgsl`), then each pixel's entries walked from
// where the raster met them (`rcore_water_pass.wgsl`, with its bindings).

const BIT_WATER = 8u;

// The brick bits the last probe's walk passed (`rcFirst` ORs them in): no water bit, no
// water in front of what it met. Every bit when the bricks are not used.
var<private> RC_SEEN: u32;
var<private> WATER_ON: bool;
// Where the last mirror (`rcReflect`) ran out (xyz), and whether it met the sky there (w 1):
// the water layer puts the sky passes' sky in for the placeholder there.
var<private> RC_MIRROR_END: vec4<f32>;
// WATER-FAR: work tallies the water passes' counters read (`rcore_water_pass.wgsl`'s
// `mwCount`): the walk's cell steps, the terms' sun queries, the mirror rays the hardware
// traced and those of them that fell back to the march (`rcore_water_rtx.wgsl`).
var<private> RC_WSTEPS: u32;
var<private> RC_WSUNS: u32;
var<private> RC_TLAS: u32;
var<private> RC_TLAS_MARCH: u32;

fn rcWaterSetup() {
    WATER_ON = cam.opts2.x != 0u;
}

// The same film as the fixed view (`world.wgsl`): depth is the surface cell's `v.g`
// byte, decoded by `freeOfQ` as (q/255)^2, never the rounded raster fill or ray length.
// x: surface/body weight; y: wet-ground multiplier. Terrain, today's traced water and
// screen water all use this hook. Falling cells and water over water keep full water.
fn rcThin(w: vec3<i32>) -> vec2<f32> {
    if (!WATER_ON) { return vec2(1.0); }
    return vec2(filmSurface(w.x, w.y, w.z, freeQ(w.x, w.y, w.z)),
                filmDarken(w.x, w.y - 1, w.z));
}

// The fill of an open cell as a height over its floor, voxels (0: dry).
fn rcFill(v: vec4<u32>) -> f32 {
    if (solidV(v) || v.g == 0u) { return 0.0; }
    return f32(fillPxQ(i32(v.g))) / f32(S);
}

// The ray's span in the shown slab (y under the slicer's cut, z inside the world) from
// `tStart`, or an empty one; z: the axis it entered across.
fn rcSpan(o: vec3<f32>, d: vec3<f32>, tStart: f32, reach: f32) -> vec3<f32> {
    var t0 = tStart;
    var t1 = reach;
    var axis = 1.0;
    if (abs(d.y) < 1e-7) {
        if (o.y < 0.0 || o.y > f32(TOP)) { return vec3(1.0, 0.0, 0.0); }
    } else {
        let a = (0.0 - o.y) / d.y;
        let b = (f32(TOP) - o.y) / d.y;
        if (min(a, b) > t0) { t0 = min(a, b); axis = 1.0; }
        t1 = min(t1, max(a, b));
    }
    if (!WRAP_Z) {
        if (abs(d.z) < 1e-7) {
            if (o.z < 0.0 || o.z > f32(D)) { return vec3(1.0, 0.0, 0.0); }
        } else {
            let a = (0.0 - o.z) / d.z;
            let b = (f32(D) - o.z) / d.z;
            if (min(a, b) > t0) { t0 = min(a, b); axis = 2.0; }
            t1 = min(t1, max(a, b));
        }
    }
    return vec3(t0, t1, axis);
}

// What a ray's walk through the water gathered.
struct RcWalk {
    t: f32,              // where it first met water, along it; -1 for none
    ec: vec3<i32>,       // that water's cell
    en: vec3<i32>,       // and the normal it came in through
    mode: u32,
    n: vec3<f32>,        // RC-STREAM B: the smooth field's normal at the entry
    fallA: f32,          // RC-STREAM C: the falling water's opacity along the ray
    trans: vec3<f32>,    // what is left of the light behind
    scatter: vec3<f32>,  // in-scatter, unlit and unhazed, weighted by transmission
    hazeW: f32,          // the haze share of that in-scatter
}

// Entry modes.
const WM_LIT = 0u;
const WM_FLAT = 1u;      // the lake's cut face at the world's edge
const WM_FALLING = 2u;   // falling water (flat, with streaks)
const WM_SMOOTH = 3u;    // RC-STREAM B: falling water entered through its smooth field

// RC-STREAM (2026-10-20): the falling-water look (`StreamLook`; `cam.opts2.z`): 0 RC-WATER's
// flat rule (a box per cell up to its fill, its own opacity, bright top and skin line). The
// study candidates draw falling water in free fall (under more water, or over dry air) over
// its cell's whole height (a fall's thin fills, a quarter voxel each, stack into a column as
// today's fixed view shows them; the free camera saw the gaps between), and leave the skin
// line off water on the ground:
const SL_FLAT = 0u;
const SL_NO_EDGES = 1u;  // A: one opacity per run of falling cells along the ray
const SL_SMOOTH = 2u;    // B: the smooth field (`rcStreamField`), opacity by path length
const SL_SHEET = 3u;     // C: opacity and tint from the thickness through falling water

fn rcStreamLook() -> u32 { return cam.opts2.z; }

fn rcWetOpen(v: vec4<u32>) -> bool { return !solidV(v) && v.g != 0u; }

// Whether open wet cell (x, y, z) holds falling water (`below` the cell under it).
fn rcFallsV(v: vec4<u32>, below: vec4<u32>, y: i32) -> bool {
    return rcWetOpen(v) && y > 0 && !solidV(below) && fillPxQ(i32(below.g)) < S;
}

fn rcFallsCell(x: i32, y: i32, z: i32) -> bool {
    if (y < 1 || y >= TOP || offZ(z)) { return false; }
    return rcFallsV(terrainAt(x, y, z), terrainAt(x, y - 1, z), y);
}

// B's field: trilinear over cell centres, its surface at ISO. A falling cell's value is 0.8
// at a quarter fill to 0.875 at a full one (by the fill's square root): a lone column a
// ribbon 1.1 to 1.2 voxels wide, and falling cells a step apart diagonally joined (the edge
// between them over ISO); other free water ISO (a fall joins the pool it runs into, and no
// surface forms round the pool or the stream alone); else 0.
const STREAM_ISO = 0.35;
fn rcStreamCellValue(v: vec4<u32>, below: vec4<u32>, y: i32) -> f32 {
    if (!rcWetOpen(v) || y < 0 || y >= TOP) { return 0.0; }
    if (rcFallsV(v, below, y)) { return 0.725 + 0.15 * sqrt(f32(fillPxQ(i32(v.g))) / f32(S)); }
    return STREAM_ISO;
}

// Whether a face neighbour of cell c holds falling water (the field's surface reaches a
// little past their faces).
fn rcNearFalls(c: vec3<i32>) -> bool {
    return rcFallsCell(c.x + 1, c.y, c.z) || rcFallsCell(c.x - 1, c.y, c.z)
        || rcFallsCell(c.x, c.y, c.z + 1) || rcFallsCell(c.x, c.y, c.z - 1)
        || rcFallsCell(c.x, c.y + 1, c.z) || rcFallsCell(c.x, c.y - 1, c.z);
}

// The values of cells (x, y, z) and (x, y + 1, z), from three loads.
fn rcStreamPair(x: i32, y: i32, z: i32) -> vec2<f32> {
    if (offZ(z) || y + 1 < 0 || y >= TOP) { return vec2(0.0); }
    let a = terrainAt(x, clamp(y - 1, 0, TOP - 1), z);
    let b = terrainAt(x, clamp(y, 0, TOP - 1), z);
    let c = terrainAt(x, clamp(y + 1, 0, TOP - 1), z);
    return vec2(rcStreamCellValue(b, a, y), rcStreamCellValue(c, b, y + 1));
}

// The field trilinear over cell centres at p: gradient (xyz) and value (w).
fn rcStreamField(p: vec3<f32>) -> vec4<f32> {
    let q = p - 0.5;
    let k = vec3<i32>(floor(q));
    let f = q - floor(q);
    let p00 = rcStreamPair(k.x, k.y, k.z);
    let p10 = rcStreamPair(k.x + 1, k.y, k.z);
    let p01 = rcStreamPair(k.x, k.y, k.z + 1);
    let p11 = rcStreamPair(k.x + 1, k.y, k.z + 1);
    // Along x at each (y, z) corner pair.
    let x0 = mix(vec2(p00.x, p01.x), vec2(p10.x, p11.x), f.x);   // y = k: z0, z1
    let x1 = mix(vec2(p00.y, p01.y), vec2(p10.y, p11.y), f.x);   // y = k + 1
    let yz = mix(x0, x1, f.y);                                    // z0, z1
    let val = mix(yz.x, yz.y, f.z);
    let dx0 = vec2(p10.x - p00.x, p11.x - p01.x);
    let dx1 = vec2(p10.y - p00.y, p11.y - p01.y);
    let dxz = mix(dx0, dx1, f.y);
    let gx = mix(dxz.x, dxz.y, f.z);
    let dy = x1 - x0;
    let gy = mix(dy.x, dy.y, f.z);
    let gz = yz.y - yz.x;
    return vec4(gx, gy, gz, val);
}

// The walk: the water's absorption and in-scatter along the ray from `tFrom` to `tEnd` (or the
// first terrain cell, whichever is nearer), and its entry. One `return` (CORE-3070: see
// rcProbeFrom).
fn rcWaterWalk(o: vec3<f32>, d: vec3<f32>, tFrom: f32, tEnd: f32) -> RcWalk {
    var res: RcWalk;
    res.t = -1.0;
    if (WATER_ON && (RC_SEEN & BIT_WATER) != 0u) {
        let span = rcSpan(o, d, tFrom, min(tEnd, cam.originY.w));
        if (!(span.x >= span.y)) {
            let t1 = span.y;
            let st = vec3<i32>(select(-1, 1, d.x >= 0.0), select(-1, 1, d.y >= 0.0), select(-1, 1, d.z >= 0.0));
            let rcp = rcRcp(d);
            var cur: Cursor;
            cur.c = vec3<i32>(floor(o + d * (span.x + 1e-4)));
            cur.c.y = clamp(cur.c.y, 0, TOP - 1);
            if (!WRAP_Z) { cur.c.z = clamp(cur.c.z, 0, D - 1); }
            cur.t = span.x;
            cur.axis = i32(span.z);
            var tMax = rcBounds(o, d, rcp, st, cur.c);
            let tDelta = abs(rcp);
            var known = vec3(-1);

            let sigma = waterSigma();
            let alpha = clamp(u.knobs.y, 0.0, 1.0);
            let skinAlpha = min(alpha * u.waterK.x, 0.95);
            var trans = vec3(1.0);
            var scatter = vec3(0.0);
            var hazeW = 0.0;
            var ec = vec3(0);        // the entry's cell
            var en = vec3(0);        // and the normal it came in through
            var mode = WM_LIT;
            var surf = 0.0;          // the height of the entered water's surface
            let look = rcStreamLook();
            var smoothN = vec3(0.0, 1.0, 0.0);
            var fallT = 1.0;         // the falling water's transmission (C's streak weight)
            var thick = 0.0;         // C: the water thickness passed so far
            var runEnd = -1.0;       // A: where the last falling cell's piece ended
            var prevF = 0.0;         // B: the field at the last sample, and where
            var prevT = -1.0;
            let tauSkin = -log(max(1.0 - skinAlpha, 1e-3));
            for (var i = 0; i < MAX_STEPS; i++) {
                let c = cur.c;
                if (cur.t > t1 || c.y < 0 || c.y >= TOP || offZ(c.z)) { break; }
                RC_WSTEPS += 1u;
                if (SKIP) {
                    // Bricks with neither water nor terrain are skipped (terrain ends the walk).
                    let b1 = rcB1(c);
                    if (any(b1 != known)) {
                        if ((textureLoad(brick2, rcB2(c), 0).r & (BIT_WATER | BIT_SOLID)) == 0u) {
                            cur = rcSkip(o, d, rcp, st, c, 16);
                            tMax = rcBounds(o, d, rcp, st, cur.c);
                            continue;
                        }
                        if ((textureLoad(brick1, b1, 0).r & (BIT_WATER | BIT_SOLID)) == 0u) {
                            cur = rcSkip(o, d, rcp, st, c, 4);
                            tMax = rcBounds(o, d, rcp, st, cur.c);
                            continue;
                        }
                        known = b1;
                    }
                }
                let tOut = min(min(tMax.x, min(tMax.y, tMax.z)), t1);
                let v = terrainAt(c.x, c.y, c.z);
                // Terrain ends the walk: what lies behind it is hidden (WATER-RASTER walks from the
                // raster's entry to as far as the sample's own terrain).
                if (solidV(v)) { break; }
                let h = rcFill(v);
                var fall = false;        // falling water, drawn by the candidate's rule
                var free = false;        // and in free fall (A, C): its whole cell
                if (look != SL_FLAT && h > 0.0) {
                    fall = fallingAt(c.x, c.y, c.z);
                    free = fall && (rcWetOpen(terrainAt(c.x, c.y + 1, c.z)) || freeQ(c.x, c.y - 1, c.z) == 0);
                }
                // B: the field above a pool cell's water that a fall runs into.
                var fieldTo = cur.t;
                if (look == SL_SMOOTH && h > 0.0 && !fall && h < 1.0
                    && rcFallsCell(c.x, c.y + 1, c.z)) {
                    fieldTo = tOut;
                    if (abs(d.y) > 1e-7) {
                        let ty = (f32(c.y) + h - o.y) / d.y;
                        if (d.y < 0.0) { fieldTo = min(tOut, ty); } else { fieldTo = cur.t; }
                    }
                }
                if (look == SL_SMOOTH && h == 0.0 && !solidV(v) && rcNearFalls(c)) { fieldTo = tOut; }
                if (look == SL_SMOOTH && (fall || fieldTo > cur.t)) {
                    // B: march the smooth field over the cell's piece, at most 1/4 voxel a sample; the
                    // body in the falls' colours by C's thickness ramp, a voxel of path taking
                    // the flat rule's skin opacity.
                    let a = cur.t;
                    let b = select(fieldTo, tOut, fall);
                    let n = clamp(i32(ceil((b - a) * 4.0)), 1, 8);
                    let ds = (b - a) / f32(n);
                    let hz = rcHaze(f32(c.z) + 0.5);
                    let Ts = exp(-tauSkin * ds);
                    for (var j = 0; j < n; j++) {
                        let tm = a + (f32(j) + 0.5) * ds;
                        let fv = rcStreamField(o + d * tm);
                        if (fv.w > STREAM_ISO) {
                            if (res.t < 0.0) {
                                // The entry: between the last sample outside and this one.
                                var te = tm - 0.5 * ds;
                                if (prevT >= tm - 1.01 * ds && prevF <= STREAM_ISO) {
                                    te = mix(prevT, tm, clamp((STREAM_ISO - prevF) / max(fv.w - prevF, 1e-4), 0.0, 1.0));
                                }
                                res.t = te;
                                ec = c;
                                // The normal by central differences half a voxel out (smoother than
                                // the trilinear's own gradient, which steps at the cell centres).
                                let pe = o + d * te;
                                var g = vec3(0.0);
                                for (var k = 0; k < 3; k++) {
                                    let e = vec3(f32(k == 0), f32(k == 1), f32(k == 2)) * 0.5;
                                    g[k] = rcStreamField(pe + e).w - rcStreamField(pe - e).w;
                                }
                                smoothN = select(vec3(0.0, 1.0, 0.0), -normalize(g), dot(g, g) > 1e-8);
                                let an = abs(smoothN);
                                if (an.x >= an.y && an.x >= an.z) { en = vec3(i32(sign(smoothN.x)), 0, 0); }
                                else if (an.y >= an.z) { en = vec3(0, i32(sign(smoothN.y)), 0); }
                                else { en = vec3(0, 0, i32(sign(smoothN.z))); }
                                mode = WM_SMOOTH;
                            }
                            RC_DEPTH = tm * dot(d, cam.fwd.xyz);
                            let cb = mix(u.waterSurfaceC.rgb, u.waterDeepC.rgb, 1.0 - exp(-u.waterL.x * (thick + 0.5 * ds)));
                            thick += ds;
                            scatter += trans * (1.0 - Ts) * (1.0 - hz) * cb;
                            hazeW += dot(trans * (1.0 - Ts), vec3(hz / 3.0));
                            trans *= Ts;
                        }
                        prevF = fv.w;
                        prevT = tm;
                    }
                    if (max(trans.x, max(trans.y, trans.z)) < 1.0 / 1024.0) { break; }
                }
                if (fall && look != SL_SMOOTH) {
                    // A, C: the falling cell's piece under its water line, or its whole piece in a falls.
                    var a = cur.t;
                    var b = tOut;
                    if (!free) {
                        let top = f32(c.y) + h;
                        if (abs(d.y) > 1e-7) {
                            let ty = (top - o.y) / d.y;
                            if (d.y < 0.0) { a = max(a, ty); } else { b = min(b, ty); }
                        } else if (o.y > top) {
                            b = a;
                        }
                    }
                    if (b > a) {
                        RC_DEPTH = 0.5 * (a + b) * dot(d, cam.fwd.xyz);
                        let hz = rcHaze(f32(c.z) + 0.5);
                        if (res.t < 0.0) {
                            res.t = a;
                            ec = c;
                            en = rcNormal(cur.axis, st);
                            mode = WM_FALLING;
                        }
                        // The falls' colour and opacity are the flat rule's skin: the surface colour at
                        // the skin opacity (today's falls draw their top and skin rows).
                        var ca = 0.0;
                        var cc = u.waterSurfaceC.rgb;
                        if (look == SL_NO_EDGES) {
                            if (abs(a - runEnd) > 1e-4) { ca = skinAlpha; }
                        } else {
                            // C: the drawn fill as the spray's density (the square root: a quarter
                            // fill half a full one's), tinted from the surface colour where thin to
                            // the deep colour by the thickness passed (the lit water's depth ramp).
                            let dens = sqrt(h);
                            ca = 1.0 - exp(-tauSkin * (b - a) * dens);
                            cc = mix(u.waterSurfaceC.rgb, u.waterDeepC.rgb, 1.0 - exp(-u.waterL.x * (thick + 0.5 * (b - a) * dens)));
                            thick += (b - a) * dens;
                        }
                        runEnd = b;
                        scatter += trans * ca * (1.0 - hz) * cc;
                        hazeW += dot(trans, vec3(ca * hz / 3.0));
                        trans *= 1.0 - ca;
                        fallT *= 1.0 - ca;
                        if (max(trans.x, max(trans.y, trans.z)) < 1.0 / 1024.0) { break; }
                    }
                }
                if (h > 0.0 && !fall) {
                    // The piece of the ray in this cell under its water line.
                    let top = f32(c.y) + h;
                    var a = cur.t;
                    var b = tOut;
                    if (abs(d.y) > 1e-7) {
                        let ty = (top - o.y) / d.y;
                        if (d.y < 0.0) { a = max(a, ty); } else { b = min(b, ty); }
                    } else if (o.y > top) {
                        b = a;
                    }
                    if (b > a) {
                        let film = rcThin(c).x;
                        RC_DEPTH = 0.5 * (a + b) * dot(d, cam.fwd.xyz);
                        let hz = rcHaze(f32(c.z) + 0.5);
                        var first = false;
                        if (res.t < 0.0) {
                            first = true;
                            res.t = a;
                            ec = c;
                            en = select(rcNormal(cur.axis, st), vec3(0, 1, 0), a > cur.t + 1e-5);
                            let falling = fallingAt(c.x, c.y, c.z);
                            let edge = !WRAP_Z && ((en.z < 0 && c.z == 0) || (en.z > 0 && c.z == D - 1));
                            mode = select(select(WM_LIT, WM_FLAT, edge), WM_FALLING, falling);
                            // The surface over the entry: its own top, or up the column a side
                            // belongs to.
                            var ys = c.y;
                            for (var k = 0; k < 8 && en.y <= 0; k++) {
                                if (solidAt(c.x, ys + 1, c.z) || freeQ(c.x, ys + 1, c.z) == 0) { break; }
                                ys++;
                            }
                            surf = f32(ys) + f32(fillPxAt(c.x, ys, c.z)) / f32(S);
                        }
                        // The skin line: a side's top texel row under an open surface.
                        // The candidates leave it off shallow running water (water on the ground).
                        let skin = first && en.y == 0 && waterOpenUp(c.x, c.y, c.z)
                            && o.y + d.y * a >= top - 1.0 / f32(S)
                            && (look == SL_FLAT || !solidAt(c.x, c.y - 1, c.z));
                        if (mode != WM_LIT) {
                            var ca: f32;
                            var cc: vec3<f32>;
                            if (first && en.y > 0) {
                                ca = skinAlpha * u.waterK.y;
                                cc = u.waterSurfaceC.rgb;
                            } else if (skin) {
                                ca = skinAlpha;
                                cc = u.waterSurfaceC.rgb;
                            } else {
                                ca = alpha;
                                cc = u.waterDeepC.rgb;
                            }
                            ca *= film;
                            scatter += trans * ca * (1.0 - hz) * cc;
                            hazeW += dot(trans, vec3(ca * hz / 3.0));
                            trans *= 1.0 - ca;
                        } else {
                            if (skin) {
                                let sa = skinAlpha * film;
                                scatter += trans * sa * (1.0 - hz) * u.waterSurfaceC.rgb;
                                hazeW += dot(trans, vec3(sa * hz / 3.0));
                                trans *= 1.0 - sa;
                            }
                            let T = mix(vec3(1.0), exp(-sigma * (b - a)), film);
                            let depth = max(surf - (o.y + d.y * 0.5 * (a + b)), 0.0) / max(abs(d.y), 1e-3);
                            let cin = mix(u.waterSurfaceC.rgb, u.waterDeepC.rgb, 1.0 - exp(-u.waterL.x * depth));
                            scatter += trans * (1.0 - T) * (1.0 - hz) * cin;
                            hazeW += dot(trans * (1.0 - T), vec3(hz / 3.0));
                            trans *= T;
                        }
                        if (max(trans.x, max(trans.y, trans.z)) < 1.0 / 1024.0) { break; }
                    }
                }
                if (tMax.x < tMax.y && tMax.x < tMax.z) {
                    cur.axis = 0; cur.t = tMax.x; cur.c.x += st.x; tMax.x += tDelta.x;
                } else if (tMax.y < tMax.z) {
                    cur.axis = 1; cur.t = tMax.y; cur.c.y += st.y; tMax.y += tDelta.y;
                } else {
                    cur.axis = 2; cur.t = tMax.z; cur.c.z += st.z; tMax.z += tDelta.z;
                }
            }
            res.ec = ec;
            res.en = en;
            res.mode = mode;
            res.n = smoothN;
            res.fallA = 1.0 - fallT;
            res.trans = trans;
            res.scatter = scatter;
            res.hazeW = hazeW;
        }
    }
    return res;
}

// The entry's surface terms (`litWaterFinish`'s light, mirror and details), which depend on
// where the ray came in alone: the in-scatter's light, the mirror's share and what it
// mirrors, and the rings', foam's and glint's weights. Taken at the centre of the face
// texel the ray came in through (as today, where a pixel is a texel; the core's texel
// rule), or at the entry point itself with the smooth switch.
struct RcTerms {
    ratio: vec3<f32>,    // the ladder's light at the entry over open sunlit sky
    refl: vec3<f32>,     // what the surface mirrors
    f: f32,              // the mirror's share (0 off a surface)
    ring: f32,
    foam: f32,
    glint: f32,
    hz: f32,             // the surface's haze
    streak: f32,         // falling water: 1 on a streak
    // Where the mirror starts and its normal (`rcMirrorRay`: any ray's reflection off the
    // entry), whether its rays keep today's floor of 0.05 up, and the surface's view depth.
    mo: vec3<f32>,
    mn: vec3<f32>,
    mclamp: f32,
    mdepth: f32,
    film: f32,           // a lit top's film (`rcThin`; 0 elsewhere): the mirror's share's factor
}

// The mirror's share for view ray `d` off a lit top whose other terms are `tr` (Schlick's
// Fresnel off its normal, as `rcWaterTerms`): what a ray of its own takes, the rest of the
// texel's terms shared.
fn rcWaterFresnel(tr: RcTerms, d: vec3<f32>) -> f32 {
    if (!REFLECTIONS || tr.film <= 0.0) { return 0.0; }
    let cosi = clamp(-dot(d, tr.mn), 0.0, 1.0);
    return tr.film * clamp(u.waterL.y * (0.02 + 0.98 * pow(1.0 - cosi, 5.0)), 0.0, 1.0);
}

// The texel key of a walk's entry (`rcKey`'s packing): what its terms depend on.
fn rcWaterKey(o: vec3<f32>, d: vec3<f32>, w: RcWalk) -> vec2<u32> {
    let f = rcFrame(w.ec, w.en, o + d * w.t);
    let cell = u32(wrapX(w.ec.x)) | (u32(w.ec.y) << 12u) | (u32(wrapZ(w.ec.z)) << 21u);
    return vec2(cell, u32(f.k) | (u32(f.du) << 3u) | (u32(f.dv) << 7u));
}

// The mirror's image is left out (`refl` 0): its callers trace the mirror from `mo`, `mn`
// (`mwMirror`, `mwHitOf`). WATER-RQ: no `mirror` switch (every caller left it off since
// WATER-RASTER), so no module carries the dead mirror's walk and shade, copied into each
// call: on the RTX 3070 they made a cold water-shade compile minutes long.
fn rcWaterTerms(o: vec3<f32>, d: vec3<f32>, w: RcWalk) -> RcTerms {
    var tr: RcTerms;
    tr.ratio = vec3(u.dayL.x);
    tr.refl = vec3(0.0);
    tr.f = 0.0;
    tr.ring = 0.0;
    tr.foam = 0.0;
    tr.glint = 0.0;
    tr.streak = 0.0;
    let ec = w.ec;
    let en = w.en;
    let pe = o + d * w.t;
    var p = pe;
    if (cam.opts2.y == 0u) {
        let fr = rcFrame(ec, en, pe);
        p = select(fr.pc, vec3(fr.pc.x, pe.y, fr.pc.z), en.y > 0);
    }
    RC_DEPTH = w.t * dot(d, cam.fwd.xyz);
    tr.hz = rcHaze(f32(ec.z) + 0.5);
    // WATER-RQ: the entry's sun query from one call, the smooth entry's (at the entry, its
    // field's normal) and the lit one's (at `p`, from its open cell): a module copies a call's
    // whole sun, a ray query on the hardware, into every place it is called from.
    let sunOn = u.sunK.y > 0.0;
    var sunP = pe;
    var sunCell = ec;
    var wantSun = false;
    if (w.mode == WM_SMOOTH) {
        wantSun = sunOn && dot(w.n, u.sunK.xyz) > 0.0;
    } else if (w.mode == WM_LIT) {
        sunP = p;
        sunCell = rcLitOpen(w);
        wantSun = sunOn && dot(vec3<f32>(en), u.sunK.xyz) > 0.0;
    }
    var sun = 0.0;
    if (wantSun) {
        // SUN-MAP-READ: the smooth entry's field normal, the lit one's face.
        RC_SUN_N = select(vec3<f32>(en), w.n, w.mode == WM_SMOOTH);
        sun = rcSun(sunP, sunCell);
        RC_WSUNS += 1u;
    }
    // WATER-FAR-3: one exit (no early return): on the RTX 5080 the terms this returned from an
    // early return inside the mode's branch lost fields (a falling entry's ratio read 0 where
    // the same call made again read the day's level) in a frame-to-frame varying set of pixels.
    if (w.mode == WM_SMOOTH) {
        tr = rcStreamTerms(o, d, w, tr, sun);
    } else if (w.mode != WM_LIT) {
        tr.hz = rcHaze(f32(ec.z));
        if (w.mode == WM_FALLING) {
            // A fall's streaks: the surface colour, a third of the face's texel columns,
            // moving down.
            var across = select(pe.x, pe.z, en.x != 0);
            if (WRAP_Z && en.x != 0) { across = pe.z - f32(D) * floor(pe.z / f32(D)); }
            let col = i32(floor(across * f32(S)));
            let row = i32(floor(-pe.y * f32(S)));
            tr.streak = select(0.0, 1.0, fallStreak(col, row, u.clock.y));
            // C: the streaks as thick as the sheet.
            if (rcStreamLook() == SL_SHEET) { tr.streak *= min(w.fallA, 0.999); }
        }
    } else {
        tr = rcLitTerms(o, d, w, tr, p, sun);
    }
    return tr;
}

// A lit entry's open cell: the one its light is taken at.
fn rcLitOpen(w: RcWalk) -> vec3<i32> {
    let v = terrainAt(w.ec.x, w.ec.y, w.ec.z);
    let up = vec3(0, 1, 0);
    return select(w.ec + w.en, select(w.ec + up, w.ec, fillPxQ(i32(v.g)) < S), w.en.y > 0);
}

// `rcWaterTerms`' lit entry: the ladder's light at it, and on a lit top its film, mirror,
// rings, foam and glints. `sun`: its sun query's (`rcWaterTerms`).
fn rcLitTerms(o: vec3<f32>, d: vec3<f32>, w: RcWalk, base: RcTerms, p: vec3<f32>, sun: f32) -> RcTerms {
    var tr = base;
    let ec = w.ec;
    let en = w.en;
    let top = en.y > 0;
    let v = terrainAt(ec.x, ec.y, ec.z);
    let fill = fillPxQ(i32(v.g));
    let open = rcLitOpen(w);
    let canopy = select(canopyAt(open.x, open.z, ec.y), canopyAt(ec.x, ec.z, ec.y), top);
    let nf = vec3<f32>(en);
    let sunOn = select(0.0, 1.0, u.sunK.y > 0.0);
    let glow = glowAt(p + nf * 0.5);
    let sky = rcSky(open);   // WATER-RQ: once (it is the rings' test too)
    let here = ladderLight(sky * canopy, sun, glow);
    tr.ratio = here / max(ladderRef(sunOn), vec3(1e-4));
    var film = 0.0;
    if (top) { film = rcThin(ec).x; }
    if (film > 0.0) {
        tr.film = film;
        let fl = flowAt(ec);
        var glint = 0.0;
        var n = rippleNormal(p.xz, fl.xy, &glint);
        if (rcStreamLook() == SL_SMOOTH && solidAt(ec.x, ec.y - 1, ec.z)) {
            // B: shallow running water's surface tilted by its fill height blended over the
            // neighbouring columns (the slope of a step down the stream).
            let own = f32(ec.y) + f32(fill) / f32(S);
            let g = vec2(rcColumnSurface(ec.x + 1, ec.y, ec.z, own) - rcColumnSurface(ec.x - 1, ec.y, ec.z, own),
                         rcColumnSurface(ec.x, ec.y, ec.z + 1, own) - rcColumnSurface(ec.x, ec.y, ec.z - 1, own)) * 0.5;
            n = normalize(n + vec3(-g.x, 0.0, -g.y));
        }
        let cosi = clamp(-dot(d, n), 0.0, 1.0);
        if (REFLECTIONS) {
            tr.f = film * clamp(u.waterL.y * (0.02 + 0.98 * pow(1.0 - cosi, 5.0)), 0.0, 1.0);
            tr.mo = p;
            tr.mn = n;
            tr.mclamp = 1.0;
            tr.mdepth = w.t * dot(d, cam.fwd.xyz);
        }
        if (u.waterM.z > 0.0 && u.rainK.w > 0.0 && sky > 0.0) {
            let ring = max(rcRainRing(p.xz, 0), rcRainRing(p.xz, 1));
            tr.ring = film * clamp(u.waterM.z * ring, 0.0, 1.0);
        }
        if (u.waterM.x > 0.0) {
            tr.foam = film * clamp(u.waterM.x * foamAt(ec, p, fill), 0.0, 1.0);
        }
        if (u.waterM.y > 0.0 && glint > 0.0 && sun > 0.0) {
            tr.glint = film * clamp(u.waterM.y * glint * u.dayL.y, 0.0, 1.0);
        }
    }
    return tr;
}

// RC-STREAM B: the water surface in column (x, z) next to a surface at level y: the highest
// wet open cell of y - 1 ..= y + 1 there, its top at its fill; `own` where none is.
fn rcColumnSurface(x: i32, y: i32, z: i32, own: f32) -> f32 {
    if (offZ(z)) { return own; }
    var res = own;
    for (var k = 1; k >= -1; k--) {
        let yy = y + k;
        if (yy < 0 || yy >= TOP) { continue; }
        let v = terrainAt(x, yy, z);
        if (!solidV(v) && v.g != 0u) { res = f32(yy) + f32(fillPxQ(i32(v.g))) / f32(S); break; }
    }
    return res;
}

// RC-STREAM B: the smooth entry's terms. The ladder's light at the entry with the sun on the
// field's normal's side, the Fresnel mirror off that normal (the lit surface's rule), and the
// fall's streaks across the normal's nearer side axis; `sun` its sun query's (`rcWaterTerms`).
fn rcStreamTerms(o: vec3<f32>, d: vec3<f32>, w: RcWalk, base: RcTerms, sun: f32) -> RcTerms {
    var tr = base;
    let pe = o + d * w.t;
    let ec = w.ec;
    let n = w.n;
    let sunOn = select(0.0, 1.0, u.sunK.y > 0.0);
    let glow = glowAt(pe + n * 0.5);
    let here = ladderLight(rcSky(ec) * canopyAt(ec.x, ec.z, ec.y), sun, glow);
    tr.ratio = here / max(ladderRef(sunOn), vec3(1e-4));
    if (REFLECTIONS) {
        let cosi = clamp(-dot(d, n), 0.0, 1.0);
        // On the ribbon's upper side only (today's falls mirror nothing; a pool's top does).
        tr.f = clamp(n.y, 0.0, 1.0) * clamp(u.waterL.y * (0.02 + 0.98 * pow(1.0 - cosi, 5.0)), 0.0, 1.0);
        tr.mo = pe + n * 0.02;
        tr.mn = n;
        tr.mclamp = 0.0;
        tr.mdepth = w.t * dot(d, cam.fwd.xyz);
    }
    // Across the view (the camera's level right), so the streak columns stay columns round
    // the ribbon; along x from straight overhead.
    let right = vec2(-cam.fwd.z, cam.fwd.x);
    let across = select(pe.x, dot(pe.xz, normalize(right)), dot(right, right) > 1e-4);
    let col = i32(floor(across * f32(S)));
    let row = i32(floor(-pe.y * f32(S)));
    tr.streak = select(0.0, 1.0, fallStreak(col, row, u.clock.y));
    return tr;
}

// The water over `behind`: the walk's absorption and in-scatter under the entry's light,
// then the mirror, and the rings, foam and glints over it (in the palette's surface
// colour, off the light; foam and rings only lighten), as `litWaterFinish` does.
fn rcWaterCompose(w: RcWalk, tr: RcTerms, behind: vec3<f32>) -> vec3<f32> {
    var colour = behind * w.trans + w.scatter * tr.ratio + w.hazeW * u.hazeC.rgb;
    let surfC = u.waterSurfaceC.rgb * u.dayL.x;
    if (tr.streak >= 1.0) { return hazed(surfC, tr.hz); }
    if (tr.streak > 0.0) { colour = mix(colour, hazed(surfC, tr.hz), tr.streak); }
    colour = (1.0 - tr.f) * colour + tr.f * tr.refl;
    let froth = max(colour, hazed(surfC, tr.hz));
    if (tr.ring > 0.0) {
        let ringC = max(colour, hazed(mix(surfC, vec3(u.dayL.x), u.waterM.w), tr.hz));
        colour = mix(colour, ringC, tr.ring);
    }
    colour = mix(colour, froth, tr.foam);
    if (tr.glint > 0.0) {
        colour = mix(colour, hazed(mix(u.sunLean.rgb, vec3(1.0), u.waterM.w), tr.hz), tr.glint);
    }
    return colour;
}

// `rainRing` with the ring's width in face texels (0.8 of 1/S voxel) both ways: today's
// width at its sides, round from any camera.
fn rcRainRing(w: vec2<f32>, copy: i32) -> f32 {
    let tt = u.clock.y / RAIN_SLOT + 0.5 * f32(copy);
    let slot = wrapI(i32(floor(tt)), 256);
    let phase = fract(tt);
    let cellsX = max(1, i32(f32(W) / RAIN_CELL + 0.5));
    let cellW = f32(W) / f32(cellsX);
    // A torus: a whole number of cells round z too, so the rings meet themselves at the z seam.
    var cellsZ = 0;
    var cellD = RAIN_CELL;
    if (WRAP_Z) {
        cellsZ = max(1, i32(f32(D) / RAIN_CELL + 0.5));
        cellD = f32(D) / f32(cellsZ);
    }
    let g = vec2(w.x / cellW, w.y / cellD) + 0.5 * f32(copy);
    let cell = vec2<i32>(floor(g));
    var cz = cell.y;
    if (WRAP_Z) { cz = wrapI(cell.y, cellsZ); }
    let h = cellHash(wrapI(cell.x, cellsX), cz, slot, 90 + copy);
    let chance = min(u.rainK.w, 0.98);
    let hv = f32(h & 0xFFFFu) / 65535.0;
    if (hv >= chance) { return 0.0; }
    let margin = clamp((chance - hv) / 0.06, 0.0, 1.0);
    let age = (phase - f32((h >> 16u) & 0xFFu) / 255.0 * (1.0 - RING_LIFE)) / RING_LIFE;
    if (age <= 0.0 || age >= 1.0) { return 0.0; }
    let m = vec2(RING_RADIUS / cellW, RING_RADIUS / cellD);
    let spot = vec2(f32((h >> 24u) & 0xFu), f32((h >> 28u) & 0xFu)) / 15.0;
    let centre = m + spot * (1.0 - 2.0 * m);
    let e = (g - floor(g) - centre) * vec2(cellW, cellD);
    let r = RING_RADIUS * (1.0 - (1.0 - age) * (1.0 - age));
    let texels = abs(length(e) - r) * f32(S);
    let edge = max(1.0 - texels / 0.8, 0.0);
    let fade = smoothstep(0.0, 0.12, age) * (1.0 - age) * (1.0 - age);
    return edge * fade * margin;
}

// Whether a reflected ray stops at this face's texel: terrain always; a stamped plant or
// animal cell where its glyph draws the texel and, on a side, its four neighbours on the
// face too (past the face's edge counts as drawn), so thin parts pass, as today.
fn rcReflectStops(c: vec3<i32>, n: vec3<i32>, v: vec4<u32>, f: RcFace) -> bool {
    if (solidV(v)) { return true; }
    if (!rcGlyphOpaque(c, n, v, f)) { return false; }
    if (n.y != 0) { return true; }
    let base = (partOf(v) * 8 + glyphOf(v)) * (S + RISE);
    return glyphFilled(base, f.du - 1, f.dv) && glyphFilled(base, f.du + 1, f.dv)
        && glyphFilled(base, f.du, f.dv - 1) && glyphFilled(base, f.du, f.dv + 1);
}

// The mirror's ray for view ray `d` off the entry whose terms are `tr`.
fn rcMirrorRay(tr: RcTerms, d: vec3<f32>) -> vec3<f32> {
    var r = reflect(d, tr.mn);
    if (tr.mclamp > 0.5) { r.y = max(r.y, 0.05); }
    return normalize(r);
}

// What the surface at `p` mirrors along `r` (`reflectMarch` + `reflectionShade`), as
// `rcReflectShade(rcReflectHit(p, r), depth0)`: the core's walk over its bricks, at most the
// reflection's cap of cell crossings, to the first face that stops it (`rcReflectHit`),
// shaded as the core shades it without the edge treatments (rims, bevels, grain;
// `rcReflectShade`); the sky where it leaves the world or runs out. `depth0` is the
// surface's view depth: the haze by distance takes the mirrored thing as that far plus the
// reflected path.
fn rcReflectHit(p: vec3<f32>, r: vec3<f32>) -> Probe {
    let st = vec3<i32>(select(-1, 1, r.x >= 0.0), select(-1, 1, r.y >= 0.0), select(-1, 1, r.z >= 0.0));
    let rcp = rcRcp(r);
    let tCap = u.waterL.w / (abs(r.x) + abs(r.y) + abs(r.z));
    let span = rcSpan(p, r, 0.0, tCap);
    RC_MIRROR_END = vec4(p + r * select(tCap, span.y, span.x < span.y), 0.0);
    // Today's mirror stops at block parts whatever draws them (`reflectMarch`): the plant
    // pass's plants and the stamped cells are met as their glyphs here.
    let stamped = STAMPED;
    let passed = PLANTS_PASSED;
    STAMPED = true;
    PLANTS_PASSED = false;
    let mask = BIT_SOLID | BIT_DRAWN;
    // From the cell after the surface's own (as today, which never stops in its first).
    var cur: Cursor;
    cur.c = vec3<i32>(floor(p + r * 1e-3));
    let tm = rcBounds(p, r, rcp, st, cur.c);
    if (tm.x < tm.y && tm.x < tm.z) { cur.axis = 0; cur.t = tm.x; cur.c.x += st.x; }
    else if (tm.y < tm.z) { cur.axis = 1; cur.t = tm.y; cur.c.y += st.y; }
    else { cur.axis = 2; cur.t = tm.z; cur.c.z += st.z; }
    var pr: Probe;
    pr.kind = KIND_SKY;
    pr.o = p;
    pr.d = r;
    pr.t = SKY_DEPTH;
    if (span.x < span.y) {
        for (var resume = 0; resume < 4; resume++) {
            let h = rcFirst(p, r, rcp, st, cur, span.y, mask);
            if (!h.found) { break; }
            let n = rcNormal(h.axis, st);
            let f = rcFrame(h.c, n, p + r * h.t);
            if (rcReflectStops(h.c, n, h.v, f)) {
                pr.kind = select(KIND_STAMPED, KIND_TERRAIN, solidV(h.v));
                pr.c = h.c;
                pr.n = n;
                pr.v = h.v;
                pr.t = h.t;
                pr.f = f;
                break;
            }
            let tb = rcBounds(p, r, rcp, st, h.c);
            cur.c = h.c;
            if (tb.x < tb.y && tb.x < tb.z) { cur.axis = 0; cur.t = tb.x; cur.c.x += st.x; }
            else if (tb.y < tb.z) { cur.axis = 1; cur.t = tb.y; cur.c.y += st.y; }
            else { cur.axis = 2; cur.t = tb.z; cur.c.z += st.z; }
        }
    }
    RC_MIRROR_END.w = select(0.0, 1.0, pr.kind == KIND_SKY);
    STAMPED = stamped;
    PLANTS_PASSED = passed;
    return pr;
}

fn rcReflectShade(hit: Probe, depth0: f32) -> vec3<f32> {
    var pr = hit;
    if (pr.kind != KIND_SKY) {
        // `rcShade` takes the view depth as t along the ray times the ray's share of the view
        // axis; the probe's t only feeds that.
        let k = dot(pr.d, cam.fwd.xyz);
        pr.t = (depth0 + pr.t) / select(k, select(-1e-3, 1e-3, k >= 0.0), abs(k) < 1e-3);
    }
    let stamped = STAMPED;
    let passed = PLANTS_PASSED;
    STAMPED = true;
    PLANTS_PASSED = false;
    let edges = EDGE_MODE;
    EDGE_MODE = 0u;
    let s = rcShade(pr);
    EDGE_MODE = edges;
    STAMPED = stamped;
    PLANTS_PASSED = passed;
    return s.rgb;
}

// The pixel ray at picture point q, and the t along it of view depth `depth`.
fn rcRayO(q: vec2<f32>) -> vec3<f32> { return cam.origin.xyz + q.x * cam.originX.xyz + q.y * cam.originY.xyz; }
fn rcRayD(q: vec2<f32>) -> vec3<f32> { return normalize(cam.dir.xyz + q.x * cam.dirX.xyz + q.y * cam.dirY.xyz); }
fn rcTOf(depth: f32, d: vec3<f32>) -> f32 {
    return select(depth / max(dot(d, cam.fwd.xyz), 1e-6), SKY_DEPTH, depth >= SKY_DEPTH);
}

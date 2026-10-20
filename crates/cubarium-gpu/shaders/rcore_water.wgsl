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

const BIT_WATER = 8u;

// The brick bits the last probe's walk passed (`rcFirst` ORs them in): no water bit, no
// water in front of what it met. Every bit when the bricks are not used.
var<private> RC_SEEN: u32;
var<private> WATER_ON: bool;

fn rcWaterSetup() {
    WATER_ON = cam.opts2.x != 0u;
}

// Thin water on main: every water cell is deep and darkens nothing (`WaterFilm::OFF`).
// x: how far water cell `w`'s surface (skin, mirror, foam, glints, rings) and body tint
// have grown in; y: what it multiplies the top face of the solid under it by.
// WATER-FADE drops in here: vec2(filmSurface(w.x, w.y, w.z, freeQ(w.x, w.y, w.z)),
// filmDarken(w.x, w.y - 1, w.z)).
fn rcThin(w: vec3<i32>) -> vec2<f32> {
    return vec2(1.0, 1.0);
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
    if (abs(d.z) < 1e-7) {
        if (o.z < 0.0 || o.z > f32(D)) { return vec3(1.0, 0.0, 0.0); }
    } else {
        let a = (0.0 - o.z) / d.z;
        let b = (f32(D) - o.z) / d.z;
        if (min(a, b) > t0) { t0 = min(a, b); axis = 2.0; }
        t1 = min(t1, max(a, b));
    }
    return vec3(t0, t1, axis);
}

struct RcWater {
    rgb: vec3<f32>,
    t: f32,          // where the ray first met water, along it; -1 for none
}

// What a ray's walk through the water gathered.
struct RcWalk {
    t: f32,              // where it first met water, along it; -1 for none
    ec: vec3<i32>,       // that water's cell
    en: vec3<i32>,       // and the normal it came in through
    mode: u32,
    trans: vec3<f32>,    // what is left of the light behind
    scatter: vec3<f32>,  // in-scatter, unlit and unhazed, weighted by transmission
    hazeW: f32,          // the haze share of that in-scatter
}

// Entry modes.
const WM_LIT = 0u;
const WM_FLAT = 1u;      // the lake's cut face at the world's edge
const WM_FALLING = 2u;   // falling water (flat, with streaks)

// The water along the ray from `tFrom` to `tEnd` (what it met; the sky's reach for none)
// over `behind`, the colour there.
fn rcWater(o: vec3<f32>, d: vec3<f32>, tFrom: f32, tEnd: f32, behind: vec3<f32>) -> RcWater {
    var res: RcWater;
    let w = rcWaterWalk(o, d, tFrom, tEnd);
    res.t = w.t;
    res.rgb = behind;
    if (w.t >= 0.0) { res.rgb = rcWaterCompose(w, rcWaterTerms(o, d, w, true), behind); }
    return res;
}

// The walk: the water's absorption and in-scatter along the ray, and its entry.
fn rcWaterWalk(o: vec3<f32>, d: vec3<f32>, tFrom: f32, tEnd: f32) -> RcWalk {
    var res: RcWalk;
    res.t = -1.0;
    if (!WATER_ON || (RC_SEEN & BIT_WATER) == 0u) { return res; }
    let span = rcSpan(o, d, tFrom, min(tEnd, cam.originY.w));
    if (span.x >= span.y) { return res; }
    let t1 = span.y;
    let st = vec3<i32>(select(-1, 1, d.x >= 0.0), select(-1, 1, d.y >= 0.0), select(-1, 1, d.z >= 0.0));
    let rcp = rcRcp(d);
    var cur: Cursor;
    cur.c = vec3<i32>(floor(o + d * (span.x + 1e-4)));
    cur.c.y = clamp(cur.c.y, 0, TOP - 1);
    cur.c.z = clamp(cur.c.z, 0, D - 1);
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
    for (var i = 0; i < MAX_STEPS; i++) {
        let c = cur.c;
        if (cur.t > t1 || c.y < 0 || c.y >= TOP || c.z < 0 || c.z >= D) { break; }
        if (SKIP) {
            let b1 = rcB1(c);
            if (any(b1 != known)) {
                if ((textureLoad(brick2, rcB2(c), 0).r & BIT_WATER) == 0u) {
                    cur = rcSkip(o, d, rcp, st, c, 16);
                    tMax = rcBounds(o, d, rcp, st, cur.c);
                    continue;
                }
                if ((textureLoad(brick1, b1, 0).r & BIT_WATER) == 0u) {
                    cur = rcSkip(o, d, rcp, st, c, 4);
                    tMax = rcBounds(o, d, rcp, st, cur.c);
                    continue;
                }
                known = b1;
            }
        }
        let tOut = min(min(tMax.x, min(tMax.y, tMax.z)), t1);
        let v = at(c.x, c.y, c.z);
        let h = rcFill(v);
        if (h > 0.0) {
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
                    let edge = (en.z < 0 && c.z == 0) || (en.z > 0 && c.z == D - 1);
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
                let skin = first && en.y == 0 && waterOpenUp(c.x, c.y, c.z)
                    && o.y + d.y * a >= top - 1.0 / f32(S);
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
    res.trans = trans;
    res.scatter = scatter;
    res.hazeW = hazeW;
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
}

// The texel key of a walk's entry (`rcKey`'s packing): what its terms depend on.
fn rcWaterKey(o: vec3<f32>, d: vec3<f32>, w: RcWalk) -> vec2<u32> {
    let f = rcFrame(w.ec, w.en, o + d * w.t);
    let cell = u32(wrapX(w.ec.x)) | (u32(w.ec.y) << 12u) | (u32(w.ec.z) << 21u);
    return vec2(cell, u32(f.k) | (u32(f.du) << 3u) | (u32(f.dv) << 7u));
}

// `mirror` false leaves the mirror's image out (the refine traces it once a pixel).
fn rcWaterTerms(o: vec3<f32>, d: vec3<f32>, w: RcWalk, mirror: bool) -> RcTerms {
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
    if (w.mode != WM_LIT) {
        tr.hz = rcHaze(f32(ec.z));
        if (w.mode == WM_FALLING) {
            // A fall's streaks: the surface colour, a third of the face's texel columns,
            // moving down.
            let across = select(pe.x, pe.z, en.x != 0);
            let col = i32(floor(across * f32(S)));
            let row = i32(floor(-pe.y * f32(S)));
            tr.streak = select(0.0, 1.0, fallStreak(col, row, u.clock.y));
        }
        return tr;
    }
    let top = en.y > 0;
    let v = at(ec.x, ec.y, ec.z);
    let fill = fillPxQ(i32(v.g));
    let up = vec3(0, 1, 0);
    let open = select(ec + en, select(ec + up, ec, fill < S), top);
    let canopy = select(canopyAt(open.x, open.z, ec.y), canopyAt(ec.x, ec.z, ec.y), top);
    let nf = vec3<f32>(en);
    let sunOn = select(0.0, 1.0, u.sunK.y > 0.0);
    let ndl = dot(nf, u.sunK.xyz);
    var sun = 0.0;
    if (sunOn > 0.0 && ndl > 0.0) { sun = rcSun(p, open); }
    let glow = glowAt(p + nf * 0.5);
    let here = ladderLight(rcSky(open) * canopy, sun, glow);
    tr.ratio = here / max(ladderRef(sunOn), vec3(1e-4));
    if (!top) { return tr; }
    let film = rcThin(ec).x;
    if (film <= 0.0) { return tr; }
    let fl = flowAt(ec);
    var glint = 0.0;
    let n = rippleNormal(p.xz, fl.xy, &glint);
    let cosi = clamp(-dot(d, n), 0.0, 1.0);
    if (REFLECTIONS) {
        tr.f = film * clamp(u.waterL.y * (0.02 + 0.98 * pow(1.0 - cosi, 5.0)), 0.0, 1.0);
        var r = reflect(d, n);
        r.y = max(r.y, 0.05);
        if (mirror) { tr.refl = rcReflect(p, normalize(r), w.t * dot(d, cam.fwd.xyz)); }
    }
    if (u.waterM.z > 0.0 && u.rainK.w > 0.0 && rcSky(open) > 0.0) {
        let ring = max(rcRainRing(p.xz, 0), rcRainRing(p.xz, 1));
        tr.ring = film * clamp(u.waterM.z * ring, 0.0, 1.0);
    }
    if (u.waterM.x > 0.0) {
        tr.foam = film * clamp(u.waterM.x * foamAt(ec, p, fill), 0.0, 1.0);
    }
    if (u.waterM.y > 0.0 && glint > 0.0 && sun > 0.0) {
        tr.glint = film * clamp(u.waterM.y * glint * u.dayL.y, 0.0, 1.0);
    }
    return tr;
}

// The water over `behind`: the walk's absorption and in-scatter under the entry's light,
// then the mirror, and the rings, foam and glints over it (in the palette's surface
// colour, off the light; foam and rings only lighten), as `litWaterFinish` does.
fn rcWaterCompose(w: RcWalk, tr: RcTerms, behind: vec3<f32>) -> vec3<f32> {
    var colour = behind * w.trans + w.scatter * tr.ratio + w.hazeW * u.hazeC.rgb;
    let surfC = u.waterSurfaceC.rgb * u.dayL.x;
    if (tr.streak > 0.0) { return hazed(surfC, tr.hz); }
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
    let g = vec2(w.x / cellW, w.y / RAIN_CELL) + 0.5 * f32(copy);
    let cell = vec2<i32>(floor(g));
    let h = cellHash(wrapI(cell.x, cellsX), cell.y, slot, 90 + copy);
    let chance = min(u.rainK.w, 0.98);
    let hv = f32(h & 0xFFFFu) / 65535.0;
    if (hv >= chance) { return 0.0; }
    let margin = clamp((chance - hv) / 0.06, 0.0, 1.0);
    let age = (phase - f32((h >> 16u) & 0xFFu) / 255.0 * (1.0 - RING_LIFE)) / RING_LIFE;
    if (age <= 0.0 || age >= 1.0) { return 0.0; }
    let m = vec2(RING_RADIUS / cellW, RING_RADIUS / RAIN_CELL);
    let spot = vec2(f32((h >> 24u) & 0xFu), f32((h >> 28u) & 0xFu)) / 15.0;
    let centre = m + spot * (1.0 - 2.0 * m);
    let e = (g - floor(g) - centre) * vec2(cellW, RAIN_CELL);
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

// What the surface at `p` mirrors along `r` (`reflectMarch` + `reflectionShade`): the
// core's walk over its bricks, at most the reflection's cap of cell crossings, to the
// first face that stops it, shaded as the core shades it without the edge treatments
// (rims, bevels, grain); the sky where it leaves the world or runs out.
// `depth0` is the surface's view depth: the haze by distance takes the mirrored thing as that
// far plus the reflected path.
fn rcReflect(p: vec3<f32>, r: vec3<f32>, depth0: f32) -> vec3<f32> {
    let st = vec3<i32>(select(-1, 1, r.x >= 0.0), select(-1, 1, r.y >= 0.0), select(-1, 1, r.z >= 0.0));
    let rcp = rcRcp(r);
    let tCap = u.waterL.w / (abs(r.x) + abs(r.y) + abs(r.z));
    let span = rcSpan(p, r, 0.0, tCap);
    let mask = select(BIT_SOLID, BIT_SOLID | BIT_DRAWN, STAMPED);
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
    if (pr.kind != KIND_SKY) {
        // `rcShade` takes the view depth as t along the ray times the ray's share of the view
        // axis; the probe's t only feeds that.
        let k = dot(r, cam.fwd.xyz);
        pr.t = (depth0 + pr.t) / select(k, select(-1e-3, 1e-3, k >= 0.0), abs(k) < 1e-3);
    }
    let edges = EDGE_MODE;
    EDGE_MODE = 0u;
    let s = rcShade(pr);
    EDGE_MODE = edges;
    return s.rgb;
}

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

fn rcWaterNear(s: vec4<u32>) -> bool { return (s.w >> 24u) != 0u; }

// The pixel ray at picture point q, and the t along it of view depth `depth`.
fn rcRayO(q: vec2<f32>) -> vec3<f32> { return cam.origin.xyz + q.x * cam.originX.xyz + q.y * cam.originY.xyz; }
fn rcRayD(q: vec2<f32>) -> vec3<f32> { return normalize(cam.dir.xyz + q.x * cam.dirX.xyz + q.y * cam.dirY.xyz); }
fn rcTOf(depth: f32, d: vec3<f32>) -> f32 {
    return select(depth / max(dot(d, cam.fwd.xyz), 1e-6), SKY_DEPTH, depth >= SKY_DEPTH);
}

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
            if (cam.opts2.y != 0u) {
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

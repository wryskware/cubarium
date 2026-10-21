// RTX-TRIAL (Wrysk, 2026-10-20): the render core's rays through the RTX cores. Appended to
// `rcore.wgsl` (whose `rcFirst` and `rcSun` are renamed `rcFirstMarch` and `rcSunMarch` when
// the trial composes it, `render_core/rtx.rs`), so the shading is the core's own, line for
// line; only how a ray finds its cells changes, and each ray type picks the brick march or
// the hardware by its pipeline's override constants (`RT_PRIMARY`, `RT_SUN`, `RT_AO`).
//
// The acceleration structure: one BLAS a 16^3 chunk holding its non-empty 4^3 bricks as
// AABBs (`boxes`, in the ring's first lap), and a TLAS over the chunks. A ray query reports
// the bricks the ray meets (in any order); the core's own DDA walks each brick's cells and
// a hit is committed at the cell's entry t, so the closest hit is the core's. The ring: the
// ray is cut where it crosses a lap (x = kW) and each piece is traced shifted into the
// first lap.
//
// The AO probe (`aoProbe`) is timing only, for the hybrid's estimate: the core has no AO or
// sky-light rays (its AO is the crease's eight neighbour cells, its sky light the sky plane).
// It never reaches the picture.

// Each pipeline is compiled for one choice per ray type, so neither way carries the other's
// code (or its registers).
override RT_PRIMARY: u32 = 0u;   // 0 march, 1 hardware
override RT_SUN: u32 = 0u;       // 0 march, 1 hardware, 2 not cast (timing only)
override RT_AO: u32 = 0u;        // the AO probe: 0 march, 1 hardware

struct RtOpts {
    mode: vec4<u32>,   // z AO probe rays a pixel
    ao: vec4<f32>,     // x AO probe ray length, voxels
}

@group(3) @binding(0) var tlas: acceleration_structure;
@group(3) @binding(1) var<storage, read> boxes: array<vec4<f32>>;   // a brick: (lo.xyz, hi.x), (hi.yz, 0, 0)
@group(3) @binding(2) var<uniform> rt: RtOpts;

@group(2) @binding(8) var aoSurface: texture_2d<u32>;
@group(2) @binding(9) var aoOut: texture_storage_2d<r32float, write>;

fn rcFirst(o: vec3<f32>, d: vec3<f32>, rcp: vec3<f32>, st: vec3<i32>, start: Cursor, t1: f32, mask: u32) -> Hit {
    if (RT_PRIMARY == 0u) { return rcFirstMarch(o, d, rcp, st, start, t1, mask); }
    return rtFirst(o, d, rcp, st, start, t1, mask);
}

fn rcSun(p: vec3<f32>, cell: vec3<i32>) -> f32 {
    if (RT_SUN == 0u) { return rcSunMarch(p, cell); }
    if (RT_SUN == 2u) { return 1.0; }
    return rtSun(p, cell);
}

// --- a brick met by the query ---------------------------------------------------------------

struct Brick {
    lo: vec3<i32>,   // unwrapped: the lap's x added
    hi: vec3<i32>,
    tIn: f32,        // where the ray enters its box
    tOut: f32,
    axis: i32,       // across which axis it enters
    b1: vec3<i32>,   // its 4^3 brick texel
}

fn rtBrick(o: vec3<f32>, rcp: vec3<f32>, index: u32, lap: i32) -> Brick {
    let a = boxes[2u * index];
    let b = boxes[2u * index + 1u];
    var k: Brick;
    k.b1 = vec3<i32>(a.xyz) >> vec3(2u);
    let shift = vec3(lap * W, 0, 0);
    k.lo = vec3<i32>(a.xyz) + shift;
    k.hi = vec3<i32>(vec3(a.w, b.x, b.y)) + shift;
    let ta = (vec3<f32>(k.lo) - o) * rcp;
    let tb = (vec3<f32>(k.hi) - o) * rcp;
    let tn = min(ta, tb);
    let tf = max(ta, tb);
    k.tIn = max(tn.x, max(tn.y, tn.z));
    k.tOut = min(tf.x, min(tf.y, tf.z));
    k.axis = select(select(2, 1, tn.y >= tn.z), 0, tn.x >= tn.y && tn.x >= tn.z);
    return k;
}

fn rtInside(c: vec3<i32>, k: Brick) -> bool { return all(c >= k.lo) && all(c < k.hi); }

// Where the walk starts in brick `k`, as the march comes to it: the march's own start when
// that lies there; else the cell the ray enters by, no earlier than `ta`, on an axis the ray
// does not move along the start's own coordinate (the march never leaves it). Axis -1: the
// march does not pass through this brick, only touches it (the face's own brick behind a
// ray off that face; an edge the ray grazes; a plane it runs along).
fn rtEnter(o: vec3<f32>, d: vec3<f32>, st: vec3<i32>, k: Brick, start: Cursor, ta: f32) -> Cursor {
    if (rtInside(start.c, k)) { return start; }
    var cur: Cursor;
    cur.axis = -1;
    if (k.tOut <= ta + 1e-5) { return cur; }
    let t = max(k.tIn, ta);
    cur.t = t;
    var c = select(vec3<i32>(floor(o + d * t)), start.c, abs(d) <= vec3(1e-7));
    var axis = start.axis;
    if (k.tIn >= ta) {
        axis = k.axis;
        if (axis == 0) { c.x = select(k.hi.x - 1, k.lo.x, st.x > 0); }
        else if (axis == 1) { c.y = select(k.hi.y - 1, k.lo.y, st.y > 0); }
        else { c.z = select(k.hi.z - 1, k.lo.z, st.z > 0); }
    }
    if (!rtInside(c, k)) { return cur; }
    cur.axis = axis;
    cur.c = c;
    return cur;
}

// The laps of the ring a ray crosses on [ta, tb]: lap k holds x in [kW, (k + 1)W). The piece
// of [ta, tb] in lap k.
fn rtLap(x: f32) -> i32 { return i32(floor(x / f32(W))); }
fn rtPiece(o: vec3<f32>, d: vec3<f32>, rcp: vec3<f32>, k: i32, ta: f32, tb: f32) -> vec2<f32> {
    if (abs(d.x) <= 1e-7) { return vec2(ta, tb); }
    let ea = (f32(k * W) - o.x) * rcp.x;
    let eb = (f32((k + 1) * W) - o.x) * rcp.x;
    return vec2(max(ta, min(ea, eb)), min(tb, max(ea, eb)));
}

// --- primary visibility (and the refine pass's samples) -------------------------------------

// `rcFirstMarch`'s walk inside one brick: the first cell from where the ray enters it whose
// entry t is at most `tb` and which is terrain or a drawn stamped cell.
fn rtBrickFirst(o: vec3<f32>, d: vec3<f32>, rcp: vec3<f32>, st: vec3<i32>, k: Brick, start: Cursor, ta: f32, tb: f32) -> Hit {
    var h: Hit;
    h.found = false;
    var cur = rtEnter(o, d, st, k, start, ta);
    if (cur.axis < 0) { return h; }
    var tMax = rcBounds(o, d, rcp, st, cur.c);
    let tDelta = abs(rcp);
    for (var i = 0; i < 16; i++) {
        let c = cur.c;
        if (!rtInside(c, k) || cur.t > tb) { break; }
        if (c.y >= 0 && c.y < TOP && c.z >= 0 && c.z < D) {
            let v = at(c.x, c.y, c.z);
            if (solidV(v) || (STAMPED && drawnCell(partOf(v)) && !softMark(v))) {
                h.c = c;
                h.axis = cur.axis;
                h.t = cur.t;
                h.v = v;
                h.found = true;
                return h;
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
    return h;
}

// The hit's t, inside the query's range. (A call: naga 30 does not emit an expression
// computed in place as `rayQueryGenerateIntersection`'s argument.)
fn rtHitT(t: f32, lo: f32, hi: f32) -> f32 { return clamp(t, lo, hi); }

fn rtLapFirst(o: vec3<f32>, d: vec3<f32>, rcp: vec3<f32>, st: vec3<i32>, start: Cursor, ta: f32, tb: f32, mask: u32, lap: i32) -> Hit {
    var best: Hit;
    best.found = false;
    best.t = tb;
    let tmin = max(ta - 1e-3, 0.0);
    let tmax = tb + 1e-3;
    var rq: ray_query;
    rayQueryInitialize(&rq, tlas, RayDesc(0u, 0xFFu, tmin, tmax, o - vec3(f32(lap * W), 0.0, 0.0), d));
    while (rayQueryProceed(&rq)) {
        let ci = rayQueryGetCandidateIntersection(&rq);
        if (ci.kind != RAY_QUERY_INTERSECTION_AABB) { continue; }
        let k = rtBrick(o, rcp, ci.instance_custom_data + ci.primitive_index, lap);
        if ((textureLoad(brick1, k.b1, 0).r & mask) == 0u) { continue; }
        let h = rtBrickFirst(o, d, rcp, st, k, start, ta, best.t);
        if (h.found && (!best.found || h.t < best.t)) {
            best = h;
            rayQueryGenerateIntersection(&rq, rtHitT(h.t, tmin, tmax));
        }
    }
    return best;
}

fn rtFirst(o: vec3<f32>, d: vec3<f32>, rcp: vec3<f32>, st: vec3<i32>, start: Cursor, t1: f32, mask: u32) -> Hit {
    var none: Hit;
    none.found = false;
    var k = rtLap(o.x + d.x * start.t);
    let last = rtLap(o.x + d.x * t1);
    let dk = select(-1, 1, last >= k);
    for (var n = 0; n < 64; n++) {
        let piece = rtPiece(o, d, rcp, k, start.t, t1);
        if (piece.x <= piece.y) {
            let h = rtLapFirst(o, d, rcp, st, start, piece.x, piece.y, mask, k);
            if (h.found) { return h; }
        }
        if (k == last) { break; }
        k += dk;
    }
    return none;
}

// --- the sun -----------------------------------------------------------------------------------

// `rcSunMarch`'s walk inside one brick: what its cells let through (0 when one stops the
// ray). The product over the bricks is the march's, in any order.
fn rtBrickSun(p: vec3<f32>, L: vec3<f32>, rcp: vec3<f32>, st: vec3<i32>, k: Brick, start: Cursor, ta: f32, tCap: f32) -> f32 {
    var cur = rtEnter(p, L, st, k, start, ta);
    if (cur.axis < 0) { return 1.0; }
    var tMax = rcBounds(p, L, rcp, st, cur.c);
    let tDelta = abs(rcp);
    var through = 1.0;
    for (var i = 0; i < 16; i++) {
        let c = cur.c;
        if (!rtInside(c, k) || cur.t > tCap) { break; }
        if (c.y >= TOP || c.z < 0 || c.z >= D) { break; }
        if (c.y < 0) { return 0.0; }
        let v = at(c.x, c.y, c.z);
        if (solidV(v)) { return 0.0; }
        let part = partOf(v);
        if (part == LOG || (part == ANIMAL_INTERIM && !softMark(v))) { return 0.0; }
        if (part == TRUNK || ((part == CROWN || part == CROWN_HEART) && !crownLets(v, c) && !cordCell(v))) {
            through *= 1.0 - plantSize(c.x, c.y, c.z);
            if (through <= 0.0) { return 0.0; }
        }
        if (tMax.x < tMax.y && tMax.x < tMax.z) {
            cur.t = tMax.x; cur.c.x += st.x; tMax.x += tDelta.x;
        } else if (tMax.y < tMax.z) {
            cur.t = tMax.y; cur.c.y += st.y; tMax.y += tDelta.y;
        } else {
            cur.t = tMax.z; cur.c.z += st.z; tMax.z += tDelta.z;
        }
    }
    return through;
}

fn rtSun(p: vec3<f32>, cell: vec3<i32>) -> f32 {
    if (!SHADOWS) { return 1.0; }
    if (figureShades(p)) { return 0.0; }
    let L = u.sunK.xyz;
    let st = vec3<i32>(sign(L));
    let rcp = rcRcp(L);
    let tCap = f32(SUN_MARCH) / (abs(L.x) + abs(L.y) + abs(L.z));
    var start: Cursor;
    start.c = cell;
    start.t = 0.0;
    start.axis = 1;
    let mask = BIT_SOLID | BIT_SUN;
    var through = 1.0;
    var k = rtLap(p.x);
    let last = rtLap(p.x + L.x * tCap);
    let dk = select(-1, 1, last >= k);
    for (var n = 0; n < 64; n++) {
        let piece = rtPiece(p, L, rcp, k, 0.0, tCap);
        if (piece.x <= piece.y) {
            var rq: ray_query;
            rayQueryInitialize(&rq, tlas, RayDesc(0u, 0xFFu, piece.x, piece.y + 1e-3, p - vec3(f32(k * W), 0.0, 0.0), L));
            while (rayQueryProceed(&rq)) {
                let ci = rayQueryGetCandidateIntersection(&rq);
                if (ci.kind != RAY_QUERY_INTERSECTION_AABB) { continue; }
                let b = rtBrick(p, rcp, ci.instance_custom_data + ci.primitive_index, k);
                if ((textureLoad(brick1, b.b1, 0).r & mask) == 0u) { continue; }
                through *= rtBrickSun(p, L, rcp, st, b, start, piece.x, tCap);
                if (through <= 0.0) {
                    rayQueryTerminate(&rq);
                    return 0.0;
                }
            }
        }
        if (k == last) { break; }
        k += dk;
    }
    return through;
}

// --- the AO probe (timing only) ----------------------------------------------------------------

fn rtNormalOf(k: u32) -> vec3<i32> {
    switch (k) {
        case 0u: { return vec3(0, 0, -1); }
        case 1u: { return vec3(0, 1, 0); }
        case 2u: { return vec3(0, 0, 1); }
        case 3u: { return vec3(-1, 0, 0); }
        case 4u: { return vec3(1, 0, 0); }
        default: { return vec3(0, -1, 0); }
    }
}

fn rtHash(p: vec2<u32>) -> f32 {
    var h = p.x * 1973u + p.y * 9277u + 26699u;
    h = (h ^ (h >> 13u)) * 0x5bd1e995u;
    h = h ^ (h >> 15u);
    return f32(h & 0xFFFFu) / 65536.0;
}

// `rt.mode.z` rays a pixel of `rt.ao.x` voxels over the face the centre ray met, from its
// texel's centre, round its normal; writes the share unblocked. Never drawn.
@compute @workgroup_size(8, 8)
fn aoProbe(@builtin(global_invocation_id) gid: vec3<u32>) {
    rcSetup();
    let size = rcSize();
    if (gid.x >= size.x || gid.y >= size.y) { return; }
    let s = textureLoad(aoSurface, gid.xy, 0);
    let kind = (s.y >> 11u) & 3u;
    if (kind == KIND_SKY || (s.y & 7u) == 7u) {
        textureStore(aoOut, gid.xy, vec4(1.0, 0.0, 0.0, 0.0));
        return;
    }
    let c = vec3<i32>(i32(s.x & 0xFFFu), i32((s.x >> 12u) & 0x1FFu), i32(s.x >> 21u));
    let n = rtNormalOf(s.y & 7u);
    let du = i32((s.y >> 3u) & 15u);
    let dv = i32((s.y >> 7u) & 15u);
    let f = rcFrame(c, n, vec3<f32>(c) + vec3(0.5) + vec3<f32>(n) * 0.5);
    let au = (f32(du) + 0.5) / f32(S);
    let av = 1.0 - (f32(dv) + 0.5) / f32(S);
    let Uf = vec3<f32>(f.U);
    let Vf = vec3<f32>(f.V);
    let nf = vec3<f32>(n);
    let pc = vec3<f32>(c) + max(nf, vec3(0.0))
        + max(Uf, vec3(0.0)) * au + max(-Uf, vec3(0.0)) * (1.0 - au)
        + max(Vf, vec3(0.0)) * av + max(-Vf, vec3(0.0)) * (1.0 - av);
    let o = pc + nf * 1e-3;
    let rays = max(rt.mode.z, 1u);
    let spin = rtHash(gid.xy) * 6.2831853;
    var open = 0.0;
    let mask = BIT_SOLID;
    for (var r = 0u; r < rays; r++) {
        let a = spin + 6.2831853 * f32(r) / f32(rays);
        let d = normalize(nf + 0.8 * (cos(a) * Uf + sin(a) * Vf));
        let st = vec3<i32>(select(-1, 1, d.x >= 0.0), select(-1, 1, d.y >= 0.0), select(-1, 1, d.z >= 0.0));
        let rcp = rcRcp(d);
        var start: Cursor;
        start.c = c + n;
        start.t = 0.0;
        start.axis = 1;
        var h: Hit;
        if (RT_AO == 0u) {
            h = rcFirstMarch(o, d, rcp, st, start, rt.ao.x, mask);
        } else {
            h = rtFirst(o, d, rcp, st, start, rt.ao.x, mask);
        }
        open += select(1.0, 0.0, h.found);
    }
    textureStore(aoOut, gid.xy, vec4(open / f32(rays), 0.0, 0.0, 0.0));
}

// --- the visibility probe (timing only): terrain alone, the march, the bricks' AABBs, or the
// --- terrain's faces as triangles (the hybrid's ray costs) ------------------------------------
//
// One ray a pixel from the camera to the first terrain cell, then (`rt.mode.y`) the sun ray
// from the hit and (`rt.mode.z`) AO rays of `rt.ao.x` voxels; writes found + sun + open AO
// share. RT_VIS: 0 the brick march, 1 the AABB ray queries, 2 opaque triangles (every exposed
// terrain face two triangles, `tlasTri`; the intersection is the hardware's own).

override RT_VIS: u32 = 0u;
@group(3) @binding(3) var tlasTri: acceleration_structure;

// The nearest triangle on [ta, tb] (the ring's laps as `rtFirst`), or a negative t. `any`:
// the first one met.
fn rtTri(o: vec3<f32>, d: vec3<f32>, ta: f32, tb: f32, any: bool) -> f32 {
    let rcp = rcRcp(d);
    var k = rtLap(o.x + d.x * ta);
    let last = rtLap(o.x + d.x * tb);
    let dk = select(-1, 1, last >= k);
    let flags = select(RAY_FLAG_FORCE_OPAQUE, RAY_FLAG_FORCE_OPAQUE | RAY_FLAG_TERMINATE_ON_FIRST_HIT, any);
    for (var n = 0; n < 64; n++) {
        let piece = rtPiece(o, d, rcp, k, ta, tb);
        if (piece.x <= piece.y) {
            var rq: ray_query;
            rayQueryInitialize(&rq, tlasTri, RayDesc(flags, 0xFFu, piece.x, piece.y, o - vec3(f32(k * W), 0.0, 0.0), d));
            while (rayQueryProceed(&rq)) {}
            let hit = rayQueryGetCommittedIntersection(&rq);
            if (hit.kind == RAY_QUERY_INTERSECTION_TRIANGLE) { return hit.t; }
        }
        if (k == last) { break; }
        k += dk;
    }
    return -1.0;
}

fn visFirst(o: vec3<f32>, d: vec3<f32>, start: Cursor, t1: f32) -> Hit {
    let st = vec3<i32>(select(-1, 1, d.x >= 0.0), select(-1, 1, d.y >= 0.0), select(-1, 1, d.z >= 0.0));
    if (RT_VIS == 0u) { return rcFirstMarch(o, d, rcRcp(d), st, start, t1, BIT_SOLID); }
    return rtFirst(o, d, rcRcp(d), st, start, t1, BIT_SOLID);
}

@compute @workgroup_size(8, 8)
fn visProbe(@builtin(global_invocation_id) gid: vec3<u32>) {
    rcSetup();
    let size = rcSize();
    if (gid.x >= size.x || gid.y >= size.y) { return; }
    let q = vec2<f32>(gid.xy) + 0.5;
    let o = cam.origin.xyz + q.x * cam.originX.xyz + q.y * cam.originY.xyz;
    let d = normalize(cam.dir.xyz + q.x * cam.dirX.xyz + q.y * cam.dirY.xyz);
    var t0 = 0.0;
    var t1 = cam.originY.w;
    var axis = 1;
    var out = 0.0;
    if (abs(d.y) > 1e-7) {
        let a = (0.0 - o.y) / d.y;
        let b = (f32(TOP) - o.y) / d.y;
        if (min(a, b) > t0) { t0 = min(a, b); axis = 1; }
        t1 = min(t1, max(a, b));
    }
    if (abs(d.z) > 1e-7) {
        let a = (0.0 - o.z) / d.z;
        let b = (f32(D) - o.z) / d.z;
        if (min(a, b) > t0) { t0 = min(a, b); axis = 2; }
        t1 = min(t1, max(a, b));
    }
    var found = false;
    var p = vec3(0.0);
    var n = vec3(0);
    if (t0 < t1) {
        if (RT_VIS == 2u) {
            let t = rtTri(o, d, t0, t1, false);
            if (t >= 0.0) {
                found = true;
                p = o + d * t;
                // The face's axis: the coordinate nearest a cell boundary.
                let f = abs(p - round(p));
                let ax = select(select(2, 1, f.y <= f.z), 0, f.x <= f.y && f.x <= f.z);
                if (ax == 0) { n = vec3(-i32(sign(d.x)), 0, 0); }
                else if (ax == 1) { n = vec3(0, -i32(sign(d.y)), 0); }
                else { n = vec3(0, 0, -i32(sign(d.z))); }
            }
        } else {
            var cur: Cursor;
            cur.c = vec3<i32>(floor(o + d * (t0 + 1e-4)));
            cur.c.y = clamp(cur.c.y, 0, TOP - 1);
            cur.c.z = clamp(cur.c.z, 0, D - 1);
            cur.t = t0;
            cur.axis = axis;
            let h = visFirst(o, d, cur, t1);
            if (h.found) {
                found = true;
                p = o + d * h.t;
                let st = vec3<i32>(select(-1, 1, d.x >= 0.0), select(-1, 1, d.y >= 0.0), select(-1, 1, d.z >= 0.0));
                n = rcNormal(h.axis, st);
            }
        }
    }
    if (found) {
        out = 1.0;
        let nf = vec3<f32>(n);
        let cell = vec3<i32>(floor(p + nf * 0.5));
        if (rt.mode.y != 0u && u.sunK.y > 0.0) {
            if (RT_VIS == 0u) { out += rcSunMarch(p, cell); }
            else if (RT_VIS == 1u) { out += rtSun(p, cell); }
            else {
                let L = u.sunK.xyz;
                let tCap = f32(SUN_MARCH) / (abs(L.x) + abs(L.y) + abs(L.z));
                out += select(1.0, 0.0, rtTri(p + nf * 1e-3, L, 0.0, tCap, true) >= 0.0);
            }
        }
        let rays = rt.mode.z;
        if (rays > 0u) {
            var U = vec3(0.0, 0.0, 1.0);
            if (n.z != 0) { U = vec3(1.0, 0.0, 0.0); }
            let V = cross(nf, U);
            let spin = rtHash(gid.xy) * 6.2831853;
            var open = 0.0;
            for (var r = 0u; r < rays; r++) {
                let a = spin + 6.2831853 * f32(r) / f32(rays);
                let dr = normalize(nf + 0.8 * (cos(a) * U + sin(a) * V));
                let po = p + nf * 1e-3;
                if (RT_VIS == 2u) {
                    open += select(1.0, 0.0, rtTri(po, dr, 0.0, rt.ao.x, true) >= 0.0);
                } else {
                    var start: Cursor;
                    start.c = cell;
                    start.t = 0.0;
                    start.axis = 1;
                    open += select(1.0, 0.0, visFirst(po, dr, start, rt.ao.x).found);
                }
            }
            out += open / f32(rays);
        }
    }
    textureStore(aoOut, gid.xy, vec4(out, 0.0, 0.0, 0.0));
}

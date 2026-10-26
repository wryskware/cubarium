// Verbatim function fixtures from main a0a80b6f8ccaf53d4e45c1bf0db339bb83a0c2ff; extracted with git show main:<path>.

// crates/cubarium-gpu/shaders/mesh_rtx.wgsl
fn mrPlantSun(p: vec3<f32>, cell: vec3<i32>, L: vec3<f32>, tCap: f32) -> f32 {
    let st = vec3<i32>(sign(L));
    let rcp = rcRcp(L);
    let tDelta = abs(rcp);
    var cur: Cursor;
    cur.c = cell;
    cur.t = 0.0;
    var tMax = rcBounds(p, L, rcp, st, cell);
    var known = vec3(-1);
    var through = 1.0;
    for (var i = 0; i < MAX_STEPS; i++) {
        let c = cur.c;
        if (c.y >= TOP || offZ(c.z) || cur.t > tCap) { return through; }
        if (c.y < 0) { return 0.0; }
        let b1 = rcB1(c);
        if (any(b1 != known)) {
            if ((textureLoad(brick2, rcB2(c), 0).r & BIT_SUN) == 0u) {
                cur = rcSkip(p, L, rcp, st, c, 16);
                tMax = rcBounds(p, L, rcp, st, cur.c);
                continue;
            }
            if ((textureLoad(brick1, b1, 0).r & BIT_SUN) == 0u) {
                cur = rcSkip(p, L, rcp, st, c, 4);
                tMax = rcBounds(p, L, rcp, st, cur.c);
                continue;
            }
            known = b1;
        }
        let v = at(c.x, c.y, c.z);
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

// crates/cubarium-gpu/shaders/mesh_rtx.wgsl
fn mrRun(o: vec3<f32>, L: vec3<f32>, c0: vec3<i32>, t0: f32, tCap: f32) -> f32 {
    let st = vec3<i32>(sign(L));
    let rcp = rcRcp(L);
    let tDelta = abs(rcp);
    var c = c0;
    var t = t0;
    var tMax = rcBounds(o, L, rcp, st, c);
    var through = 1.0;
    for (var i = 0; i < SUN_MARCH; i++) {
        if (c.y >= TOP || c.y < 0 || offZ(c.z) || t > tCap) { break; }
        let v = at(c.x, c.y, c.z);
        if (!mrStopClass(v)) { break; }
        if (mrStops(v, c)) {
            through *= mrLets(v, c);
            if (through <= 0.0) { return 0.0; }
        }
        if (tMax.x < tMax.y && tMax.x < tMax.z) {
            t = tMax.x; c.x += st.x; tMax.x += tDelta.x;
        } else if (tMax.y < tMax.z) {
            t = tMax.y; c.y += st.y; tMax.y += tDelta.y;
        } else {
            t = tMax.z; c.z += st.z; tMax.z += tDelta.z;
        }
    }
    return through;
}

// crates/cubarium-gpu/shaders/mesh_shade.wgsl
fn msShade(h: MsHit, v: vec4<u32>, f: RcFace, d: vec3<f32>) -> Shade {
    if (h.kind == KIND_TERRAIN) { return rcSolidFace(h.c, h.n, v, f, d); }
    var s: Shade;
    s.bands = 0u;
    var rgb = vec3(0.0);
    rcGlyphFace(h.c, h.n, v, f, &rgb);
    s.rgb = rgb;
    return s;
}

// crates/cubarium-gpu/shaders/rcore.wgsl
fn rcFirst(o: vec3<f32>, d: vec3<f32>, rcp: vec3<f32>, st: vec3<i32>, start: Cursor, t1: f32, mask: u32) -> Hit {
    var cur = start;
    var tMax = rcBounds(o, d, rcp, st, cur.c);
    let tDelta = abs(rcp);
    var known = vec3(-1);
    var h: Hit;
    h.found = false;
    for (var i = 0; i < MAX_STEPS; i++) {
        let c = cur.c;
        if (cur.t > t1 || c.y < 0 || c.y >= TOP || offZ(c.z)) { break; }
        RC_STEPS += 1u;
        if (SKIP) {
            let b1 = rcB1(c);
            if (any(b1 != known)) {
                // A 16^3 brick holding water is walked in 4^3 bricks, so the water a ray
                // passes is known to a 4^3 brick (RC_SEEN, for the water passes).
                let k2 = textureLoad(brick2, rcB2(c), 0).r;
                if ((k2 & (mask | select(0u, BIT_WATER, WATER_ON))) == 0u) {
                    cur = rcSkip(o, d, rcp, st, c, 16);
                    tMax = rcBounds(o, d, rcp, st, cur.c);
                    continue;
                }
                let k1 = textureLoad(brick1, b1, 0).r;
                RC_SEEN |= k1;
                if ((k1 & mask) == 0u) {
                    cur = rcSkip(o, d, rcp, st, c, 4);
                    tMax = rcBounds(o, d, rcp, st, cur.c);
                    continue;
                }
                known = b1;
            }
        }
        let v = at(c.x, c.y, c.z);
        if (solidV(v) || (STAMPED && drawnCell(partOf(v)) && !softMark(v) && !rcPassed(v))) {
            h.c = c;
            h.axis = cur.axis;
            h.t = cur.t;
            h.v = v;
            h.found = true;
            return h;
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

// crates/cubarium-gpu/shaders/rcore.wgsl
fn rcSun(p: vec3<f32>, cell: vec3<i32>) -> f32 {
    if (!SHADOWS) { return 1.0; }
    if (figureShades(p)) { return 0.0; }
    let L = u.sunK.xyz;
    let st = vec3<i32>(sign(L));
    let rcp = rcRcp(L);
    let tDelta = abs(rcp);
    let tCap = f32(SUN_MARCH) / (abs(L.x) + abs(L.y) + abs(L.z));
    var cur: Cursor;
    cur.c = cell;
    cur.t = 0.0;
    var tMax = rcBounds(p, L, rcp, st, cell);
    var known = vec3(-1);
    var through = 1.0;
    let mask = BIT_SOLID | BIT_SUN;
    for (var i = 0; i < MAX_STEPS; i++) {
        let c = cur.c;
        if (c.y >= TOP || offZ(c.z) || cur.t > tCap) { return through; }
        if (c.y < 0) { return 0.0; }
        if (SKIP) {
            let b1 = rcB1(c);
            if (any(b1 != known)) {
                if ((textureLoad(brick2, rcB2(c), 0).r & mask) == 0u) {
                    cur = rcSkip(p, L, rcp, st, c, 16);
                    tMax = rcBounds(p, L, rcp, st, cur.c);
                    continue;
                }
                if ((textureLoad(brick1, b1, 0).r & mask) == 0u) {
                    cur = rcSkip(p, L, rcp, st, c, 4);
                    tMax = rcBounds(p, L, rcp, st, cur.c);
                    continue;
                }
                known = b1;
            }
        }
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

// crates/cubarium-gpu/shaders/rcore.wgsl
fn rcSkyRay(p: vec3<f32>, d: vec3<f32>) -> i32 {
    let st = vec3<i32>(select(-1, 1, d.x >= 0.0), select(-1, 1, d.y >= 0.0), select(-1, 1, d.z >= 0.0));
    let rcp = rcRcp(d);
    var k = 1;
    for (var i = 0; i < MAX_STEPS; i++) {
        let q = p + d * (0.25 * f32(k));
        if (q.y >= f32(H) || (!WRAP_Z && (q.z < 0.0 || q.z >= f32(D)))) { return 0; }
        let c = vec3<i32>(floor(q));
        var B = 0;
        if (SKIP) {
            if ((textureLoad(brick2, rcB2(c), 0).r & BIT_SOLID) == 0u) { B = 16; }
            else if ((textureLoad(brick1, rcB1(c), 0).r & BIT_SOLID) == 0u) { B = 4; }
        }
        if (B > 0) {
            let out = rcSkip(p, d, rcp, st, c, B);
            k = max(k + 1, i32(ceil(out.t * 4.0)));
            continue;
        }
        if (solidV(at(c.x, c.y, c.z))) { return select(1, 2, c.y >= TOP); }
        k++;
    }
    return 1;
}

// crates/cubarium-gpu/shaders/rcore.wgsl
fn rcSolidFace(c: vec3<i32>, n: vec3<i32>, v: vec4<u32>, f: RcFace, d: vec3<f32>) -> Shade {
    var s: Shade;
    s.bands = 0u;
    let xw = wrapX(c.x);
    let zw = wrapZ(c.z);
    let m = matOf(v);
    let up = vec3(0, 1, 0);
    let openUp = !rcSolid(c + up);
    let side = n.y == 0;
    var slot = 2 * (m - 1) + 1;
    var tdv = f.dv;
    if (side) {
        slot = select(2 * (m - 1), TEX_TURF_SIDE, m == 3 && openUp && texOn(TEX_TURF_SIDE));
    } else {
        tdv = f.dv * RISE / S;   // a top slot holds RISE rows
    }
    var body = blockBody(v, faceBase(v, m, slot, xw, c.y, zw, select(0, 1, !side), f.du, tdv));
    if (n.y > 0) { body *= rcThin(c + up).y; }   // a film over the top (RC-WATER)
    if (EDGE_MODE != 0u && m != 0 && u.roofK.z > 0.0) {
        body = body * (1.0 + faceGrain(xw, c.y, zw, f.du, f.dv + 100 * f.k) * (u.roofK.z / 0.04));
    }
    let o = c + n;
    var own: vec3<f32>;
    if (LIT) {
        own = rcLit(body, c, n, f, canopyAt(o.x, o.z, c.y));
    } else {
        own = select(body, blockLit(body, roofShade(roofGap(c.x, c.y, c.z))), n.y > 0);
    }
    let zq = rcHazeZ(f, n);
    if (EDGE_MODE == 0u || n.y < 0) {
        s.rgb = hazed(own, rcHaze(zq));
        return s;
    }

    if (side) {
        var wSide = 0.0;
        if (f.du == 0 && !rcSolid(c - f.U)) { wSide = max(wSide, rcEdgeW(-f.U, d)); }
        if (f.du == S - 1 && !rcSolid(c + f.U)) { wSide = max(wSide, rcEdgeW(f.U, d)); }
        if (wSide > 0.0) { s.bands |= 2u; }
        let riser = openUp && rcInZ(o.z) && !rcSolid(o) && rcSolid(o - up);
        if (riser) {
            let lit = rcTopLight(body, c, n, f.pc, canopyAt(c.x, c.z, c.y));
            let t = select(0.0, f32(f.dv) / f32(S - 1), S > 1);
            let slope = mix(lit, own, u.shadeB.z * t);
            s.bands |= 4u;
            s.rgb = hazed(mix(slope, slope * u.shadeB.x, wSide), rcHaze(zq + f32(n.z) * t));
            return s;
        }
        if (f.dv == 0 && openUp) {
            let lit = rcTopLight(body, c, n, f.pc, canopyAt(c.x, c.z, c.y));
            let rim = mix(own, lit, u.shadeA.w);
            s.bands |= 1u;
            s.rgb = hazed(mix(rim, lit, wSide), rcHaze(zq));   // the rim, then the chamfer
            return s;
        }
        s.rgb = hazed(mix(own, own * u.shadeB.x, wSide), rcHaze(zq));
        return s;
    }

    // A top face.
    let dark = select(body, own / u.shadeA.x, LIT);
    var kc = 0.0;
    var kd = 0.0;
    for (var e = 0; e < 4; e++) {
        var t = vec3(0, 0, 0);
        var inBand = false;
        if (e == 0) { t = -f.U; inBand = f.du == 0; }
        else if (e == 1) { t = f.U; inBand = f.du == S - 1; }
        else if (e == 2) { t = f.V; inBand = f.dv == 0; }
        else { t = -f.V; inBand = f.dv == S - 1; }
        if (!inBand) { continue; }
        let nb = c + t;
        if (rcSolid(nb) && !rcSolid(nb + up)) { continue; }   // the ground goes on level
        if (RISE > 2) { kc = max(kc, rcHiddenW(t, d)); }
        if (!rcSolid(nb) && !rcSolid(nb - up)) { kd = max(kd, rcEdgeW(t, d)); }
    }
    if (kc > 0.0) { s.bands |= 8u; }
    if (kd > 0.0) { s.bands |= 16u; }
    let plane = mix(own, mix(own, dark, u.shadeA.z), kc);
    s.rgb = hazed(mix(plane, mix(plane, dark, u.shadeB.y), kd), rcHaze(zq));
    return s;
}

// crates/cubarium-gpu/shaders/rcore.wgsl
fn rcProbeFrom(q: vec2<f32>, tStart: f32) -> Probe {
    if (tStart > 0.0) {
        let pr = rcProbeAt(q, tStart);
        if (pr.kind == KIND_SKY || pr.t > tStart + 1e-3) { return pr; }
    }
    return rcProbeAt(q, 0.0);
}

// crates/cubarium-gpu/shaders/rcore.wgsl
fn rcProbeAt(q: vec2<f32>, tStart: f32) -> Probe {
    let o = cam.origin.xyz + q.x * cam.originX.xyz + q.y * cam.originY.xyz;
    let d = normalize(cam.dir.xyz + q.x * cam.dirX.xyz + q.y * cam.dirY.xyz);
    var pr: Probe;
    pr.kind = KIND_SKY;
    pr.o = o;
    pr.d = d;
    pr.t = SKY_DEPTH;
    pr.c = vec3(0);
    RC_SEEN = select(0u, 0xFFFFFFFFu, !SKIP);
    // The world is a slab in y (cut at the slicer) and z and a ring in x (on a torus a slab
    // in y alone: the ray runs on in z as it does in x, to its reach).
    var t0 = tStart;
    var t1 = cam.originY.w;
    if (WRAP_Z && cam.haze.w > 0.0) { t1 = min(t1, rcGroundExit(o, d, rcEye(), cam.haze.w)); }
    var axis = 1;
    if (abs(d.y) < 1e-7) {
        if (o.y < 0.0 || o.y > f32(TOP)) { return pr; }
    } else {
        let a = (0.0 - o.y) / d.y;
        let b = (f32(TOP) - o.y) / d.y;
        if (min(a, b) > t0) { t0 = min(a, b); axis = 1; }
        t1 = min(t1, max(a, b));
    }
    if (!WRAP_Z) {
        if (abs(d.z) < 1e-7) {
            if (o.z < 0.0 || o.z > f32(D)) { return pr; }
        } else {
            let a = (0.0 - o.z) / d.z;
            let b = (f32(D) - o.z) / d.z;
            if (min(a, b) > t0) { t0 = min(a, b); axis = 2; }
            t1 = min(t1, max(a, b));
        }
    }
    if (t0 >= t1) { return pr; }
    let st = vec3<i32>(select(-1, 1, d.x >= 0.0), select(-1, 1, d.y >= 0.0), select(-1, 1, d.z >= 0.0));
    let rcp = rcRcp(d);
    var cur: Cursor;
    cur.c = vec3<i32>(floor(o + d * (t0 + 1e-4)));
    cur.c.y = clamp(cur.c.y, 0, TOP - 1);
    if (!WRAP_Z) { cur.c.z = clamp(cur.c.z, 0, D - 1); }
    cur.t = t0;
    cur.axis = axis;
    let mask = select(BIT_SOLID, BIT_SOLID | BIT_DRAWN, STAMPED);
    for (var resume = 0; resume < 8; resume++) {
        let h = rcFirst(o, d, rcp, st, cur, t1, mask);
        if (!h.found) { break; }
        let n = rcNormal(h.axis, st);
        let f = rcFrame(h.c, n, o + d * h.t);
        if (solidV(h.v) || rcGlyphOpaque(h.c, n, h.v, f)) {
            pr.kind = select(KIND_STAMPED, KIND_TERRAIN, solidV(h.v));
            pr.c = h.c;
            pr.n = n;
            pr.v = h.v;
            pr.t = h.t;
            pr.f = f;
            return pr;
        }
        // A hole in the glyph: on from the next cell.
        let tm = rcBounds(o, d, rcp, st, h.c);
        cur.c = h.c;
        if (tm.x < tm.y && tm.x < tm.z) { cur.axis = 0; cur.t = tm.x; cur.c.x += st.x; }
        else if (tm.y < tm.z) { cur.axis = 1; cur.t = tm.y; cur.c.y += st.y; }
        else { cur.axis = 2; cur.t = tm.z; cur.c.z += st.z; }
    }
    return pr;
}

// crates/cubarium-gpu/shaders/rcore_sky.wgsl
fn skFogSpan(o: vec3<f32>, d: vec3<f32>, ta: f32, tb: f32, top: f32) -> FogSpan {
    var s: FogSpan;
    s.entry = tb;
    s.band = 0.0;
    s.above = 0.0;
    if (tb <= ta) { return s; }
    let fw = max(u.fogK.w, 1e-3);
    if (abs(d.y) < 1e-5) {
        let y = o.y + d.y * ta;
        if (y <= top) { s.band = tb - ta; s.entry = ta; }
        else { s.above = (tb - ta) * exp(-(y - top) / fw); }
        return s;
    }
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
    return s;
}

// crates/cubarium-gpu/shaders/rcore_water.wgsl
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
        let v = at(c.x, c.y, c.z);
        // Terrain ends the walk: what lies behind it is hidden (WATER-RASTER walks from the
        // raster's entry to as far as the sample's own terrain).
        if (solidV(v)) { break; }
        let h = rcFill(v);
        var fall = false;        // falling water, drawn by the candidate's rule
        var free = false;        // and in free fall (A, C): its whole cell
        if (look != SL_FLAT && h > 0.0) {
            fall = fallingAt(c.x, c.y, c.z);
            free = fall && (rcWetOpen(at(c.x, c.y + 1, c.z)) || freeQ(c.x, c.y - 1, c.z) == 0);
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
    return res;
}

// crates/cubarium-gpu/shaders/rcore_water.wgsl
fn rcColumnSurface(x: i32, y: i32, z: i32, own: f32) -> f32 {
    if (offZ(z)) { return own; }
    for (var k = 1; k >= -1; k--) {
        let yy = y + k;
        if (yy < 0 || yy >= TOP) { continue; }
        let v = at(x, yy, z);
        if (!solidV(v) && v.g != 0u) { return f32(yy) + f32(fillPxQ(i32(v.g))) / f32(S); }
    }
    return own;
}

// crates/cubarium-gpu/shaders/rcore_water_pass.wgsl
fn mwMirror(tr: RcTerms, d: vec3<f32>, keys: vec4<u32>, c0: vec3<f32>, c1: vec3<f32>) -> MwMirror {
    var m: MwMirror;
    m.keys = keys;
    m.c0 = c0;
    m.c1 = c1;
    let r = rcMirrorRay(tr, d);
    let pr = rcReflectHit(tr.mo, r);
    let key = rcKey(pr);
    m.hit = key;
    m.c = pr.c;
    m.n = pr.n;
    if (pr.kind == KIND_SKY) {
        m.rgb = rcSkyDir(r);
        if (mwc.k.y > 0.5) { m.rgb = mwMirrorSky(RC_MIRROR_END.xyz, m.rgb); }
        return m;
    }
    if (all(key == keys.xy)) {
        m.rgb = c0;
    } else if (all(key == keys.zw)) {
        m.rgb = c1;
    } else {
        m.rgb = rcReflectShade(pr, tr.mdepth);
        RC_XHITS += 1u;
        m.keys = vec4(key, keys.xy);
        m.c1 = c0;
        m.c0 = m.rgb;
    }
    return m;
}

// crates/cubarium-gpu/shaders/rcore_water_pass.wgsl
fn mwFloorCode(p: vec2<i32>, isize: vec2<i32>, s: i32) -> u32 {
    let v = textureLoad(visTex, p, s);
    if ((v.w & 1u) == 0u) { return MW_FLOOR_SKY; }
    let want = mwFloorKey(v);
    if (mwKeyIs(msKeys[p.y * isize.x + p.x], want)) { return 4u; }
    for (var i = 0; i < 9; i++) {
        if (i == 4) { continue; }
        let q = clamp(p + vec2(i % 3 - 1, i / 3 - 1), vec2(0), isize - 1);
        if (mwKeyIs(msKeys[q.y * isize.x + q.x], want)) { return u32(i); }
    }
    return MW_FLOOR_NONE;
}

// crates/cubarium-gpu/shaders/rcore_water_pass.wgsl
fn tbAsk(base: u32, key: vec2<u32>, who: u32) -> u32 {
    let h = max(tbHash(key, 0x632BE5ABu), 1u);
    let h2 = tbHash(key, 0x165667B1u);
    var i = h % MW_TABLE;
    var tries = 0u;
    loop {
        if (tries >= 2u * MW_TABLE) { return MW_TABLE; }
        tries++;
        let r = atomicCompareExchangeWeak(&tbTag[base + i], 0u, h);
        if (r.exchanged || r.old_value == h) { break; }
        // A weak exchange may fail with the entry still empty: try it again.
        if (r.old_value != 0u) { i = (i + 1u) % MW_TABLE; }
    }
    let e = base + i;
    atomicMax(&tbOwner[e], ~who);
    atomicMax(&tbLo[e], ~h2);
    atomicMax(&tbHi[e], h2);
    return i;
}

// crates/cubarium-gpu/shaders/rcore_water_pass.wgsl
fn mwTermsOf(g: i32, tr0: RcTerms, tr1: RcTerms, tr2: RcTerms, tr3: RcTerms, own: u32, tSlots: u32, li: u32) -> RcTerms {
    if (g == 0) { return tr0; }
    if (g == 1) { return tr1; }
    if ((own & (1u << u32(g))) != 0u) {
        if (g == 2) { return tr2; }
        return tr3;
    }
    var tr = wgTerms[(tSlots >> (8u * u32(g))) & 0xFFu];
    tr.f = wgTF[li][g];
    tr.mdepth = wgTD[li][g];
    return tr;
}

// crates/cubarium-gpu/shaders/rcore_water_rtx.wgsl
fn rcReflectHit(p: vec3<f32>, r: vec3<f32>) -> Probe {
    let st = vec3<i32>(select(-1, 1, r.x >= 0.0), select(-1, 1, r.y >= 0.0), select(-1, 1, r.z >= 0.0));
    let rcp = rcRcp(r);
    let tCap = u.waterL.w / (abs(r.x) + abs(r.y) + abs(r.z));
    let span = rcSpan(p, r, 0.0, tCap);
    RC_TLAS += 1u;
    var pr: Probe;
    pr.kind = KIND_SKY;
    pr.o = p;
    pr.d = r;
    pr.t = SKY_DEPTH;
    if (span.x >= span.y) {
        RC_MIRROR_END = vec4(p + r * tCap, 1.0);
        return pr;
    }
    // From the cell after the surface's own, as the march.
    var cur: Cursor;
    cur.c = vec3<i32>(floor(p + r * 1e-3));
    let tm = rcBounds(p, r, rcp, st, cur.c);
    if (tm.x < tm.y && tm.x < tm.z) { cur.axis = 0; cur.t = tm.x; cur.c.x += st.x; }
    else if (tm.y < tm.z) { cur.axis = 1; cur.t = tm.y; cur.c.y += st.y; }
    else { cur.axis = 2; cur.t = tm.z; cur.c.z += st.z; }
    // The terrain: the nearest face on the way, short of the span's end (the cut's plane, the
    // world's sides, the cap).
    let tT = mrNearest(p, r, max(cur.t - 1e-4, 0.0), span.y - 1e-4);
    // What the march would meet first: the stamped cells' bricks alone, to the terrain's face.
    let stamped = STAMPED;
    let passed = PLANTS_PASSED;
    STAMPED = true;
    PLANTS_PASSED = false;
    // Water stops nothing: its bricks skipped as empty ones (as the march).
    let waterOn = WATER_ON;
    WATER_ON = false;
    var found = false;
    let tEnd = select(span.y, tT + 1e-3, tT >= 0.0);
    for (var resume = 0; resume < 4; resume++) {
        let h = rcFirst(p, r, rcp, st, cur, tEnd, BIT_DRAWN);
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
            found = true;
            break;
        }
        let tb = rcBounds(p, r, rcp, st, h.c);
        cur.c = h.c;
        if (tb.x < tb.y && tb.x < tb.z) { cur.axis = 0; cur.t = tb.x; cur.c.x += st.x; }
        else if (tb.y < tb.z) { cur.axis = 1; cur.t = tb.y; cur.c.y += st.y; }
        else { cur.axis = 2; cur.t = tb.z; cur.c.z += st.z; }
    }
    STAMPED = stamped;
    PLANTS_PASSED = passed;
    WATER_ON = waterOn;
    if (!found && tT >= 0.0) {
        // The terrain face: the axis whose cell boundary lies at the hit, the solid cell past it.
        let q = p + r * tT;
        var axis = 0;
        var best = 1e9;
        for (var a = 0; a < 3; a++) {
            if (abs(r[a]) < 1e-6) { continue; }
            let e = abs(q[a] - round(q[a]));
            if (e < best) {
                best = e;
                axis = a;
            }
        }
        var c = vec3<i32>(floor(q + r * 1e-3));
        c[axis] = i32(round(q[axis])) + select(-1, 0, st[axis] > 0);
        let v = at(c.x, c.y, c.z);
        if (solidV(v)) {
            let n = rcNormal(axis, st);
            pr.kind = KIND_TERRAIN;
            pr.c = c;
            pr.n = n;
            pr.v = v;
            pr.t = tT;
            pr.f = rcFrame(c, n, q);
            found = true;
        } else {
            RC_TLAS_MARCH += 1u;
            return rcReflectHitMarch(p, r);
        }
    }
    RC_MIRROR_END = vec4(p + r * select(tCap, span.y, span.x < span.y), select(0.0, 1.0, pr.kind == KIND_SKY));
    return pr;
}

// crates/cubarium-gpu/shaders/voxel.wgsl
fn surfaceNear(x: i32, y: i32, z: i32) -> f32 {
    if (offZ(z) || solidAt(x, y, z)) { return WALL; }
    var ga = 0;
    if (!solidAt(x, y + 1, z)) { ga = freeQ(x, y + 1, z); }
    if (ga > 0) { return f32(y + 1) + freeOfQ(ga); }
    let g = freeQ(x, y, z);
    if (g > 0) { return f32(y) + freeOfQ(g); }
    for (var yy = y - 1; yy >= max(y - 2, 0); yy--) {
        if (solidAt(x, yy, z)) { return f32(yy + 1); }
        let gg = freeQ(x, yy, z);
        if (gg > 0) { return f32(yy) + freeOfQ(gg); }
    }
    return f32(max(y - 2, 0));
}

// crates/cubarium-gpu/shaders/world.wgsl
fn cellEntry(x: i32, y: i32, z: i32) -> i32 {
    let cap = u32(u.view.w) & (EMIT_VINES - 1u);
    if (cap == 0u) { return -1; }
    let key = u32((wrapZ(z) * H + y) * W + wrapX(x)) + 1u;
    var h = ((key * 0x9E3779B1u) >> u32(32 - min(i32(firstTrailingBit(cap)), 31))) & (cap - 1u);
    for (var i = 0; i < 32; i++) {
        let c = emitCells[u.view.z + i32(h)];
        if (c.x == key) { return u.view.z + i32(h); }
        if (c.x == 0u) { return -1; }
        h = (h + 1u) & (cap - 1u);
    }
    return -1;
}

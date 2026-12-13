// WATER-SPEED (2026-10-20): the water's mirror rays where the hardware sun draws (RTX-APP's
// device and structures). Composed after `mesh_rtx.wgsl` (its `mrTlas`, `mrNearest`, `mrLap0`)
// in the water shade's ray-query module, whose core has `rcReflectHit` renamed
// `rcReflectHitMarch`: that march stays the reference and every other device's path.
//
// The terrain a mirror ray meets is the TLAS's nearest terrain face; the stamped cells (the
// glyphs the mirror stops at, as today) are still marched, over the bricks that hold drawn
// cells alone and only as far as that face. The march's answer, kept: from the cell after the
// surface's own, at most the reflection's cap of cell crossings, under the slicer's cut. A
// face the hardware reports on no terrain cell (rounding at an edge) takes the march.

// All three water passes share pipelines across sun modes. Fed plants live in the
// resolved bricks, so the feed pipelines can omit the stop-face query entirely.
fn rcSun(p: vec3<f32>, cell: vec3<i32>) -> f32 {
    let sun = u32(mwc.k.w);
    return mrSun(p, cell, !FEED_LIFE && sun == 1u, sun == 2u);
}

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
    // One `return` (CORE-3070: see rcProbeFrom).
    if (span.x >= span.y) {
        RC_MIRROR_END = vec4(p + r * tCap, 1.0);
    } else {
        var march = false;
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
                march = true;
            }
        }
        if (march) {
            pr = rcReflectHitMarch(p, r);
        } else {
            RC_MIRROR_END = vec4(p + r * select(tCap, span.y, span.x < span.y), select(0.0, 1.0, pr.kind == KIND_SKY));
        }
    }
    return pr;
}

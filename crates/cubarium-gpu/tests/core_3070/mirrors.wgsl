struct MirrorCam { k: vec4<f32>, }
var<private> mwc: MirrorCam;
var<private> firstCalls: u32;
fn mrNearest(p: vec3<f32>, r: vec3<f32>, start: f32, end: f32) -> f32 {
 EVENTS |= 1u; return array<f32, 4>(-1.0, 1.0, 2.0, 4.0)[CASE % 4u];
}
fn rcFirst(o: vec3<f32>, d: vec3<f32>, rcp: vec3<f32>, st: vec3<i32>, cur: Cursor, end: f32, mask: u32) -> Hit {
 firstCalls++; RC_STEPS++; RC_SEEN |= 1u << firstCalls;
 // Expose state during the stamped-only march, as well as restoration afterwards.
 EVENTS |= select(0u, 2u, STAMPED && !PLANTS_PASSED && !WATER_ON);
 var h: Hit; h.c = cur.c; h.axis = cur.axis; h.t = cur.t;
 h.v = vec4(select(0u, 1u, (CASE & 4u) != 0u), 7u, 3u, 0u);
 h.found = (CASE & 8u) != 0u && firstCalls <= 4u; return h;
}
fn rcReflectStops(c: vec3<i32>, n: vec3<i32>, v: vec4<u32>, f: RcFace) -> bool { return firstCalls > (CASE / 16u) % 5u; }
fn rcReflectHitMarch(p: vec3<f32>, r: vec3<f32>) -> Probe {
 EVENTS |= 4u; RC_MIRROR_END = vec4(101.0, 102.0, 103.0, 104.0);
 var pr: Probe; pr.o = p; pr.d = r; pr.kind = KIND_STAMPED; pr.c = vec3(5, 6, 7); pr.t = 2.25;
 pr.n = vec3(0, 1, 0); pr.v = vec4(11u, 22u, 33u, 44u); pr.f = rcFrame(pr.c, pr.n, p + r * pr.t);
 return pr;
}
fn rcMirrorRay(tr: RcTerms, d: vec3<f32>) -> vec3<f32> { return d; }
fn rcKey(pr: Probe) -> vec2<u32> { return vec2(pr.kind, 23u); }
fn rcSkyDir(r: vec3<f32>) -> vec3<f32> { return vec3(0.1, 0.2, 0.3); }
fn mwMirrorSky(p: vec3<f32>, rgb: vec3<f32>) -> vec3<f32> { EVENTS |= 8u; return rgb * 0.5 + abs(p) * 0.01; }
// WATER-RQ: the mirror's shade is the production pair, verbatim (identical on main and the
// rewrite), over recording face stubs, so main's in-mwMirror shade and the rewrite's
// caller-side mwFaceShade + mwMirrorShaded meet the same faces with the same state.
fn rcSolidFace(c: vec3<i32>, n: vec3<i32>, v: vec4<u32>, f: RcFace, d: vec3<f32>) -> Shade {
 EVENTS |= 16u; var s: Shade; s.bands = 5u;
 s.rgb = vec3(f32(c.x) * 0.1 + f32(c.y) * 0.01 + f32(n.y) * 0.03 + d.x * 0.001 + f32(v.x) * 0.2,
     f32(c.z) * 0.1 + f.pc.y * 0.01 + f32(f.du) * 0.003 + f32(f.dv) * 0.007 + RC_DEPTH * 0.001,
     select(0.0, 0.5, STAMPED) + select(0.0, 0.25, PLANTS_PASSED) + f32(EDGE_MODE) * 0.125 + d.z * 0.002);
 return s;
}
fn rcGlyphFace(c: vec3<i32>, n: vec3<i32>, v: vec4<u32>, f: RcFace, rgb: ptr<function, vec3<f32>>) -> bool {
 EVENTS |= 64u;
 *rgb = vec3(f32(c.x) * 0.05 + f32(n.x) * 0.02 + f32(v.y) * 0.01, f.pc.x * 0.01 + RC_DEPTH * 0.002,
     select(0.0, 0.5, STAMPED) + select(0.0, 0.25, PLANTS_PASSED) + f32(EDGE_MODE) * 0.125);
 return true;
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

fn rcShade(pr: Probe) -> Shade {
    var s: Shade;
    s.bands = 0u;
    RC_EMIT = vec3(0.0);
    RC_DEPTH = pr.t * dot(pr.d, cam.fwd.xyz);
    if (pr.kind == KIND_SKY) {
        s.rgb = rcSkyDir(pr.d);
    } else if (pr.kind == KIND_TERRAIN) {
        s = rcSolidFace(pr.c, pr.n, pr.v, pr.f, pr.d);
    } else {
        var rgb = vec3(0.0);
        rcGlyphFace(pr.c, pr.n, pr.v, pr.f, &rgb);
        s.rgb = rgb;
    }
    return s;
}

fn exercise() {
 let origins = array<vec3<f32>, 5>(vec3(1.5, 3.5, 3.5), vec3(1.0, 0.0, 0.0),
     vec3(1.5, 9.0, 3.5), vec3(1.5, 3.5, -1.0), vec3(1.5, 3.5, 7.99));
 let dirs = array<vec3<f32>, 6>(vec3(1.0, 0.0, 0.0), vec3(0.0, 1.0, 0.0), vec3(0.0, -1.0, 0.0),
     vec3(0.0, 0.0, 1.0), vec3(0.0, 0.0, -1.0), normalize(vec3(1.0, -1.0, 1.0)));
 let p = origins[(CASE / 80u) % 5u]; let r = dirs[(CASE / 400u) % 6u];
 let hit = rcReflectHit(p, r); probe(hit); effects();
 var tr: RcTerms; tr.mo = p; tr.mdepth = 3.0;
 let key = rcKey(hit); var keys = vec4(9u, 9u, 8u, 8u);
 if ((CASE / 2400u) % 3u == 0u) { keys = vec4(key, vec2(8u)); }
 if ((CASE / 2400u) % 3u == 1u) { keys = vec4(vec2(9u), key); }
 firstCalls = 0u; mwc.k.y = select(0.0, 1.0, (CASE & 32u) != 0u); RC_EMIT = vec3(-5.0, -6.0, -7.0);
 // `mirrorStep`: mwMirror as its caller takes it (the arms' adapters, core_3070_independent.rs).
 let m = mirrorStep(tr, r, keys, vec3(0.11, 0.22, 0.33), vec3(0.44, 0.55, 0.66));
 vf(m.rgb); word(m.hit.x); word(m.hit.y); vi(m.c); vi(m.n); vu(m.keys); vf(m.c0); vf(m.c1); effects();
 vf(RC_EMIT); word(EDGE_MODE);
}

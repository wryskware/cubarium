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
fn rcReflectShade(p: Probe, depth: f32) -> vec3<f32> { EVENTS |= 16u; return vec3(0.7, 0.6, 0.5); }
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
 firstCalls = 0u; mwc.k.y = select(0.0, 1.0, (CASE & 32u) != 0u);
 let m = mwMirror(tr, r, keys, vec3(0.11, 0.22, 0.33), vec3(0.44, 0.55, 0.66));
 vf(m.rgb); word(m.hit.x); word(m.hit.y); vi(m.c); vi(m.n); vu(m.keys); vf(m.c0); vf(m.c1); effects();
}

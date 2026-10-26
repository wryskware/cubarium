var<private> firstCalls: u32;
fn rcFirst(o: vec3<f32>, d: vec3<f32>, rcp: vec3<f32>, st: vec3<i32>, cur: Cursor, end: f32, mask: u32) -> Hit {
 firstCalls++; RC_STEPS++; RC_SEEN |= 1u << min(firstCalls, 15u);
 var h: Hit; h.c = cur.c; h.axis = cur.axis;
 h.t = cur.t + array<f32, 4>(0.0, 0.0009, 0.001, 0.0011)[(CASE / 11u) % 4u];
 h.v = vec4(select(0u, 1u, CASE % 3u == 0u), 19u, 2u, 0u);
 h.found = CASE % 5u != 0u && firstCalls <= (CASE / 5u) % 10u;
 return h;
}
fn rcGlyphOpaque(c: vec3<i32>, n: vec3<i32>, v: vec4<u32>, f: RcFace) -> bool {
 EVENTS++; return firstCalls > (CASE / 50u) % 9u;
}
fn exercise() {
 let levels = array<f32, 7>(-0.001, 0.0, 0.001, 4.0, 8.0, 8.001, 12.0);
 cam.origin.y = levels[CASE % 7u]; cam.origin.z = levels[(CASE / 7u) % 7u];
 let dirs = array<vec3<f32>, 6>(vec3(1.0, 0.0, 0.0), vec3(0.0, 1.0, 0.0),
     vec3(0.0, -1.0, 0.0), vec3(0.0, 0.0, 1.0), vec3(0.0, 0.0, -1.0), vec3(1.0, 1e-7, 1e-7));
 cam.dir = vec4(dirs[(CASE / 49u) % 6u], 0.0);
 let starts = array<f32, 6>(-1.0, -0.0, 0.5, 8.0, 16.0, 16.001);
 let t = starts[(CASE / 294u) % 6u];
 probe(rcProbeAt(vec2(0.0), t)); effects();
 firstCalls = 0u; RC_STEPS = 0u; EVENTS = 0u;
 probe(rcProbeFrom(vec2(0.0), t)); effects(); word(firstCalls);
}

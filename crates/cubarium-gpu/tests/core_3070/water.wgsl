fn waterSigma() -> vec3<f32> { return vec3(0.3, 0.5, 0.8) * select(1.0, 100.0, (CASE & 1024u) != 0u); }
fn rcFill(v: vec4<u32>) -> f32 { return select(f32(fillPxQ(i32(v.g))) / f32(S), 0.0, solidV(v) || v.g == 0u); }
fn rcStreamLook() -> u32 { return (CASE / 16u) % 4u; }
fn fallingAt(x: i32, y: i32, z: i32) -> bool { return (CASE & 64u) != 0u && y > 1; }
fn rcWetOpen(v: vec4<u32>) -> bool { return !solidV(v) && v.g > 0u; }
fn rcFallsCell(x: i32, y: i32, z: i32) -> bool { return fallingAt(x, y, z); }
fn rcNearFalls(c: vec3<i32>) -> bool { return (CASE & 128u) != 0u; }
fn rcStreamField(p: vec3<f32>) -> vec4<f32> {
 EVENTS++; return vec4(0.0, 0.0, 0.0, clamp(0.5 + 0.3 * sin(p.x * 2.0 + p.y + p.z), 0.0, 1.0));
}
fn rcHaze(z: f32) -> f32 { return 0.1; }
fn rcThin(c: vec3<i32>) -> vec2<f32> { return vec2(select(0.25, 1.0, (CASE & 512u) != 0u), 0.8); }
fn waterOpenUp(x: i32, y: i32, z: i32) -> bool { return !solidAt(x, y + 1, z); }
fn exercise() {
 let origins = array<vec3<f32>, 6>(vec3(1.5, 3.5, 3.5), vec3(1.5, 7.5, 3.5),
     vec3(1.5, -1.0, 3.5), vec3(1.5, 3.5, -1.0), vec3(1.5, 0.25, 0.0), vec3(1.5, 3.5, 7.75));
 let dirs = array<vec3<f32>, 6>(vec3(1.0, 0.0, 0.0), vec3(0.0, -1.0, 0.0),
     vec3(0.0, 1.0, 0.0), vec3(0.0, 0.0, 1.0), vec3(0.0, 0.0, -1.0), normalize(vec3(1.0, -1.0, 1.0)));
 let spans = array<vec2<f32>, 5>(vec2(0.0, 8.0), vec2(0.0, 0.0), vec2(1.0, 0.0), vec2(-1.0, 4.0), vec2(0.0, 0.0001));
 let ab = spans[(CASE / 1152u) % 5u];
 u.knobs.y = array<f32, 3>(0.0, 0.5, 1.0)[(CASE / 256u) % 3u];
 let w = rcWaterWalk(origins[(CASE / 32u) % 6u], dirs[(CASE / 192u) % 6u], ab.x, ab.y);
 fi(w.t); vi(w.ec); vi(w.en); word(w.mode); vf(w.n); fi(w.fallA); vf(w.trans); vf(w.scatter); fi(w.hazeW);
 effects();
}

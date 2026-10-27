fn matOf(v: vec4<u32>) -> i32 { return 1 + i32(CASE % 3u); }
fn rcSolid(c: vec3<i32>) -> bool {
 CALLS++; let bit = u32((c.x + 2 * c.y + 3 * c.z + 64) % 8); return ((CASE >> 5u) & (1u << bit)) != 0u;
}
fn rcInZ(z: i32) -> bool { return !offZ(z); }
fn texOn(slot: i32) -> bool { return (CASE & 8u) != 0u; }
fn faceBase(v: vec4<u32>, m: i32, slot: i32, x: i32, y: i32, z: i32, top: i32, du: i32, dv: i32) -> vec3<f32> {
 return vec3(0.25 + f32(slot) * 0.02, 0.4 + f32(du) * 0.03, 0.5 + f32(dv) * 0.02);
}
fn blockBody(v: vec4<u32>, b: vec3<f32>) -> vec3<f32> { return b; }
fn rcThin(c: vec3<i32>) -> vec2<f32> { return vec2(0.8, 0.7); }
fn faceGrain(x: i32, y: i32, z: i32, du: i32, dv: i32) -> f32 { return 0.03; }
fn canopyAt(x: i32, z: i32, y: i32) -> f32 { return 0.25; }
fn rcLit(b: vec3<f32>, c: vec3<i32>, n: vec3<i32>, f: RcFace, cf: f32) -> vec3<f32> { EVENTS |= 1u; return b * 0.8; }
fn blockLit(b: vec3<f32>, f: f32) -> vec3<f32> { return b * f; }
fn roofShade(f: f32) -> f32 { return 0.6; }
fn roofGap(x: i32, y: i32, z: i32) -> f32 { return 0.3; }
fn rcHazeZ(f: RcFace, n: vec3<i32>) -> f32 { return f.pc.z + f32(n.z); }
fn rcHaze(z: f32) -> f32 { return 0.1 + abs(z) * 0.01; }
fn hazed(b: vec3<f32>, h: f32) -> vec3<f32> { return b * (1.0 - h); }
fn rcEdgeW(t: vec3<i32>, d: vec3<f32>) -> f32 { return select(1.0, 0.4, EDGE_MODE == 2u); }
fn rcHiddenW(t: vec3<i32>, d: vec3<f32>) -> f32 { return select(1.0, 0.3, EDGE_MODE == 2u); }
fn rcTopLight(b: vec3<f32>, c: vec3<i32>, n: vec3<i32>, p: vec3<f32>, cf: f32) -> vec3<f32> { EVENTS |= 2u; return b * 1.2; }
fn rcGlyphFace(c: vec3<i32>, n: vec3<i32>, v: vec4<u32>, f: RcFace, rgb: ptr<function, vec3<f32>>) -> bool {
 EVENTS |= 4u; *rgb = vec3(0.7, 0.3, 0.1) + vec3<f32>(n) * 0.02; return CASE % 2u == 0u;
}
fn exercise() {
 let ns = array<vec3<i32>, 6>(vec3(0, -1, 0), vec3(0, 1, 0), vec3(-1, 0, 0), vec3(1, 0, 0), vec3(0, 0, -1), vec3(0, 0, 1));
 let n = ns[CASE % 6u]; let c = vec3(3, 3, 3);
 var f = rcFrame(c, n, vec3<f32>(c) + vec3(0.5));
 f.du = i32((CASE / 6u) % 4u); f.dv = i32((CASE / 24u) % 4u);
 let d = normalize(vec3(1.0, -0.5, 0.2)); let v = vec4(1u, 0u, 0u, 0u);
 let s = rcSolidFace(c, n, v, f, d); vf(s.rgb); word(s.bands); effects();
 var h: MsHit; h.c = c; h.n = n; h.kind = select(KIND_STAMPED, KIND_TERRAIN, (CASE & 256u) != 0u);
 EVENTS = 0u; CALLS = 0u;
 let ms = msShade(h, v, f, d); vf(ms.rgb); word(ms.bands); effects();
}

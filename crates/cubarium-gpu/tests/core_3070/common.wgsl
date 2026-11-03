// Test-only controlled dependencies. Target function bodies are extracted verbatim.
const W = 32; const H = 8; const D = 8; const S = 4; const RISE = 4;
const MAX_STEPS = 1024; const SUN_MARCH = 16;
const BIT_SOLID = 1u; const BIT_DRAWN = 2u; const BIT_SUN = 4u; const BIT_WATER = 8u;
const KIND_SKY = 0u; const KIND_TERRAIN = 1u; const KIND_STAMPED = 2u;
const LOG = 1; const TRUNK = 2; const CROWN = 3; const CROWN_HEART = 4; const ANIMAL_INTERIM = 5;
const SKY_DEPTH = 1e30; const WALL = -1e20;
const WM_LIT = 0u; const WM_FLAT = 1u; const WM_FALLING = 2u; const WM_SMOOTH = 3u;
const SL_FLAT = 0u; const SL_NO_EDGES = 1u; const SL_SMOOTH = 2u; const SL_SHEET = 3u;
const STREAM_ISO = 0.5;
const TEX_TURF_SIDE = 9; const EMIT_VINES = 1u << 20u;
struct Uniforms {
 sunK: vec4<f32>, roofK: vec4<f32>, shadeA: vec4<f32>, shadeB: vec4<f32>,
 knobs: vec4<f32>, waterK: vec4<f32>, waterSurfaceC: vec4<f32>, waterDeepC: vec4<f32>,
 waterL: vec4<f32>, fogK: vec4<f32>, view: vec4<i32>,
}
struct Camera {
 origin: vec4<f32>, originX: vec4<f32>, originY: vec4<f32>, dir: vec4<f32>,
 dirX: vec4<f32>, dirY: vec4<f32>, fwd: vec4<f32>, haze: vec4<f32>,
}
var<private> u: Uniforms; var<private> cam: Camera;
var<private> CASE: u32; var<private> CALLS: u32; var<private> EVENTS: u32;
var<private> TOP: i32; var<private> WRAP_Z: bool; var<private> SKIP: bool;
var<private> WATER_ON: bool; var<private> STAMPED: bool; var<private> PLANTS_PASSED: bool;
var<private> SHADOWS: bool; var<private> LIT: bool; var<private> EDGE_MODE: u32;
var<private> RC_SEEN: u32; var<private> RC_STEPS: u32; var<private> RC_WSTEPS: u32;
var<private> RC_DEPTH: f32; var<private> RC_TLAS: u32; var<private> RC_TLAS_MARCH: u32;
var<private> RC_XHITS: u32; var<private> RC_MIRROR_END: vec4<f32>; var<private> RC_EMIT: vec3<f32>;
var<private> row: array<u32, 128>; var<private> pos: u32;
@group(0) @binding(0) var<storage, read_write> results: array<array<u32, 128>>;
fn word(v: u32) { row[pos] = v; pos++; }
fn fi(v: f32) { word(bitcast<u32>(v)); }
fn vi(v: vec3<i32>) { word(bitcast<u32>(v.x)); word(bitcast<u32>(v.y)); word(bitcast<u32>(v.z)); }
fn vf(v: vec3<f32>) { fi(v.x); fi(v.y); fi(v.z); }
fn vu(v: vec4<u32>) { word(v.x); word(v.y); word(v.z); word(v.w); }
fn face(f: RcFace) { vi(f.U); vi(f.V); word(u32(f.du)); word(u32(f.dv)); word(u32(f.k)); vf(f.pc); }
fn probe(p: Probe) { word(p.kind); vi(p.c); vi(p.n); vu(p.v); fi(p.t); vf(p.o); vf(p.d); face(p.f); }
fn terms(t: RcTerms) {
 vf(t.ratio); vf(t.refl); fi(t.f); fi(t.ring); fi(t.foam); fi(t.glint); fi(t.hz); fi(t.streak);
 vf(t.mo); vf(t.mn); fi(t.mclamp); fi(t.mdepth); fi(t.film);
}
fn effects() {
 word(CALLS); word(EVENTS); word(RC_SEEN); word(RC_STEPS); word(RC_WSTEPS); fi(RC_DEPTH);
 word(RC_TLAS); word(RC_TLAS_MARCH); word(RC_XHITS);
 vf(RC_MIRROR_END.xyz); fi(RC_MIRROR_END.w);
 word(u32(STAMPED)); word(u32(PLANTS_PASSED)); word(u32(WATER_ON));
}
fn init(i: u32) {
 CASE = i; TOP = H; WRAP_Z = (i & 1u) != 0u; SKIP = (i & 2u) != 0u;
 WATER_ON = (i & 4u) != 0u; STAMPED = (i & 8u) != 0u; PLANTS_PASSED = (i & 16u) != 0u;
 SHADOWS = (i & 32u) != 0u; LIT = (i & 64u) != 0u; EDGE_MODE = (i >> 7u) % 3u;
 RC_SEEN = select(0u, 15u, (i & 256u) != 0u); RC_DEPTH = -71.0;
 RC_MIRROR_END = vec4(-10.0, -20.0, -30.0, -40.0);
 u.sunK = vec4(0.0, 1.0, 0.0, 0.0);
 u.roofK = vec4(0.0, 0.0, 0.02, 0.0);
 u.shadeA = vec4(0.8, 0.6, 0.4, 0.2); u.shadeB = vec4(0.7, 0.3, 0.6, 0.0);
 u.knobs.y = 0.5; u.waterK = vec4(0.6, 0.75, 0.0, 0.0);
 u.waterSurfaceC = vec4(0.2, 0.5, 0.75, 0.0); u.waterDeepC = vec4(0.05, 0.1, 0.2, 0.0);
 u.waterL = vec4(0.4, 0.0, 0.0, 12.0); u.fogK.w = 2.0;
 cam.origin = vec4(1.5, 3.5, 3.5, 0.0); cam.dir = vec4(1.0, 0.0, 0.0, 0.0);
 cam.originY.w = 16.0; cam.fwd = vec4(1.0, 0.0, 0.0, 0.0);
}
fn wrapX(x: i32) -> i32 { return (x % W + W) % W; }
fn wrapZ(z: i32) -> i32 { return select(z, (z % D + D) % D, WRAP_Z); }
fn offZ(z: i32) -> bool { return !WRAP_Z && (z < 0 || z >= D); }
fn partOf(v: vec4<u32>) -> i32 { return i32(v.z); }
fn solidV(v: vec4<u32>) -> bool { return v.x != 0u; }
fn softMark(v: vec4<u32>) -> bool { return (v.w & 1u) != 0u; }
fn cordCell(v: vec4<u32>) -> bool { return (v.w & 2u) != 0u; }
fn crownLets(v: vec4<u32>, c: vec3<i32>) -> bool { return (CASE & 512u) != 0u; }
fn at(x: i32, y: i32, z: i32) -> vec4<u32> {
 CALLS++;
 // Empty, solid, partial foliage, opaque parts and wet cells, with later cells
 // distinct from the first hit. Coordinates wrap only as production does.
 let k = (u32(wrapX(x) + 3 * y + 5 * wrapZ(z)) + (CASE >> 4u)) % 11u;
 return vec4(select(0u, 1u, k == 0u || y < 0), select(0u, 128u + (CASE % 128u), k >= 6u),
             k % 6u, (CASE >> 2u) & 3u);
}
fn solidAt(x: i32, y: i32, z: i32) -> bool { return solidV(at(x, y, z)); }
fn freeQ(x: i32, y: i32, z: i32) -> i32 { return i32(at(x, y, z).g); }
fn freeOfQ(q: i32) -> f32 { return f32(q) * f32(q) / (255.0 * 255.0); }
fn fillPxQ(q: i32) -> i32 { return clamp(i32(ceil(freeOfQ(q) * f32(S))), 0, S); }
fn fillPxAt(x: i32, y: i32, z: i32) -> i32 { return fillPxQ(freeQ(x, y, z)); }
fn plantSize(x: i32, y: i32, z: i32) -> f32 { return f32((CASE >> 3u) % 5u) * 0.25; }
fn figureShades(p: vec3<f32>) -> bool { return (CASE & 1024u) != 0u; }
fn drawnCell(p: i32) -> bool { return p > 0; }
fn rcPassed(v: vec4<u32>) -> bool { return PLANTS_PASSED && v.z == 2u; }
fn rcEye() -> vec3<f32> { return cam.origin.xyz; }
fn rcGroundExit(o: vec3<f32>, d: vec3<f32>, eye: vec3<f32>, reach: f32) -> f32 { return reach; }
// textureLoad accesses only are redirected to these deterministic resources;
// the function bodies and all control-flow statements remain verbatim.
fn brick(level: i32, c: vec3<i32>) -> vec4<u32> {
 let k = (u32(abs(c.x + c.y + c.z)) + (CASE >> 1u)) % 4u;
 return vec4(select(15u, select(0u, 8u, k == 1u), k < 2u));
}

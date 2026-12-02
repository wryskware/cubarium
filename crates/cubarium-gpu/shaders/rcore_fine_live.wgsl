// FINE-RIG Arm LIVE: the faces `rcore_fine_live_cs.wgsl` listed this frame, drawn into
// the figure pass's two layers as the fine pass draws its models (`rcore_fine.wgsl`, whose
// tables and light this copies): upright cubes of the instance's level voxel at their place on
// the world's lattice, each face flat in its mesh colour under today's figure light, the AO
// crease of its open plane, the haze. One indirect draw a lap in view and layer; a face whose
// job is not on that lap or in that layer is culled in the vertex stage.
//
// Composed after `voxel.wgsl`, `rcore.wgsl` (regrouped as the life passes' are) and
// `rcore_life.wgsl`.

struct LivePush {
    k: vec4<i32>,      // the figures' count before the fine ones, layer B (1) or A, the lap's bit, -
    lap: vec4<f32>,    // lap shift in xz, layer screen origin in yw
}
var<immediate> lv: LivePush;

struct LiveJob {
    r0: vec4<f32>,
    r1: vec4<f32>,
    r2: vec4<f32>,
    origin: vec4<f32>, // the box's first corner in the world (voxels, its first lap); w: the voxel edge
    dims: vec4<u32>,
    mesh: vec4<u32>,
    k: vec4<u32>,      // -, -, layer B (bit 0) | laps in view << 1, figure (local)
    bone: vec4<u32>,
}

@group(1) @binding(0) var<storage, read> liveFaces: array<vec4<u32>>;
@group(1) @binding(1) var<storage, read> liveJobs: array<LiveJob>;

@group(3) @binding(16) var liveOccluder: texture_2d<f32>;

// `figure.wgsl`'s face tables (as `rcore_fine.wgsl`'s).
const LV_O = array(vec3(0.0, 0.0, 1.0), vec3(1.0, 0.0, 0.0), vec3(0.0, 0.0, 1.0), vec3(0.0, 1.0, 0.0), vec3(0.0, 0.0, 0.0), vec3(1.0, 0.0, 1.0));
const LV_U = array(vec3(0.0, 0.0, -1.0), vec3(0.0, 0.0, 1.0), vec3(1.0, 0.0, 0.0), vec3(1.0, 0.0, 0.0), vec3(1.0, 0.0, 0.0), vec3(-1.0, 0.0, 0.0));
const LV_V = array(vec3(0.0, 1.0, 0.0), vec3(0.0, 1.0, 0.0), vec3(0.0, 0.0, -1.0), vec3(0.0, 0.0, 1.0), vec3(0.0, 1.0, 0.0), vec3(0.0, 1.0, 0.0));
const LV_N = array(vec3(-1.0, 0.0, 0.0), vec3(1.0, 0.0, 0.0), vec3(0.0, -1.0, 0.0), vec3(0.0, 1.0, 0.0), vec3(0.0, 0.0, -1.0), vec3(0.0, 0.0, 1.0));
const LV_CORNER = array(vec2(0.0, 0.0), vec2(1.0, 0.0), vec2(1.0, 1.0), vec2(0.0, 0.0), vec2(1.0, 1.0), vec2(0.0, 1.0));
const LV_CREASE = 4;
// `rcore_fine.wgsl`'s `FINE_LIFT`.
const LIVE_LIFT = 1.0;

struct LiveV {
    @builtin(position) position: vec4<f32>,
    @location(0) vWorld: vec3<f32>,
    @location(1) @interpolate(perspective, centroid) vFace: vec2<f32>,
    // Colour (sRGB), crease mask, face, figure id (1-based, in the composite's numbering).
    @location(2) @interpolate(flat) vInfo: vec4<u32>,
    @location(3) @interpolate(flat) vN: vec3<f32>,
}

fn liveCull() -> LiveV {
    var out: LiveV;
    out.position = vec4(2.0, -2.0, 2.0, 1.0);
    out.vWorld = vec3(0.0);
    out.vFace = vec2(0.0);
    out.vInfo = vec4(0u);
    out.vN = vec3(0.0, 1.0, 0.0);
    return out;
}

@vertex
fn rcLiveVert(@builtin(vertex_index) vertexIndex: u32) -> LiveV {
    let w = liveFaces[vertexIndex / 6u];
    let job = liveJobs[w.y >> 11u];
    if ((job.k.z & 1u) != u32(lv.k.y) || ((job.k.z >> 1u) & u32(lv.k.z)) == 0u) { return liveCull(); }
    let face = w.y & 7u;
    let c = vec3(f32(w.x & 1023u), f32((w.x >> 10u) & 1023u), f32((w.x >> 20u) & 1023u));
    let size = job.origin.w;
    let base = job.origin.xyz + vec3(lv.lap.x, 0.0, lv.lap.z);
    let n = LV_N[face];
    let mid = base + (c + LV_O[face] + 0.5 * (LV_U[face] + LV_V[face])) * size;
    if (!lifeFacing(n, mid)) { return liveCull(); }
    let ab = LV_CORNER[vertexIndex % 6u];
    let q = base + (c + LV_O[face] + ab.x * LV_U[face] + ab.y * LV_V[face]) * size;
    var out: LiveV;
    out.position = life.viewProj * vec4(q, 1.0);
    out.vWorld = q;
    out.vFace = vec2(ab.x, 1.0 - ab.y);
    out.vInfo = vec4(w.z, (w.y >> 3u) & 255u, face, u32(lv.k.x) + job.k.w + 1u);
    out.vN = n;
    return out;
}

fn liveLinear(c: f32) -> f32 {
    return select(pow((c + 0.055) / 1.055, 2.4), c / 12.92, c <= 0.04045);
}

// `rcore_fine.wgsl`'s `fineLit`.
fn liveLit(base: vec3<f32>, p: vec3<f32>, n: vec3<f32>, ao: f32) -> vec3<f32> {
    let c = vec3<i32>(floor(p + n * LIVE_LIFT));
    let ndl = max(dot(n, u.sunK.xyz), 0.0);
    var sun = 0.0;
    if (ndl > 0.0 && u.sunK.y > 0.0) {
        if (rcExtra[24] != 0u) { RC_FINE_SHIFT = -n * LIVE_LIFT; }
        sun = rcSun(p + n * LIVE_LIFT, c);
        RC_FINE_SHIFT = vec3(0.0);
    }
    let a = rcSky(c) * ao * canopyAt(c.x, c.z, i32(floor(p.y - n.y * 0.01)));
    return litBy(base, a, sun, ndl, glowAt(p + n * 0.5));
}

struct LiveOut {
    @location(0) colour: vec4<f32>,
    @location(1) fig: u32,
    @location(2) emit: vec4<f32>,
}

@fragment
fn rcLiveFrag(f: LiveV) -> LiveOut {
    rcSetup();
    let px = vec2<i32>(f.position.xy) + vec2<i32>(lv.lap.yw);
    if (lifeDepth(f.vWorld) > lifeOccluder(textureLoad(liveOccluder, px, 0)) + life.k.y) { discard; }
    let s = vec3(f32(f.vInfo.x & 255u), f32((f.vInfo.x >> 8u) & 255u), f32((f.vInfo.x >> 16u) & 255u)) / 255.0;
    let base = vec3(liveLinear(s.x), liveLinear(s.y), liveLinear(s.z));
    let du = clamp(i32(floor(f.vFace.x * f32(LV_CREASE))), 0, LV_CREASE - 1);
    let dv = clamp(i32(floor(f.vFace.y * f32(LV_CREASE))), 0, LV_CREASE - 1);
    let ao = modelCrease(f.vInfo.y, du, dv, vec2(LV_CREASE, LV_CREASE));
    RC_DEPTH = lifeDepth(f.vWorld);
    let hz = rcHaze(f.vWorld.z);
    var out: LiveOut;
    out.fig = f.vInfo.w;
    out.emit = vec4(0.0);
    out.colour = vec4(hazed(liveLit(base, f.vWorld, normalize(f.vN), ao), hz), 1.0);
    return out;
}

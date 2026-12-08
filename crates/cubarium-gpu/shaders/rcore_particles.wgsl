// PARTICLE-CORE (RENDER-FX-PLAN slice P1, `design/render-particles-2026-10-21.md` §3): the free
// camera's particles, one instanced draw of soft quads between `atmos` and the bloom, over `lit`
// and `bloom_src`, one premultiplied-over blend (a light writes zero coverage with its radiance;
// a particle's coverage attenuates the bloom source under it).
//
// The CPU works every particle out (`render_core/particles.rs`), lap copies included, sorted back
// to front; this pass projects them, tests them against the scene's front depth and the water's
// (`min`, linear view depth along the camera's axis) over a 5-tap cross (coverage-aware, its error
// in `render_core/particles.rs`), fades them softly in front of it, below an active slicer cut and
// near the eye, and takes the haze and the ground fog to each particle's own depth.
//
// Composed after `rcore.wgsl` and `rcore_sky.wgsl` (the core's module): the same world inputs,
// camera and fog. Bindings 40-42 of group 2 are this pass's own; group 1 is the core's camera.

struct PartCam {
    vp: mat4x4<f32>,     // world to clip (wgpu); z is set per vertex
    size: vec4<f32>,     // picture width, height, px; x: perspective (1) or parallel rays (0)
    knobs: vec4<f32>,    // soft_vox, max_px, near_vox, cut band (voxels)
    cut: vec4<f32>,      // x: cut active (1) or not; y: the visible top (cells at y >= it hidden);
                         // z: radians a pixel (perspective); w: voxels a pixel (parallel)
    right: vec4<f32>,    // the picture's right, unit (world)
    up: vec4<f32>,       // the picture's up, unit (world)
}

struct PInst {
    pos: vec4<f32>,      // world voxels (this lap's copy), radius voxels
    rgb: vec4<f32>,      // premultiplied radiance; coverage
    bloom: vec4<f32>,    // premultiplied light to the bloom; voxels behind the front surface it
                         // is still drawn within (RS-DRAW: a swarm's dot on its crown's leaves)
}

@group(2) @binding(11) var pSurface: texture_2d<u32>;
@group(2) @binding(40) var<uniform> pc: PartCam;
@group(2) @binding(41) var<storage, read> pInst: array<PInst>;
@group(2) @binding(42) var pWater: texture_2d<f32>;

struct PVary {
    @builtin(position) pos: vec4<f32>,
    @location(0) local: vec2<f32>,                     // in drawn radii from the centre
    @location(1) @interpolate(flat) centre: vec4<f32>, // world centre; drawn radius, voxels
    @location(2) @interpolate(flat) rgb: vec4<f32>,    // premultiplied radiance; coverage (amplitude in)
    @location(3) @interpolate(flat) bloom: vec4<f32>,
}

const P_CORNERS = array<vec2<f32>, 6>(
    vec2(-1.0, -1.0), vec2(1.0, -1.0), vec2(-1.0, 1.0),
    vec2(-1.0, 1.0), vec2(1.0, -1.0), vec2(1.0, 1.0),
);

fn pDead() -> PVary {
    var o: PVary;
    o.pos = vec4(2.0, 2.0, 2.0, 1.0);
    o.local = vec2(0.0);
    o.centre = vec4(0.0);
    o.rgb = vec4(0.0);
    o.bloom = vec4(0.0);
    return o;
}

// Voxels a pixel spans at view depth z.
fn pVpp(z: f32) -> f32 {
    if (pc.size.z > 0.5) { return max(z, 1e-3) * pc.cut.z; }
    return pc.cut.w;
}

@vertex
fn rpVert(@builtin(vertex_index) vi: u32, @builtin(instance_index) ii: u32) -> PVary {
    let p = pInst[ii];
    // HORIZON: drawn lower by the bend, as the terrain is (`CoreCam::bend`).
    var clip = pc.vp * vec4(p.pos.xyz, 1.0) - rcBendDrop(cam.bend, p.pos.xyz) * pc.vp[1];
    if (clip.w <= 1e-4) { return pDead(); }
    let z = dot(rcBent(p.pos.xyz) - cam.origin.xyz, cam.fwd.xyz);
    let vpp = pVpp(z);
    // Coverage is conserved under a pixel: drawn at least a pixel in radius, its amplitude the
    // true area over the drawn (the cone's integral is pi R^2 / 3 either way).
    let rpx = p.pos.w / vpp;
    let drawn = clamp(rpx, 1.0, pc.knobs.y);
    var amp = 1.0;
    if (rpx < drawn) { amp = (rpx * rpx) / (drawn * drawn); }
    let c = P_CORNERS[vi % 6u];
    // The quad reaches half a pixel past the cone's edge.
    let half = drawn + 0.5;
    clip.x += c.x * half * 2.0 / pc.size.x * clip.w;
    clip.y += c.y * half * 2.0 / pc.size.y * clip.w;
    clip.z = 0.5 * clip.w;
    var o: PVary;
    o.pos = clip;
    o.local = c * half / drawn;
    o.centre = vec4(p.pos.xyz, drawn * vpp);
    o.rgb = vec4(p.rgb.rgb * amp, p.rgb.a * amp);
    o.bloom = vec4(p.bloom.rgb * amp, p.bloom.w);
    return o;
}

// The front depth at pixel q: the scene's (`surface.z`) or the water's entry, the nearer.
fn pFront(q: vec2<i32>) -> f32 {
    let size = vec2<i32>(pc.size.xy);
    let c = rcScenePixel(clamp(q, vec2(0), size - 1), vec2u(size), textureDimensions(pSurface), vec2f(pc.right.w, pc.up.w));
    let s = bitcast<f32>(textureLoad(pSurface, c, 0).z);
    let w = textureLoad(pWater, c, 0).r;
    return min(s, w);
}

struct POut {
    @location(0) lit: vec4<f32>,
    @location(1) bloom: vec4<f32>,
}

// Base haze is ring-only; torus particles use the shared optical fade below.
fn pHaze(wp: vec3<f32>, z: f32) -> f32 {
    if (HAZE_ON && !WRAP_Z) {
        return select(hazeAt(wp.z), hazeAt(z - cam.haze.x), cam.haze.y > 0.5);
    }
    return 0.0;
}

@fragment
fn rpFrag(v: PVary) -> POut {
    rcSetup();
    var out: POut;
    out.lit = vec4(0.0);
    out.bloom = vec4(0.0);
    let r = length(v.local);
    let cone = max(1.0 - r, 0.0);
    if (cone <= 0.0) { discard; }
    let q = v.pos.xy;
    let o = cam.origin.xyz + q.x * cam.originX.xyz + q.y * cam.originY.xyz;
    let d = normalize(cam.dir.xyz + q.x * cam.dirX.xyz + q.y * cam.dirY.xyz);
    // HORIZON: the drawn centre's depth, as the surface's it is tested against.
    let z = dot(rcBent(v.centre.xyz) - o, cam.fwd.xyz);
    if (z <= 0.0) { discard; }
    // Visibility over a cross: the pixel's own test, half; each edge neighbour's, an eighth.
    let px = vec2<i32>(q);
    let soft = max(pc.knobs.x, 1e-3);
    // RS-DRAW: a swarm's dot within its reach behind the front surface is drawn on it.
    let zt = z - max(v.bloom.w, 0.0);
    var vis = 0.5 * clamp((pFront(px) - zt) / soft, 0.0, 1.0);
    vis += 0.125 * clamp((pFront(px + vec2(1, 0)) - zt) / soft, 0.0, 1.0);
    vis += 0.125 * clamp((pFront(px - vec2(1, 0)) - zt) / soft, 0.0, 1.0);
    vis += 0.125 * clamp((pFront(px + vec2(0, 1)) - zt) / soft, 0.0, 1.0);
    vis += 0.125 * clamp((pFront(px - vec2(0, 1)) - zt) / soft, 0.0, 1.0);
    var k = cone * vis;
    // The slicer: faded in a band below an active cut, at this fragment's place on the quad.
    let wp = v.centre.xyz + (v.local.x * pc.right.xyz + v.local.y * pc.up.xyz) * v.centre.w;
    if (pc.cut.x > 0.5) {
        k *= clamp((pc.cut.y - wp.y) / max(pc.knobs.w, 1e-3), 0.0, 1.0);
    }
    if (pc.size.z > 0.5) {
        k *= smoothstep(0.5 * pc.knobs.z, pc.knobs.z, z);
    }
    if (k <= 0.0) { discard; }
    // The haze and the ground fog from the eye to the particle.
    let h = pHaze(wp, z);
    let a = v.rgb.a * k;
    var rgb = (v.rgb.rgb * (1.0 - h) + u.hazeC.rgb * (h * v.rgb.a)) * k;
    var bloom = v.bloom.rgb * (k * (1.0 - h));
    if (!VOLUMETRIC && u.fogK.x > 0.0) {
        let strip = skStrip(o, d);
        let tb = min(strip.y, z / max(dot(d, cam.fwd.xyz), 1e-4));
        if (tb > strip.x) {
            let tr = exp(-skFogDepth(o, d, strip.x, tb));
            let fl = u.fogC.rgb + u.rainC.w * u.dayL.y * u.sunLean.rgb;
            rgb = rgb * tr + fl * ((1.0 - tr) * a);
            bloom *= tr;
        }
    }
    // Particles follow atmos: optical coverage fades their premultiplied colour,
    // coverage and emission together, revealing that pixel's already composed sky and
    // foreground weather without laying a second sky-colour veil over the rain.
    let keep = 1.0 - rcFullHaze(z);
    out.lit = vec4(rgb * keep, a * keep);
    out.bloom = vec4(bloom * keep, a * keep);
    return out;
}

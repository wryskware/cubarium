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

const P_SHAPE_DISC = 0u;
const P_SHAPE_SQUARE = 1u;
const P_SHAPE_CUBE = 2u;
const P_SHAPE_CUBE_SUBPX = 3u;

struct PInst {
    pos: vec4<f32>,      // world voxels (this lap's copy), radius voxels
    rgb: vec4<f32>,      // premultiplied radiance; coverage
    bloom: vec4<f32>,    // premultiplied light to the bloom; voxels behind the front surface it
                         // is still drawn within (RS-DRAW: a swarm's dot on its crown's leaves)
    shape: vec4<u32>,    // RIMLING-SHAPE: x: 0 disc, 1 square, 2 cube; y, z, w: 0
}

@group(2) @binding(11) var pSurface: texture_2d<u32>;
@group(2) @binding(40) var<uniform> pc: PartCam;
@group(2) @binding(41) var<storage, read> pInst: array<PInst>;
@group(2) @binding(42) var pWater: texture_2d<f32>;

struct PVary {
    @builtin(position) pos: vec4<f32>,
    @location(0) local: vec2<f32>,                     // in drawn radii / half-edges from the centre
    @location(1) @interpolate(flat) centre: vec4<f32>, // world centre; drawn radius / half-edge, voxels
    @location(2) @interpolate(flat) rgb: vec4<f32>,    // premultiplied radiance; coverage (amplitude in)
    @location(3) @interpolate(flat) bloom: vec4<f32>,
    @location(4) @interpolate(flat) shape: u32,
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
    o.shape = P_SHAPE_DISC;
    return o;
}

// Voxels a pixel spans at view depth z.
fn pVpp(z: f32) -> f32 {
    if (pc.size.z > 0.5) { return max(z, 1e-3) * pc.cut.z; }
    return pc.cut.w;
}

// Half-width in pixels of the billboard quad covering a cube of half-edge `h_px` (`h_vox` voxels)
// at view depth `z` and clip NDC `ndc` (bounding-sphere radius = sqrt(3) * half-edge, widened for
// perspective off-axis foreshortening or parallel oblique shear).
fn pCubeProjPx(h_px: f32, h_vox: f32, z: f32, ndc: vec2<f32>) -> f32 {
    let r_px = 1.7320508 * h_px;
    if (pc.size.z <= 0.5) {
        let ax = (abs(pc.vp[0].x) + abs(pc.vp[1].x) + abs(pc.vp[2].x)) * h_vox * 0.5 * pc.size.x;
        let ay = (abs(pc.vp[0].y) + abs(pc.vp[1].y) + abs(pc.vp[2].y)) * h_vox * 0.5 * pc.size.y;
        return max(r_px, max(ax, ay));
    }
    let r_vox = 1.7320508 * h_vox;
    let tx = ndc.x * (0.5 * pc.size.x * pc.cut.z);
    let ty = ndc.y * (0.5 * pc.size.y * pc.cut.z);
    let off_axis = sqrt(1.0 + max(tx * tx, ty * ty));
    let persp = z / max(z - r_vox, 1e-3);
    return min(r_px * off_axis * persp, max(pc.size.x, pc.size.y));
}

@vertex
fn rpVert(@builtin(vertex_index) vi: u32, @builtin(instance_index) ii: u32) -> PVary {
    let p = pInst[ii];
    let shape = p.shape.x;
    // HORIZON: drawn lower by the bend, as the terrain is (`CoreCam::bend`).
    var clip = pc.vp * vec4(p.pos.xyz, 1.0) - rcBendDrop(cam.bend, p.pos.xyz) * pc.vp[1];
    if (clip.w <= 1e-4 || (shape != P_SHAPE_DISC && p.pos.w <= 0.0)) { return pDead(); }
    let z = dot(rcBent(p.pos.xyz) - cam.origin.xyz, cam.fwd.xyz);
    let vpp = pVpp(z);
    let rpx = p.pos.w / vpp;
    let c = P_CORNERS[vi % 6u];
    var drawn = clamp(rpx, 1.0, pc.knobs.y);
    var amp = 1.0;
    var half = drawn + 0.5;
    var out_shape = shape;
    if (shape == P_SHAPE_DISC) {
        // Coverage is conserved under a pixel: drawn at least a pixel in radius, its amplitude the
        // true area over the drawn (the cone's integral is pi R^2 / 3 either way).
        if (rpx < drawn) { amp = (rpx * rpx) / (drawn * drawn); }
    } else if (shape == P_SHAPE_SQUARE) {
        // Hard, opaque camera-facing square: under a pixel, one full pixel at full opacity.
        drawn = clamp(rpx, 0.5, pc.knobs.y);
        half = drawn;
    } else {
        // Hard, opaque axis-aligned cube: under a pixel (edge = 2 * rpx <= 1), one full pixel at
        // full opacity; otherwise a billboard covering the cube's projection plus half a pixel.
        if (rpx <= 0.5) {
            drawn = 0.5;
            half = 0.5;
            out_shape = P_SHAPE_CUBE_SUBPX;
        } else {
            drawn = min(rpx, pc.knobs.y);
            half = pCubeProjPx(drawn, drawn * vpp, z, clip.xy / clip.w) + 0.5;
        }
    }
    clip.x += c.x * half * 2.0 / pc.size.x * clip.w;
    clip.y += c.y * half * 2.0 / pc.size.y * clip.w;
    clip.z = 0.5 * clip.w;
    var o: PVary;
    o.pos = clip;
    o.local = c * half / drawn;
    o.centre = vec4(p.pos.xyz, drawn * vpp);
    o.rgb = vec4(p.rgb.rgb * amp, p.rgb.a * amp);
    o.bloom = vec4(p.bloom.rgb * amp, p.bloom.w);
    o.shape = out_shape;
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

// Fixed voxel-art face factors for a cube dot: top 1.0, +-z sides 0.82, +-x sides 0.70, bottom 0.55.
fn pCubeYShade(dy: f32) -> f32 {
    return select(1.0, 0.55, dy > 0.0);
}

// Projected visible-face shade along ray direction `d`, for a sub-pixel cube drawn as one pixel.
fn pCubeVisShade(d: vec3<f32>) -> f32 {
    let a = abs(d);
    return (a.x * 0.70 + a.y * pCubeYShade(d.y) + a.z * 0.82) / max(a.x + a.y + a.z, 1e-6);
}

// Ray `(o, d)` against axis-aligned box `[bc - h, bc + h]`: face factor (> 0) on hit, -1 on miss.
fn pCubeHitShade(o: vec3<f32>, d: vec3<f32>, bc: vec3<f32>, h: f32) -> f32 {
    let sd = select(d, select(vec3(1e-8), vec3(-1e-8), d < vec3(0.0)), abs(d) < vec3(1e-8));
    let inv = 1.0 / sd;
    let rel = o - bc;
    let t_lo = (-vec3(h) - rel) * inv;
    let t_hi = (vec3(h) - rel) * inv;
    let tmin3 = min(t_lo, t_hi);
    let tmax3 = max(t_lo, t_hi);
    let t0 = max(max(tmin3.x, tmin3.y), tmin3.z);
    let t1 = min(min(tmax3.x, tmax3.y), tmax3.z);
    var shade = -1.0;
    if (t1 >= max(t0, 0.0)) {
        if (t0 < 0.0) {
            shade = pCubeVisShade(d);
        } else if (tmin3.y >= tmin3.x && tmin3.y >= tmin3.z) {
            shade = pCubeYShade(d.y);
        } else if (tmin3.z >= tmin3.x) {
            shade = 0.82;
        } else {
            shade = 0.70;
        }
    }
    return shade;
}

@fragment
fn rpFrag(v: PVary) -> POut {
    rcSetup();
    var out: POut;
    out.lit = vec4(0.0);
    out.bloom = vec4(0.0);
    let q = v.pos.xy;
    let o = cam.origin.xyz + q.x * cam.originX.xyz + q.y * cam.originY.xyz;
    let d = normalize(cam.dir.xyz + q.x * cam.dirX.xyz + q.y * cam.dirY.xyz);
    let bc = rcBent(v.centre.xyz);
    // HORIZON: the drawn centre's depth, as the surface's it is tested against.
    let z = dot(bc - o, cam.fwd.xyz);
    if (z <= 0.0) { discard; }
    var profile = 1.0;
    var shade = 1.0;
    if (v.shape == P_SHAPE_DISC) {
        let r = length(v.local);
        profile = max(1.0 - r, 0.0);
        if (profile <= 0.0) { discard; }
    } else if (v.shape == P_SHAPE_CUBE) {
        shade = pCubeHitShade(o, d, bc, v.centre.w);
        if (shade < 0.0) {
            // Between 1 and sqrt(2) pixels across, a rotated cube on a pixel corner can sit
            // between the four surrounding pixel centres: keep its one top-left centre pixel.
            let h_px = v.centre.w / pVpp(z);
            let dx = v.local.x * h_px;
            let dy = v.local.y * h_px;
            if (h_px < 0.72 && dx >= -0.5 && dx < 0.5 && dy <= 0.5 && dy > -0.5) {
                shade = pCubeVisShade(d);
            } else {
                discard;
            }
        }
    } else if (v.shape == P_SHAPE_CUBE_SUBPX) {
        shade = pCubeVisShade(d);
    }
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
    var k = profile * vis;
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
    let base_rgb = v.rgb.rgb * shade;
    var rgb = (base_rgb * (1.0 - h) + u.hazeC.rgb * (h * v.rgb.a)) * k;
    var bloom = v.bloom.rgb * (k * (1.0 - h));
    if (!VOLUMETRIC && u.fogK.x > 0.0) {
        let strip = skStrip(o, d);
        let tb = min(strip.y, z / max(dot(d, cam.fwd.xyz), 1e-4));
        if (tb > strip.x) {
            let tr = exp(-skFogDepth(o, d, strip.x, tb));
            let fl = u.fogC.rgb + u.rainC.w * sunInAirC();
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

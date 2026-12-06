// WATER-RASTER (2026-10-20, `design/render-architecture-2026-10-20.md` §1.3): the water's
// surfaces rastered into a visibility layer of their own, as the terrain's are
// (`mesh_raster.wgsl`), so water edges take the raster's coverage and each pixel's water is
// walked from where the raster met it rather than from the camera.
//
// The quads come from the GPU (`rcore_water_pass.wgsl`'s build, rebuilt for the chunks of
// 16 x 16 columns the water changed in): every face of RC-WATER's water volume open to air (each wet open cell a
// box from its floor to its fill rows, or as the falling-water look draws it), one quad a cell
// face, pulled from a storage buffer by the vertex index. Drawn into a multisampled visibility
// image depth-tested against the terrain: the mesh primary's own depth buffer, or (the ray
// primary) a fresh one with each fragment behind the core's view depth dropped.
//
// The visibility texel (rgba16uint on both rings and tori, a sample), as the terrain's:
//   x, y: the cell, x | y << 12 | z << 21 on a ring (x on the ring's first lap), or on a torus
//         (WRAP_Z, TORUS-VIS) x (10b) | y (8b) << 10 | z (10b) << 18 | (slot >> 8) << 28, low and high halves
//   z:    where on the face, 1/256 voxel: along axis (a+1)%3 | along (a+2)%3 << 8 (a: the
//         normal's axis)
//   w:    1 (met water; 0 none) | k << 1 (the core's face numbering) | (rows - 1) << 4 (a top
//         face's height in its cell, rows of S) | (lap + 128) << 8; on a torus bits 8..15 hold
//         the low 8 bits of the laps' 12-bit slot (`rcLapsOf`) and `cell` bits 28..31 the high 4
// Depth is reversed (1 near, 0 far).

struct RasterCam {
    vp: mat4x4<f32>,     // the core's view-projection (`CoreView::view_proj`, z 0..1)
    info: vec4<f32>,     // ring width; visible top; height; depth (voxels)
    bend: vec4<f32>,     // HORIZON: the focus's x and z, k, the flat radius (`horizon::Bend::row`)
}
@group(0) @binding(0) var<uniform> rc: RasterCam;

struct Lap {
    lap: vec4<f32>,      // x: which copy of the ring, whole laps of x; on a torus y: whole laps
                         // of z, z: the pair's slot (`mesh_core::Laps::slot`)
}
@group(1) @binding(0) var<uniform> lapU: Lap;

// The builder's quads (a pool of chunk ranges, each chunk a draw whose first vertex is its
// range's: six vertices a quad). A quad: the cell (x | y << 12 | z << 21) and
// k | lo << 3 | hi << 8 (its rows of S: a side's span over the cell's floor, a top's height).
@group(2) @binding(0) var<storage, read> wq: array<vec2<u32>>;
// The ray primary's view depth (voxels): water behind it is hidden.
@group(2) @binding(1) var coreDepth: texture_2d<f32>;
struct WaterK {
    row: vec4<f32>,      // the core's view depth of world point p: dot(xyz, p) + w
    k: vec4<f32>,        // x: S (texels a voxel)
}
@group(2) @binding(2) var<uniform> wk: WaterK;

// The ray primary: test each fragment against the core's view depth.
override RAY_DEPTH: bool = false;
// WRAP-RENDER: the world wraps in z (a torus; `world.wgsl`'s, which this module does not import).
override WRAP_Z: bool = false;

struct WOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) @interpolate(perspective, sample) p: vec3<f32>,
    @location(1) @interpolate(flat) q: vec2<u32>,
}

fn mwCellOf(q: u32) -> vec3<f32> {
    return vec3<f32>(f32(q & 0xFFFu), f32((q >> 12u) & 0x1FFu), f32(q >> 21u));
}

@vertex
fn vs(@builtin(vertex_index) vi: u32) -> WOut {
    var o: WOut;
    o.p = vec3(0.0);
    o.q = vec2(0u);
    let qi = vi / 6u;
    // Past the pool (never drawn: a draw is what its range holds): a degenerate triangle.
    if (qi >= arrayLength(&wq)) {
        o.pos = vec4(0.0, 0.0, -2.0, 1.0);
        return o;
    }
    let q = wq[qi];
    var corners = array(vec2(0.0, 0.0), vec2(1.0, 0.0), vec2(1.0, 1.0), vec2(0.0, 0.0), vec2(1.0, 1.0), vec2(0.0, 1.0));
    let uv = corners[vi % 6u];
    var c = mwCellOf(q.x) + vec3(lapU.lap.x * rc.info.x, 0.0, 0.0);
    if (WRAP_Z) { c.z += lapU.lap.y * rc.info.w; }
    let s = wk.k.x;
    let lo = f32((q.y >> 3u) & 31u) / s;
    let hi = f32((q.y >> 8u) & 31u) / s;
    let y = mix(lo, hi, uv.y);
    var p: vec3<f32>;
    switch (q.y & 7u) {
        case 0u: { p = c + vec3(uv.x, y, 0.0); }
        case 1u: { p = c + vec3(uv.x, hi, uv.y); }
        case 2u: { p = c + vec3(uv.x, y, 1.0); }
        case 3u: { p = c + vec3(0.0, y, uv.x); }
        case 4u: { p = c + vec3(1.0, y, uv.x); }
        default: { p = c + vec3(uv.x, 0.0, uv.y); }
    }
    // HORIZON: drawn lower by the bend, as the terrain is (`mesh_raster.wgsl`'s `msBent`).
    let e = max(length(p.xz - rc.bend.xy) - rc.bend.w, 0.0);
    var clip = rc.vp * vec4(p, 1.0) - (rc.bend.z * e * e) * rc.vp[1];
    clip.z = clip.w - clip.z;
    o.pos = clip;
    o.p = p;
    o.q = q;
    return o;
}

fn mwNormal(k: u32) -> vec3<i32> {
    switch k {
        case 0u: { return vec3(0, 0, -1); }
        case 1u: { return vec3(0, 1, 0); }
        case 2u: { return vec3(0, 0, 1); }
        case 3u: { return vec3(-1, 0, 0); }
        case 4u: { return vec3(1, 0, 0); }
        default: { return vec3(0, -1, 0); }
    }
}

@fragment
fn fs(i: WOut) -> @location(0) vec4<u32> {
    if (RAY_DEPTH) {
        let cd = textureLoad(coreDepth, vec2<i32>(floor(i.pos.xy)), 0).r;
        if (dot(wk.row.xyz, i.p) + wk.row.w > cd + 1e-3) { discard; }
    }
    let k = i.q.y & 7u;
    let n = mwNormal(k);
    let a = select(select(2, 1, n.y != 0), 0, n.x != 0);
    let ua = (a + 1) % 3;
    let va = (a + 2) % 3;
    let lap = i32(lapU.lap.x);
    var origin = mwCellOf(i.q.x) + vec3(lapU.lap.x * rc.info.x, 0.0, 0.0);
    if (WRAP_Z) { origin.z += lapU.lap.y * rc.info.w; }
    let local = i.p - origin;
    let fu = clamp(local[ua], 0.0, 0.999);
    let fv = clamp(local[va], 0.0, 0.999);
    let at = u32(fu * 256.0) | (u32(fv * 256.0) << 8u);
    let rows = (i.q.y >> 8u) & 31u;
    let plane = select(0u, (max(rows, 1u) - 1u) & 15u, k == 1u);
    var cell = i.q.x;
    var lapBits = u32(lap + 128) << 8u;
    if (WRAP_Z) {
        let slot = u32(lapU.lap.z);
        cell = (i.q.x & 0x3FFu) | (((i.q.x >> 12u) & 0xFFu) << 10u) | (((i.q.x >> 21u) & 0x3FFu) << 18u) | ((slot >> 8u) << 28u);
        lapBits = (slot & 0xFFu) << 8u;
    }
    return vec4(cell & 0xFFFFu, cell >> 16u, at, 1u | (k << 1u) | (plane << 4u) | lapBits);
}

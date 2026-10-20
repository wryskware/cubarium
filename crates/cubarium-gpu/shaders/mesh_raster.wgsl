// MESH-BAKEOFF (Wrysk 2026-10-20): the free camera's primary visibility rasterised from the
// greedy chunk meshes (`mesh_core/mesher.rs`) instead of ray-marched (`rcore.wgsl`). Each
// sample (multisampled, 1, 4 or 8) stores which face texel it met, and `mesh_shade.wgsl`
// shades those texels with the core's own functions.
//
// The visibility texel (rgba16uint, a sample):
//   x, y: the cell, x | y << 12 | z << 21 (x on the ring's first lap), low and high halves
//   z:    where on the face, 1/256 voxel: along axis (a+1)%3 | along (a+2)%3 << 8 (a: the
//         normal's axis)
//   w:    1 (met terrain; 0 is sky) | k << 1 (the core's face numbering) | (lap + 128) << 8
// Depth is reversed (1 near, 0 far) for float precision over the long perspective rays.

struct RasterCam {
    vp: mat4x4<f32>,     // the core's view-projection (`CoreView::view_proj`, z 0..1)
    info: vec4<f32>,     // ring width; visible top; height; depth (voxels)
}
@group(0) @binding(0) var<uniform> rc: RasterCam;

struct Lap {
    lap: vec4<f32>,      // x: which copy of the ring, whole laps of x
}
@group(1) @binding(0) var<uniform> lapU: Lap;

// The slicer is on: drop the faces of cells at or above the visible top.
override SLICED: bool = false;

struct VOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) @interpolate(perspective, sample) p: vec3<f32>,
    @location(1) @interpolate(flat) k: u32,
}

@vertex
fn vs(@location(0) pos: vec3<f32>, @location(1) k: u32) -> VOut {
    var o: VOut;
    let p = pos + vec3(lapU.lap.x * rc.info.x, 0.0, 0.0);
    var c = rc.vp * vec4(p, 1.0);
    c.z = c.w - c.z;
    o.pos = c;
    o.p = p;
    o.k = k;
    return o;
}

fn msNormal(k: u32) -> vec3<i32> {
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
fn fs(i: VOut) -> @location(0) vec4<u32> {
    let n = msNormal(i.k);
    let a = select(select(2, 1, n.y != 0), 0, n.x != 0);
    let ua = (a + 1) % 3;
    let va = (a + 2) % 3;
    let W = i32(rc.info.x);
    let lap = i32(lapU.lap.x);
    var c = vec3<i32>(floor(i.p));
    c[a] = i32(round(i.p[a])) - select(0, 1, n[a] > 0);
    if (SLICED && c.y >= i32(rc.info.y)) { discard; }
    // A sample on a quad's outer edge stays in the quad's cells.
    let lo = vec3(lap * W, 0, 0);
    let hi = vec3(lap * W + W - 1, i32(rc.info.z) - 1, i32(rc.info.w) - 1);
    c = clamp(c, lo, hi);
    let fu = clamp(i.p[ua] - f32(c[ua]), 0.0, 0.999);
    let fv = clamp(i.p[va] - f32(c[va]), 0.0, 0.999);
    let cell = u32(c.x - lap * W) | (u32(c.y) << 12u) | (u32(c.z) << 21u);
    let at = u32(fu * 256.0) | (u32(fv * 256.0) << 8u);
    return vec4(cell & 0xFFFFu, cell >> 16u, at, 1u | (i.k << 1u) | (u32(lap + 128) << 8u));
}

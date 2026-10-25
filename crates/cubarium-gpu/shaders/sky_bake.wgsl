// SKY-PLANES (2026-10-20): the lit tier's sky plane baked on the GPU, byte for byte the CPU's
// (`crates/cubarium/src/sink/gpu/light.rs`, `sky_plane_until`, which stays the oracle and the
// fallback). Each plane cell is the 17-ray fan of `VoxelView::sky_visibility` from the foot of
// its cell, quantised to a byte.
//
// Nothing here is floating point. The CPU marches each ray by `t = k · 0.25` in f64 and floors
// the sample; the host (`light.rs`, `FanSteps`) found that for this world's shape every floored
// sample sits a fixed whole number of cells from its ray's origin cell, whatever the origin
// (checked over every origin coordinate the plane has; a shape where it does not hold bakes on
// the CPU), and hands those offsets over as `steps`. Which rays escape is then exact, and the
// byte for each set of escaping rays (`lut`, 2^17 of them) is the CPU's own f64 sum and
// rounding. The only step the CPU does not take is the stop above the highest solid row: a ray
// climbs every step, so from a sample above it every later one is above it too and the ray
// escapes either way.
//
// One invocation fills one u32 of the plane (four cells in plane order, `(z · h + y) · w + x`).
// Every loop is bounded: 17 rays of at most `rays[r].y` steps (8 · height at most) per cell.

struct Params {
    w: u32,
    h: u32,
    d: u32,
    top: i32,   // the highest solid row, -1 for none
    first: u32, // the first word this dispatch fills
    count: u32, // words this dispatch fills
    wrapZ: u32, // WRAP-RENDER: 1 on a torus (a sample past the depth wraps; CPU `ray_escapes_torus`)
    _b: u32,
}

@group(0) @binding(0) var<storage, read> solid: array<u32>;      // world order, a bit a cell
@group(0) @binding(1) var<storage, read> steps: array<vec4<i32>>; // (dx, dy, dz, 0) per step
@group(0) @binding(2) var<storage, read> rays: array<vec4<u32>>;  // (first step, steps, 0, 0)
@group(0) @binding(3) var<storage, read> lut: array<u32>;         // byte per escape mask, 4 a word
@group(0) @binding(4) var<storage, read_write> plane: array<u32>;
@group(0) @binding(5) var<uniform> p: Params;

fn isSolid(x: i32, y: u32, z: u32) -> bool {
    let w = i32(p.w);
    let xi = u32(((x % w) + w) % w);
    let i = (y * p.d + z) * p.w + xi;
    return ((solid[i >> 5u] >> (i & 31u)) & 1u) != 0u;
}

fn escapes(r: u32, x: i32, fy: i32, z: i32) -> bool {
    let s = rays[r];
    let h = i32(p.h);
    let d = i32(p.d);
    for (var k = 0u; k < s.y; k++) {
        let o = steps[s.x + k];
        let sy = fy + o.y;
        if (sy >= h) { return true; }
        var sz = z + o.z;
        if (sz < 0 || sz >= d) {
            if (p.wrapZ == 0u) { return true; }
            sz = ((sz % d) + d) % d;
        }
        if (sy > p.top) { return true; }
        if (isSolid(x + o.x, u32(sy), u32(sz))) { return false; }
    }
    return false;
}

fn cell(i: u32) -> u32 {
    let x = i % p.w;
    let y = (i / p.w) % p.h;
    let z = i / (p.w * p.h);
    if (isSolid(i32(x), y, z)) { return 0u; }
    let foot = i32(max(y, 1u) - 1u);
    if (p.top < 0 || foot >= p.top) { return 255u; }
    var mask = 0u;
    for (var r = 0u; r < 17u; r++) {
        if (escapes(r, i32(x), foot, i32(z))) { mask |= 1u << r; }
    }
    return (lut[mask >> 2u] >> ((mask & 3u) * 8u)) & 255u;
}

@compute @workgroup_size(64)
fn bake(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (gid.x >= p.count) { return; }
    let word = p.first + gid.x;
    let n = p.w * p.h * p.d;
    var v = 0u;
    for (var b = 0u; b < 4u; b++) {
        let i = word * 4u + b;
        if (i < n) { v |= cell(i) << (b * 8u); }
    }
    plane[word] = v;
}

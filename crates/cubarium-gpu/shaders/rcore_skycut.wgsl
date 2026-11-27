// SKY-CUT (RENDER-ARCH §1.2, 2026-10-20): the slicer's sky fan, cast once per cell instead of
// once per shaded texel. `rcSkyCut(o)` depends only on the open cell `o`, the slicer's level
// and the terrain, so this kernel casts it for every cell under the cut, one f32 a cell in a
// storage buffer (x fastest, then y, then z; `render_core/skycut.rs` rebuilds it when the
// level or the terrain changes), and `rcSky` reads it there (`rcSkyCutAt`, `rcore.wgsl`). The
// value is the fan's own f32, so the picture is the per-pixel fan's exactly. A negative value
// means "cast it here": the per-pixel reference, and any cell the buffer does not hold.
//
// Appended to the core's source (`render_core::source`) in a module of its own; its bindings
// sit apart from every other pass's group 1 (the cells are read at binding 9).

// #import rcore.wgsl

struct SkyCutParams {
    top: u32,        // the visible top (the slicer's level), as `cam.dir.w`
    skip: u32,       // 1: skip empty bricks, as `cam.opts.w == 0`
    perPixel: u32,   // 1: fill with -1, so `rcSky` casts the fan per texel (the reference)
    _pad: u32,
    origin: vec4<u32>, // the box of cells this dispatch fills
    count: vec4<u32>,
}

@group(1) @binding(24) var<storage, read_write> skyCutOut: array<f32>;
@group(1) @binding(25) var<uniform> skyCutP: SkyCutParams;

@compute @workgroup_size(4, 4, 4)
fn skyCutBuild(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (any(gid >= skyCutP.count.xyz)) { return; }
    setWorld();
    TOP = clamp(i32(skyCutP.top), 1, H);
    SKIP = skyCutP.skip != 0u;
    let o = vec3<i32>(gid + skyCutP.origin.xyz);
    if (o.x >= W || o.y >= H || o.z >= D) { return; }
    var v = -1.0;
    if (skyCutP.perPixel == 0u && o.y < TOP) { v = rcSkyCut(o); }
    skyCutOut[(u32(o.z) * u32(H) + u32(o.y)) * u32(W) + u32(o.x)] = v;
}

// SKYCUT-FIX (2026-10-21): what the rebuild's cost bound reads of the terrain
// (`render_core/skycut.rs`, `Stats`). One invocation a row `(y, z)` of the world: at
// `z · H + y`, how many of the row's cells end every fan ray at its first sample (terrain whose
// 4^3 and 16^3 bricks both hold terrain, so `rcSkyRay` neither skips nor steps past it); and
// for each row `(y, z)` with `y` and `z` multiples of 4, at `H · D + (z / 4) · ceil(H / 4) + y / 4`,
// 1 when any 4^3 brick of that brick row holds terrain. Bounded loops: the row's cells, its
// bricks.
@group(1) @binding(26) var<storage, read_write> skyCutCounts: array<u32>;

@compute @workgroup_size(64)
fn skyCutCount(@builtin(global_invocation_id) gid: vec3<u32>) {
    setWorld();
    let i = i32(gid.x);
    if (i >= H * D) { return; }
    let z = i / H;
    let y = i - z * H;
    var cheap = 0u;
    for (var x = 0; x < W; x++) {
        let c = vec3(x, y, z);
        if (solidV(terrainAt(x, y, z))
            && (textureLoad(brick1, rcB1(c), 0).r & BIT_SOLID) != 0u
            && (textureLoad(brick2, rcB2(c), 0).r & BIT_SOLID) != 0u) {
            cheap++;
        }
    }
    skyCutCounts[i] = cheap;
    if ((y & 3) == 0 && (z & 3) == 0) {
        var lit = 0u;
        let n = (W + 3) / 4;
        for (var xb = 0; xb < n; xb++) {
            if ((textureLoad(brick1, vec3(xb, y >> 2u, z >> 2u), 0).r & BIT_SOLID) != 0u) {
                lit = 1u;
                break;
            }
        }
        skyCutCounts[u32(H * D) + u32(z / 4) * u32((H + 3) / 4) + u32(y / 4)] = lit;
    }
}

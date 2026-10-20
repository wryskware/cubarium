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

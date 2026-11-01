// RF-WORLD (render-feed plan §4.4): the resident sky bake. SKY-PLANES' fan (`sky_fan.wgsl`,
// appended to this source) over the resident terrain lane (solid: a material code other than
// 0), written straight into an `R8Uint` plane by storage writes: nothing goes back to the CPU.
//
// - `bake_words`: plane words `first .. first + count` (four cells a word, plane order
//   `(z · h + y) · w + x`), a whole bake cut into frames by the host's budget.
// - `bake_rows`: groups `first .. first + count` of the region rows `rows` (each a box of one
//   plane row `y`: `xlen` cells from `x0` round the ring by `zlen` from `z0`, 64 cells a group,
//   its groups from `first` on, starting at its group `skip`): the cone of a dig, re-baked.
//
// Every loop is bounded: the fan's (as `sky_bake.wgsl`'s) and the binary search over `rows`.

struct Params {
    w: u32,
    h: u32,
    d: u32,
    top: i32,   // a row at or over the highest solid row, -1 for none
    first: u32, // the first word (bake_words) or group (bake_rows) of this dispatch
    count: u32, // words or groups this dispatch fills
    wrapZ: u32, // WRAP-RENDER: 1 on a torus
    rows: u32,  // region rows bound (bake_rows)
}

struct Row {
    first: u32, // its first group
    y: u32,
    x0: u32,
    xlen: u32,
    z0: u32,
    zlen: u32,
    skip: u32, // its groups baked in earlier frames: this frame's first is group `skip` of the row
    _b: u32,
}

@group(0) @binding(0) var<uniform> p: Params;
@group(0) @binding(1) var<storage, read> steps: array<vec4<i32>>; // (dx, dy, dz, 0) per step
@group(0) @binding(2) var<storage, read> rays: array<vec4<u32>>;  // (first step, steps, 0, 0)
@group(0) @binding(3) var<storage, read> lut: array<u32>;         // byte per escape mask, 4 a word
@group(0) @binding(4) var<storage, read> terrain: array<u32>;     // the terrain lane, texture order
@group(0) @binding(5) var<storage, read> regionRows: array<Row>;
@group(0) @binding(6) var plane: texture_storage_3d<r8uint, write>;

fn isSolid(x: i32, y: u32, z: u32) -> bool {
    let w = i32(p.w);
    let xi = u32(((x % w) + w) % w);
    return (terrain[(z * p.h + y) * p.w + xi] & 255u) != 0u;
}

fn put(x: u32, y: u32, z: u32) {
    textureStore(plane, vec3<u32>(x, y, z), vec4<u32>(cellByte(x, y, z), 0u, 0u, 0u));
}

@compute @workgroup_size(64)
fn bake_words(
    @builtin(workgroup_id) wg: vec3<u32>,
    @builtin(num_workgroups) groups: vec3<u32>,
    @builtin(local_invocation_index) li: u32,
) {
    let k = (wg.y * groups.x + wg.x) * 64u + li;
    if (k >= p.count) { return; }
    let word = p.first + k;
    let n = p.w * p.h * p.d;
    for (var b = 0u; b < 4u; b++) {
        let i = word * 4u + b;
        if (i < n) { put(i % p.w, (i / p.w) % p.h, i / (p.w * p.h)); }
    }
}

@compute @workgroup_size(64)
fn bake_rows(
    @builtin(workgroup_id) wg: vec3<u32>,
    @builtin(num_workgroups) groups: vec3<u32>,
    @builtin(local_invocation_index) li: u32,
) {
    let k = wg.y * groups.x + wg.x;
    if (k >= p.count || p.rows == 0u) { return; }
    let g = p.first + k;
    // The last row whose groups start at or before g.
    var lo = 0u;
    var hi = p.rows - 1u;
    while (lo < hi) {
        let mid = (lo + hi + 1u) / 2u;
        if (regionRows[mid].first <= g) { lo = mid; } else { hi = mid - 1u; }
    }
    let r = regionRows[lo];
    let c = (g - r.first + r.skip) * 64u + li;
    if (c >= r.xlen * r.zlen) { return; }
    put((r.x0 + c % r.xlen) % p.w, r.y, (r.z0 + c / r.xlen) % p.d);
}

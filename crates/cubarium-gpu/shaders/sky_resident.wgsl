// RF-WORLD (render-feed plan §4.4): the resident sky bake. SKY-PLANES' fan (`sky_fan.wgsl`,
// appended to this source) over the resident terrain lane (solid: a material code other than
// 0), written straight into an `R8Uint` plane by storage writes: nothing goes back to the CPU.
//
// - `bake_words`: plane words `first .. first + count` (four cells a word, plane order
//   `(z · h + y) · w + x`), a whole bake cut into frames by the host's budget.
// - `bake_rows`: groups `first .. first + count` of the region rows `rows` (each a box of one
//   plane row `y`: `xlen` cells from `x0` round the ring by `zlen` from `z0`, 64 cells a group,
//   its groups from `first` on, starting at its group `skip`): the cone of a dig, re-baked.
//   RF-SWITCH (`LocalSky::plan`'s touch filter, ported): a cone cell is re-baked only when its
//   byte can change: it lies in the row's source box (the material records' columns, rows
//   `blo ..= btop`: a superset of the cells that flipped), or it is air under the open-sky row
//   and one of its fan's rays has a sample inside that box. A ray's samples in the box's rows
//   are found from its row table (`rowFirst`) and tested by their bounding box (a ray is a
//   straight line): a superset again, so a cell left alone is one whose byte cannot change.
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
    // The source box: columns `bxlen` from `bx0` round the ring by `bzlen` from `bz0` (round
    // the depth on a torus), rows `blo ..= btop`.
    bx0: u32,
    bxlen: u32,
    bz0: u32,
    bzlen: u32,
    blo: u32,
    btop: u32,
    _c: u32,
    _d: u32,
}

@group(0) @binding(0) var<uniform> p: Params;
@group(0) @binding(1) var<storage, read> steps: array<vec4<i32>>; // (dx, dy, dz, 0) per step
// (first step, steps, row table, 0). The row table of ray r is words `z ..= z + h + 1` of `steps`
// read as i32 words: entry n is the first step (of the ray's own) whose `dy` is at least n.
@group(0) @binding(2) var<storage, read> rays: array<vec4<u32>>;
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
    let x = (r.x0 + c % r.xlen) % p.w;
    let z = (r.z0 + c / r.xlen) % p.d;
    if (touched(r, x, r.y, z)) { put(x, r.y, z); }
}

// The first step of ray `r` whose `dy` is at least `n` (`n` in `0 ..= h + 1`).
fn rowFirst(r: u32, n: u32) -> u32 {
    let i = rays[r].z + n;
    return u32(steps[i >> 2u][i & 3u]);
}

// Whether `[a0, a1]` (unwrapped, `a0 <= a1`) meets `blen` cells from `b0` round `n`.
fn meetsRound(a0: i32, a1: i32, b0: u32, blen: u32, n: u32) -> bool {
    let ni = i32(n);
    if (blen >= n || a1 - a0 + 1 >= ni) { return true; }
    let off = ((a0 - i32(b0)) % ni + ni) % ni;
    return off < i32(blen) || off + (a1 - a0) >= ni;
}

fn meetsZ(a0: i32, a1: i32, r: Row) -> bool {
    if (p.wrapZ == 1u) { return meetsRound(a0, a1, r.bz0, r.bzlen, p.d); }
    return a1 >= i32(r.bz0) && a0 < i32(r.bz0 + r.bzlen);
}

// Whether cell (x, y, z)'s byte can change under the edits of row `r`'s box.
fn touched(r: Row, x: u32, y: u32, z: u32) -> bool {
    let xi = i32(x);
    let zi = i32(z);
    if (y >= r.blo && y <= r.btop && meetsRound(xi, xi, r.bx0, r.bxlen, p.w) && meetsZ(zi, zi, r)) {
        return true;
    }
    // Outside the box its solidity did not change: solid, it stays 0.
    if (isSolid(xi, y, z)) { return false; }
    let foot = i32(max(y, 1u) - 1u);
    // At or over the open-sky row it reads 255 either way (the row is never lowered).
    if (p.top < 0 || foot >= p.top) { return false; }
    let lo = max(i32(r.blo) - foot, 0);
    let hi = i32(r.btop) - foot;
    // Every sample is at least a row over the foot.
    if (hi < 1) { return false; }
    let cap = i32(p.h) + 1;
    for (var q = 0u; q < 17u; q++) {
        let s = rays[q];
        let k0 = rowFirst(q, u32(min(lo, cap)));
        let k1 = rowFirst(q, u32(min(hi + 1, cap)));
        if (k0 >= k1) { continue; }
        let a = steps[s.x + k0];
        let b = steps[s.x + k1 - 1u];
        if (meetsRound(xi + min(a.x, b.x), xi + max(a.x, b.x), r.bx0, r.bxlen, p.w)
            && meetsZ(zi + min(a.z, b.z), zi + max(a.z, b.z), r)) {
            return true;
        }
    }
    return false;
}

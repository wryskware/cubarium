// RF-WORLD (render-feed plan §4.4): the resident sky bake. SKY-PLANES' fan (`sky_fan.wgsl`,
// appended to this source) over the resident terrain lane (solid: a material code other than
// 0), written straight into an `R8Uint` plane by storage writes: nothing goes back to the CPU.
//
// RF-SKY: **one invocation a ray of a cell.** A cell's fan is 17 rays of up to 8 · height steps,
// each step a load the next waits on; one invocation marching a word's four cells' 68 rays one
// after another (RF-WORLD's shape) held a frame for 14 ms on the 5090 with a few hundred
// invocations in flight. Each frame's cells now cast their rays in parallel, `cast_*` (grid z is
// the ray): an escaping ray ORs its bit into the cell's mask in `masks` (cleared by the host
// before the frame), and `put_*` turns each mask into the plane byte. A workgroup is 64
// consecutive cells of one ray, so its terrain loads are neighbours.
//
// - `cast_words` / `put_words`: plane cells `first .. first + count` (plane order
//   `(z · h + y) · w + x`), masks from `base`: a whole bake cut into frames by the host's budget.
// - `cast_rows` / `put_rows`: groups `first .. first + count` of the region rows `rows` (each a
//   box of one plane row `y`: `xlen` cells from `x0` round the ring by `zlen` from `z0`, 64 cells
//   a group, its groups from `first` on, starting at its group `skip`), masks from `base`: the
//   cells of a dig's cone whose rays can meet the dig (the host lists only those boxes), and the
//   dig's own cells. A cell outside the source box that is solid, or at or over the open-sky
//   row, keeps its byte (it cannot change), so it is not written.
//
// Every loop is bounded: the fan's (as `sky_bake.wgsl`'s) and the binary search over `rows`.

struct Params {
    w: u32,
    h: u32,
    d: u32,
    top: i32,   // a row at or over the highest solid row, -1 for none
    first: u32, // the first cell (words) or group (rows) of this dispatch
    count: u32, // cells or groups this dispatch fills
    wrapZ: u32, // WRAP-RENDER: 1 on a torus
    rows: u32,  // region rows bound (rows)
    base: u32,  // this dispatch's first mask
    _a: u32,
    _b: u32,
    _c: u32,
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
@group(0) @binding(2) var<storage, read> rays: array<vec4<u32>>;  // (first step, steps, 0, 0)
@group(0) @binding(3) var<storage, read> lut: array<u32>;         // byte per escape mask, 4 a word
@group(0) @binding(4) var<storage, read> terrain: array<u32>;     // the terrain lane, texture order
@group(0) @binding(5) var<storage, read> regionRows: array<Row>;
@group(0) @binding(6) var plane: texture_storage_3d<r8uint, write>;
@group(0) @binding(7) var<storage, read_write> masks: array<atomic<u32>>; // escaping rays a cell

fn isSolid(x: i32, y: u32, z: u32) -> bool {
    let w = i32(p.w);
    let xi = u32(((x % w) + w) % w);
    let at = (z * p.h + y) * p.w + xi;
    return ((terrain[at >> 2u] >> ((at & 3u) * 8u)) & 255u) != 0u;
}

// Whether cell (x, y, z) casts its fan: air under the open-sky row.
fn casts(x: u32, y: u32, z: u32) -> bool {
    if (isSolid(i32(x), y, z)) { return false; }
    let foot = i32(max(y, 1u) - 1u);
    return p.top >= 0 && foot < p.top;
}

// Cast ray `r` of cell (x, y, z) into mask `m`.
fn castRay(r: u32, x: u32, y: u32, z: u32, m: u32) {
    if (escapes(r, i32(x), i32(max(y, 1u) - 1u), i32(z))) { atomicOr(&masks[m], 1u << r); }
}

// The plane byte of cell (x, y, z) whose escaping rays are mask `m`: `sky_fan.wgsl`'s `cellByte`.
fn put(x: u32, y: u32, z: u32, m: u32) {
    var b = 255u;
    if (isSolid(i32(x), y, z)) {
        b = 0u;
    } else if (casts(x, y, z)) {
        let mask = atomicLoad(&masks[m]);
        b = (lut[mask >> 2u] >> ((mask & 3u) * 8u)) & 255u;
    }
    textureStore(plane, vec3<u32>(x, y, z), vec4<u32>(b, 0u, 0u, 0u));
}

// Plane cell `i`'s coordinates.
fn cellAt(i: u32) -> vec3<u32> {
    return vec3<u32>(i % p.w, (i / p.w) % p.h, i / (p.w * p.h));
}

@compute @workgroup_size(64)
fn cast_words(@builtin(workgroup_id) wg: vec3<u32>, @builtin(num_workgroups) groups: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let k = (wg.y * groups.x + wg.x) * 64u + li;
    if (k >= p.count) { return; }
    let c = cellAt(p.first + k);
    if (casts(c.x, c.y, c.z)) { castRay(wg.z, c.x, c.y, c.z, p.base + k); }
}

@compute @workgroup_size(64)
fn put_words(@builtin(workgroup_id) wg: vec3<u32>, @builtin(num_workgroups) groups: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let k = (wg.y * groups.x + wg.x) * 64u + li;
    if (k >= p.count) { return; }
    let c = cellAt(p.first + k);
    put(c.x, c.y, c.z, p.base + k);
}

// Region group `g`'s row.
fn rowOf(g: u32) -> Row {
    // The last row whose groups start at or before g.
    var lo = 0u;
    var hi = p.rows - 1u;
    while (lo < hi) {
        let mid = (lo + hi + 1u) / 2u;
        if (regionRows[mid].first <= g) { lo = mid; } else { hi = mid - 1u; }
    }
    return regionRows[lo];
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

// Whether cell (x, y, z) of row `r` can change: in the source box, or air under the open-sky
// row (the host listed it because one of its rays can meet the box).
fn rowCell(r: Row, x: u32, y: u32, z: u32) -> bool {
    let inBox = y >= r.blo && y <= r.btop && meetsRound(i32(x), i32(x), r.bx0, r.bxlen, p.w) && meetsZ(i32(z), i32(z), r);
    return inBox || casts(x, y, z);
}

@compute @workgroup_size(64)
fn cast_rows(@builtin(workgroup_id) wg: vec3<u32>, @builtin(num_workgroups) groups: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let k = wg.y * groups.x + wg.x;
    if (k >= p.count || p.rows == 0u) { return; }
    let r = rowOf(p.first + k);
    let c = (p.first + k - r.first + r.skip) * 64u + li;
    if (c >= r.xlen * r.zlen) { return; }
    let x = (r.x0 + c % r.xlen) % p.w;
    let z = (r.z0 + c / r.xlen) % p.d;
    if (casts(x, r.y, z)) { castRay(wg.z, x, r.y, z, p.base + k * 64u + li); }
}

@compute @workgroup_size(64)
fn put_rows(@builtin(workgroup_id) wg: vec3<u32>, @builtin(num_workgroups) groups: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let k = wg.y * groups.x + wg.x;
    if (k >= p.count || p.rows == 0u) { return; }
    let r = rowOf(p.first + k);
    let c = (p.first + k - r.first + r.skip) * 64u + li;
    if (c >= r.xlen * r.zlen) { return; }
    let x = (r.x0 + c % r.xlen) % p.w;
    let z = (r.z0 + c / r.xlen) % p.d;
    if (rowCell(r, x, r.y, z)) { put(x, r.y, z, p.base + k * 64u + li); }
}

// FAR-COVER-2: the far level of the plant cells (`plant_far.rs`). The world is cut into 2x2x2
// blocks on its own grid; a brick (8³ voxels, the expansion's bins) holds 64 of them. A block
// entry, built per brick from all the stands in it, names the cell that holds each of its eight
// voxels (the voxel's claim, as the volume has it), so a far block draws the very cells it
// stands for: the visibility layer gets a real cell and its texel, the shade lights it as it
// would the cell, and a pick answers with that cell's stand.
//
// The far buffer (`far`, words): a head (list start, entries, list room, spare), the laps' x and
// z offsets (16 pairs of f32 bits), then the entries (`FAR_STORE`, eight words each: the block's
// least voxel packed as a cell's, the occupied voxels' mask, eight 24-bit cell indices), then
// this frame's list (an entry and its lap a word). `farBricks`: this frame's switch, the brick
// grid's width and height, a spare word, then per brick its page plus one where its entries are
// built from the published bins (0: draw its cells).
//
// Entry points: `far_build` (one workgroup a brick to build), `far_begin`, `far_cull` (an entry
// a thread: each lap on which it goes far and can be in view joins the list), `far_finish`.

const FAR_STORE: u32 = 36u;
const FAR_NONE: u32 = 0xFFFFFFFFu;

struct FarParams {
    viewProj: mat4x4<f32>,
    laps: array<vec4<f32>, 16>,
    nLaps: u32,
    entries: u32,
    px: f32,
    band: f32,
    height: f32,
    listStart: u32,
    listCap: u32,
    bricks: u32,
    bw: u32,
    bh: u32,
    jobs: u32,
    counting: u32,
}

@group(0) @binding(0) var<uniform> fp: FarParams;
@group(0) @binding(1) var<storage, read> binOffsets: array<u32>;
@group(0) @binding(2) var<storage, read> binCells: array<vec4<u32>>;
@group(0) @binding(3) var<storage, read> cells: array<vec4<u32>>;
@group(0) @binding(4) var<storage, read> jobs: array<vec2<u32>>;
@group(0) @binding(5) var<storage, read_write> far: array<u32>;
@group(0) @binding(6) var<storage, read_write> farBricks: array<u32>;
@group(0) @binding(7) var<storage, read_write> args: array<atomic<u32>>;

// A drape cord stays a cell at every distance (its card is not a block's face).
fn farCord(c: vec4<u32>) -> bool {
    return ((c.w >> 24u) & 7u) == 2u && ((c.w >> 30u) & 1u) != 0u;
}

var<workgroup> sub: array<atomic<u32>, 512>;

@compute @workgroup_size(256)
fn far_build(@builtin(workgroup_id) wg: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let j = wg.x;
    let job = jobs[min(j, arrayLength(&jobs) - 1u)];
    let brick = job.x;
    atomicStore(&sub[li], FAR_NONE);
    atomicStore(&sub[li + 256u], FAR_NONE);
    workgroupBarrier();
    var o0 = 0u;
    var o1 = 0u;
    if (j < fp.jobs && brick < fp.bricks) {
        o0 = binOffsets[2u * brick];
        o1 = min(binOffsets[2u * brick + 1u], arrayLength(&binCells));
    }
    let n = arrayLength(&cells);
    for (var i = o0 + li; i < o1; i += 256u) {
        let e = binCells[i];
        // The voxel's claim, live (not a leaving cell's, not a loser's).
        let claim = ((e.x >> 9u) & 7u) == 1u && (e.y & 64u) != 0u && ((e.y >> 24u) & 1u) == 0u;
        if (claim && e.z < n && !farCord(cells[e.z])) {
            atomicMin(&sub[e.x & 511u], e.z);
        }
    }
    workgroupBarrier();
    if (j < fp.jobs && brick < fp.bricks && li < 64u) {
        let b = vec3(li & 3u, (li >> 2u) & 3u, li >> 4u);
        let origin = vec3(brick % fp.bw, (brick / fp.bw) % fp.bh, brick / (fp.bw * fp.bh)) * 8u;
        let corner = origin + b * 2u;
        var mask = 0u;
        var idx: array<u32, 8>;
        for (var s = 0u; s < 8u; s++) {
            let l = (b.x * 2u + (s & 1u)) | ((b.y * 2u + ((s >> 1u) & 1u)) << 3u) | ((b.z * 2u + (s >> 2u)) << 6u);
            let v = atomicLoad(&sub[l]);
            if (v != FAR_NONE) {
                mask |= 1u << s;
                idx[s] = v & 0xFFFFFFu;
            } else {
                idx[s] = 0u;
            }
        }
        let at = FAR_STORE + (job.y * 64u + li) * 8u;
        far[at] = corner.x | (corner.y << 12u) | (corner.z << 22u);
        far[at + 1u] = mask;
        far[at + 2u] = idx[0] | (idx[1] << 24u);
        far[at + 3u] = (idx[1] >> 8u) | (idx[2] << 16u);
        far[at + 4u] = (idx[2] >> 16u) | (idx[3] << 8u);
        far[at + 5u] = idx[4] | (idx[5] << 24u);
        far[at + 6u] = (idx[5] >> 8u) | (idx[6] << 16u);
        far[at + 7u] = (idx[6] >> 16u) | (idx[7] << 8u);
    }
    if (j < fp.jobs && brick < fp.bricks && li == 0u) {
        farBricks[4u + brick] = job.y + 1u;
    }
}

@compute @workgroup_size(1)
fn far_begin() {
    atomicStore(&args[0], 18u);
    for (var i = 1u; i < 10u; i++) {
        atomicStore(&args[i], 0u);
    }
    farBricks[0] = 0u;
}

// Whether any of the box `lo..hi` can be in the clip volume (`life_cull.wgsl`'s `inView`).
fn farInView(lo: vec3<f32>, hi: vec3<f32>) -> bool {
    var allOut = 63u;
    for (var i = 0u; i < 8u; i++) {
        let p = select(lo, hi, (vec3(i) & vec3(1u, 2u, 4u)) != vec3(0u));
        let c = fp.viewProj * vec4(p, 1.0);
        var out = 0u;
        out |= select(0u, 1u, c.x < -c.w);
        out |= select(0u, 2u, c.x > c.w);
        out |= select(0u, 4u, c.y < -c.w);
        out |= select(0u, 8u, c.y > c.w);
        out |= select(0u, 16u, c.z < 0.0);
        out |= select(0u, 32u, c.z > c.w);
        allOut &= out;
    }
    return allOut == 0u;
}

@compute @workgroup_size(64)
fn far_cull(@builtin(global_invocation_id) id: vec3<u32>, @builtin(num_workgroups) groups: vec3<u32>) {
    let e = id.x + id.y * groups.x * 64u;
    if (e >= fp.entries) { return; }
    let at = FAR_STORE + e * 8u;
    let mask = far[at + 1u] & 255u;
    if (mask == 0u) { return; }
    let packed = far[at];
    let corner = vec3<i32>(i32(packed & 4095u), i32((packed >> 12u) & 1023u), i32(packed >> 22u));
    let brick = u32(corner.x >> 3u) + fp.bw * (u32(corner.y >> 3u) + fp.bh * u32(corner.z >> 3u));
    if (brick >= fp.bricks || farBricks[4u + brick] != e / 64u + 1u) { return; }
    var lo = vec3(2.0);
    var hi = vec3(0.0);
    for (var s = 0u; s < 8u; s++) {
        if ((mask & (1u << s)) != 0u) {
            let d = vec3<f32>(f32(s & 1u), f32((s >> 1u) & 1u), f32(s >> 2u));
            lo = min(lo, d);
            hi = max(hi, d + 1.0);
        }
    }
    let base = vec3<f32>(corner);
    for (var j = 0u; j < fp.nLaps; j++) {
        let off = fp.laps[j].xyz;
        if (farBlockGoes(fp.viewProj, fp.height, fp.px, fp.band, corner, off, 1.0) && farInView(base + lo + off, base + hi + off)) {
            let slot = atomicAdd(&args[1], 1u);
            if (slot < fp.listCap) {
                far[fp.listStart + slot] = e | (j << 28u);
            } else {
                atomicStore(&args[4], 1u);
            }
            if (fp.counting != 0u) {
                let px = farVoxelPx(fp.viewProj, fp.height, base + 1.0 + off);
                atomicAdd(&args[5u + u32(px >= 1.0) + u32(px >= 2.0) + u32(px >= 4.0)], 1u);
                atomicAdd(&args[9], countOneBits(mask));
            }
        }
    }
}

// Past the list's room the far level sits this frame out: no block drawn, every cell drawn.
@compute @workgroup_size(1)
fn far_finish() {
    let over = atomicLoad(&args[4]) != 0u;
    if (over) {
        atomicStore(&args[1], 0u);
    }
    farBricks[0] = select(1u, 0u, over || fp.px <= 0.0);
}

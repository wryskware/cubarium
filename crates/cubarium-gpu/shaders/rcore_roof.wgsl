// RF-WORLD: the roof, by column (render-feed plan §4.4; stage 1 plan §4.4 item 2).
// `world_feed/derive.rs` is the host.
//
// The roof texture holds, for each cell, the voxels up to the nearest solid cell above it in
// its own column, clamped to 255, and 0 where the column above is open to the sky
// (`roof_table`'s rule, crates/cubarium/src/sink/gpu/voxel.rs). A cell is solid where its
// `Material` byte is not 0 (`Material::is_solid`).
//
// One workgroup takes one column of 8³ bricks (`bx`, `bz`), an invocation one of its 8 × 8
// cell columns. It takes and clears the column's bits in the third dirty set (the bricks a
// material record touched); when one was set, or `whole` is on, every cell column under it
// is walked top down and its roof written.

struct Params {
    w: u32,
    h: u32,
    d: u32,
    bw: u32,
    bh: u32,
    bd: u32,
    // Words of one dirty set; the material set starts at word 2·dirty_words.
    dirty_words: u32,
    // 1: walk every column, set or not.
    whole: u32,
}

@group(0) @binding(0) var<uniform> P: Params;
@group(0) @binding(1) var<storage, read> terrain: array<u32>;
@group(0) @binding(2) var<storage, read_write> dirty: array<atomic<u32>>;
@group(0) @binding(3) var roof: texture_storage_3d<r8uint, write>;

const NONE: u32 = 0xFFFFFFFFu;

var<workgroup> touched: atomic<u32>;

@compute @workgroup_size(8, 8)
fn roof_columns(
    @builtin(workgroup_id) wg: vec3<u32>,
    @builtin(local_invocation_id) lid: vec3<u32>,
    @builtin(local_invocation_index) li: u32,
) {
    let bx = wg.x;
    let bz = wg.y;
    if (bx >= P.bw || bz >= P.bd) { return; }
    let first = 2u * P.dirty_words;
    for (var by = li; by < P.bh; by += 64u) {
        let b = (bz * P.bh + by) * P.bw + bx;
        let bit = 1u << (b & 31u);
        let old = atomicAnd(&dirty[first + (b >> 5u)], ~bit);
        if ((old & bit) != 0u) {
            atomicStore(&touched, 1u);
        }
    }
    workgroupBarrier();
    if (P.whole == 0u && atomicLoad(&touched) == 0u) { return; }
    let x = bx * 8u + lid.x;
    let z = bz * 8u + lid.y;
    if (x >= P.w || z >= P.d) { return; }
    var nearest = NONE;
    for (var y = P.h; y > 0u; y--) {
        let yy = y - 1u;
        var gap = 0u;
        if (nearest != NONE) {
            gap = min(nearest - yy, 255u);
        }
        textureStore(roof, vec3(x, yy, z), vec4(gap, 0u, 0u, 0u));
        let at = (z * P.h + yy) * P.w + x;
        if (((terrain[at >> 2u] >> ((at & 3u) * 8u)) & 0xFFu) != 0u) {
            nearest = yy;
        }
    }
}

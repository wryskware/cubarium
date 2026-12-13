// RENDER-CORE's brick hierarchy, built on the GPU from the uploaded voxel cells: one texel a
// 4^3 brick (`l1`) and one a 16^3 brick (`l2`), each the OR of what its cells hold:
//   1 terrain (a solid cell)
//   2 a cell the core draws when stamped plants and animals are on (block parts, sprouts)
//   4 a cell that may stop a sun ray (trunk, crown, heart, animal, log)
//   8 free water in an open cell (RC-WATER)
// These flags are in red. Level 1's green and blue are the low and high halves
// of a 64-bit sun mask, one bit per cell in x, y, z order (x fastest). Alpha
// folds the two halves together for cells needing more than a plant size test.
// A region (`region`, in bricks of the pass's level) is rebuilt: the whole world, or the
// bricks under a list of dirty tiles. Cells past the world's edge are empty.
//
// RF-WORLD (render-feed plan §4.4): `level1_list` and `level2_list` rebuild the blocks of a
// list of the feed's 8³ bricks instead (`world_feed/derive.rs`): the bricks its last compose
// wrote, or every brick. One workgroup takes one 8³ brick: its 2³ level-1 blocks, then the
// level-2 block over it (the 8³ bricks sharing one rewrite it with the same value).

struct Region {
    origin: vec4<u32>,   // the first brick
    count: vec4<u32>,    // how many along x, y, z
    world: vec4<u32>,    // the world's width, height, depth in cells
}

@group(0) @binding(0) var cells: texture_3d<u32>;
@group(0) @binding(1) var l1Out: texture_storage_3d<rgba32uint, write>;
@group(2) @binding(0) var<uniform> region: Region;

@group(1) @binding(0) var l1In: texture_3d<u32>;
@group(1) @binding(1) var l2Out: texture_storage_3d<r32uint, write>;

fn bits(v: vec4<u32>, c: vec3<u32>, k: u32) -> vec4<u32> {
    var b = 0u;
    if ((v.r & 3u) != 0u) { b |= 1u; }
    let part = (v.r >> 2u) & 7u;
    if (part >= 1u && part <= 6u) { b |= 2u; }
    if (part == 1u || part == 2u || part == 3u || part == 5u || part == 6u) { b |= 4u; }
    if ((v.r & 3u) == 0u && v.g != 0u) { b |= 8u; }
    var mask = vec3(0u);
    if ((b & 4u) != 0u) {
        let crown = part == 2u || part == 3u;
        if (!crown || !crownLetsAt(v, vec3<i32>(c))) {
            let bit = 1u << (k & 31u);
            mask.x = select(0u, bit, k < 32u);
            mask.y = select(0u, bit, k >= 32u);
            // Crowns may be cords. Logs and animal marks have their own
            // rules. Trunks and hearts only need the current plant size.
            mask.z = select(0u, bit, part == 2u || part >= 5u);
        }
    }
    return vec4(b, mask);
}

@compute @workgroup_size(4, 4, 4)
fn level1(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (any(gid >= region.count.xyz)) { return; }
    let b = region.origin.xyz + gid;
    let lo = b * 4u;
    var acc = vec4(0u);
    for (var z = 0u; z < 4u; z++) {
        for (var y = 0u; y < 4u; y++) {
            for (var x = 0u; x < 4u; x++) {
                let c = lo + vec3(x, y, z);
                if (all(c < region.world.xyz)) {
                    acc |= bits(textureLoad(cells, c, 0), c, x + 4u*y + 16u*z);
                }
            }
        }
    }
    textureStore(l1Out, b, acc);
}

@compute @workgroup_size(4, 4, 4)
fn level2(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (any(gid >= region.count.xyz)) { return; }
    let b = region.origin.xyz + gid;
    let n = textureDimensions(l1In);
    let lo = b * 4u;
    var acc = 0u;
    for (var z = 0u; z < 4u; z++) {
        for (var y = 0u; y < 4u; y++) {
            for (var x = 0u; x < 4u; x++) {
                let c = lo + vec3(x, y, z);
                if (all(c < n)) {
                    acc |= textureLoad(l1In, c, 0).r;
                }
            }
        }
    }
    textureStore(l2Out, b, vec4(acc, 0u, 0u, 0u));
}

// ---------------------------------------------------------------------------------------
// RF-WORLD: the blocks of a brick list

struct ListParams {
    // Bricks in the world, and 1 to take every brick instead of the list.
    bricks: u32,
    whole: u32,
    _p0: u32,
    _p1: u32,
}

// The feed compose's work buffer: [1] the bricks it wrote, [8..] the bricks (`brick_of` order).
@group(3) @binding(0) var<storage, read> work: array<u32>;
@group(3) @binding(1) var<uniform> listP: ListParams;

const LIST_NONE: u32 = 0xFFFFFFFFu;

var<workgroup> listAcc: array<atomic<u32>, 8>;
var<workgroup> listSun: array<atomic<u32>, 16>;
var<workgroup> listDetail: array<atomic<u32>, 8>;

// This workgroup's 8³ brick (a grid that takes a second dimension past 65,535 groups).
fn list_brick(wg: vec3<u32>, groups: vec3<u32>) -> u32 {
    let i = wg.y * groups.x + wg.x;
    if (listP.whole != 0u) {
        if (i >= listP.bricks) { return LIST_NONE; }
        return i;
    }
    if (i >= work[1]) { return LIST_NONE; }
    return work[8u + i];
}

// The first level-1 block of 8³ brick `b`, in a world of `n1` level-1 blocks.
fn list_origin1(b: u32, n1: vec3<u32>) -> vec3<u32> {
    let bw = (n1.x + 1u) / 2u;
    let bh = (n1.y + 1u) / 2u;
    return vec3(b % bw, (b / bw) % bh, b / (bw * bh)) * 2u;
}

// Eight invocations a level-1 block, eight cells each.
@compute @workgroup_size(64)
fn level1_list(
    @builtin(workgroup_id) wg: vec3<u32>,
    @builtin(num_workgroups) groups: vec3<u32>,
    @builtin(local_invocation_index) li: u32,
) {
    let b = list_brick(wg, groups);
    if (b == LIST_NONE) { return; }
    let block = li >> 3u;
    let part = li & 7u;
    let n1 = textureDimensions(l1Out);
    let o1 = list_origin1(b, n1) + vec3(block & 1u, (block >> 1u) & 1u, block >> 2u);
    let world = textureDimensions(cells);
    var acc = vec4(0u);
    for (var j = 0u; j < 8u; j++) {
        let k = part * 8u + j;
        let c = o1 * 4u + vec3(k & 3u, (k >> 2u) & 3u, k >> 4u);
        if (all(c < world)) {
            acc |= bits(textureLoad(cells, c, 0), c, k);
        }
    }
    if (acc.r != 0u) { atomicOr(&listAcc[block], acc.r); }
    // All eight cells of this invocation fall in the same 32-bit half.
    let sun = acc.g | acc.b;
    if (sun != 0u) { atomicOr(&listSun[2u * block + (part >> 2u)], sun); }
    if (acc.a != 0u) { atomicOr(&listDetail[block], acc.a); }
    workgroupBarrier();
    if (part == 0u && all(o1 < n1)) {
        textureStore(l1Out, o1, vec4(atomicLoad(&listAcc[block]),
            atomicLoad(&listSun[2u * block]), atomicLoad(&listSun[2u * block + 1u]),
            atomicLoad(&listDetail[block])));
    }
}

// One invocation a level-1 block under the brick's level-2 block.
@compute @workgroup_size(64)
fn level2_list(
    @builtin(workgroup_id) wg: vec3<u32>,
    @builtin(num_workgroups) groups: vec3<u32>,
    @builtin(local_invocation_index) li: u32,
) {
    let b = list_brick(wg, groups);
    if (b == LIST_NONE) { return; }
    let n1 = textureDimensions(l1In);
    let o2 = list_origin1(b, n1) / 4u;
    let c = o2 * 4u + vec3(li & 3u, (li >> 2u) & 3u, li >> 4u);
    var v = 0u;
    if (all(c < n1)) {
        v = textureLoad(l1In, c, 0).r;
    }
    if (v != 0u) { atomicOr(&listAcc[0], v); }
    workgroupBarrier();
    if (li == 0u && all(o2 < textureDimensions(l2Out))) {
        textureStore(l2Out, o2, vec4(atomicLoad(&listAcc[0]), 0u, 0u, 0u));
    }
}

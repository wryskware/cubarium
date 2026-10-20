// RENDER-CORE's brick hierarchy, built on the GPU from the uploaded voxel cells: one texel a
// 4^3 brick (`l1`) and one a 16^3 brick (`l2`), each the OR of what its cells hold:
//   1 terrain (a solid cell)
//   2 a cell the core draws when stamped plants and animals are on (block parts, sprouts)
//   4 a cell that may stop a sun ray (trunk, crown, heart, animal, log)
//   8 free water in an open cell (RC-WATER)
// A region (`region`, in bricks of the pass's level) is rebuilt: the whole world, or the
// bricks under a list of dirty tiles. Cells past the world's edge are empty.

struct Region {
    origin: vec4<u32>,   // the first brick
    count: vec4<u32>,    // how many along x, y, z
    world: vec4<u32>,    // the world's width, height, depth in cells
}

@group(0) @binding(0) var cells: texture_3d<u32>;
@group(0) @binding(1) var l1Out: texture_storage_3d<r32uint, write>;
@group(2) @binding(0) var<uniform> region: Region;

@group(1) @binding(0) var l1In: texture_3d<u32>;
@group(1) @binding(1) var l2Out: texture_storage_3d<r32uint, write>;

fn bits(v: vec4<u32>) -> u32 {
    var b = 0u;
    if ((v.r & 3u) != 0u) { b |= 1u; }
    let part = (v.r >> 2u) & 7u;
    if (part >= 1u && part <= 6u) { b |= 2u; }
    if (part == 1u || part == 2u || part == 3u || part == 5u || part == 6u) { b |= 4u; }
    if ((v.r & 3u) == 0u && v.g != 0u) { b |= 8u; }
    return b;
}

@compute @workgroup_size(4, 4, 4)
fn level1(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (any(gid >= region.count.xyz)) { return; }
    let b = region.origin.xyz + gid;
    let lo = b * 4u;
    var acc = 0u;
    for (var z = 0u; z < 4u; z++) {
        for (var y = 0u; y < 4u; y++) {
            for (var x = 0u; x < 4u; x++) {
                let c = lo + vec3(x, y, z);
                if (all(c < region.world.xyz)) {
                    acc |= bits(textureLoad(cells, c, 0));
                }
            }
        }
    }
    textureStore(l1Out, b, vec4(acc, 0u, 0u, 0u));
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

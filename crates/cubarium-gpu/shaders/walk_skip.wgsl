// WALK-SKIP: the fixed walk's column heights (`cubarium_gpu::wgpu_backend::walk_skip`), from
// the voxel volume itself, for the columns of the bricks an upload wrote.
//
// The map, `W * D + W * ceil(D / 8)` words: word `z * W + x` is one past the highest cell of
// column (x, z) whose texel holds anything at all (any byte: rock, soil, water, a plant, a
// vine, an animal, a mark), 0 for an empty column; word `W * D + b * W + x` is the highest of
// those over the slabs 8b .. 8b + 7 of column x. The walk starts each pixel's ray at the first
// slab whose cells can reach that height (`walkStart`, `voxel_main.wgsl`).
//
// One workgroup per brick footprint (8 x 8 columns, bx | bz << 16): each invocation walks its
// column down from the top to the first texel that is not zero, then the footprint's eight
// slabs of each column fold into the block word. A footprint's block words are only its own,
// so no two workgroups write one word.

@group(0) @binding(0) var cells: texture_3d<u32>;
@group(0) @binding(1) var<storage, read_write> walkTop: array<u32>;
// Word 0: how many footprints; then the footprints, bx | bz << 16.
@group(0) @binding(2) var<storage, read> footprints: array<u32>;

// Workgroups a dispatch row holds (the portable per-dimension limit).
const ROW: u32 = 65535u;

var<workgroup> tops: array<u32, 64>;

@compute @workgroup_size(8, 8, 1)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(local_invocation_id) lid: vec3<u32>) {
    let dims = textureDimensions(cells);
    let n = footprints[0];
    let idx = wg.y * ROW + wg.x;
    let valid = idx < n;
    var t = 0u;
    var x = 0u;
    var bz = 0u;
    if (valid) {
        let f = footprints[1u + idx];
        bz = f >> 16u;
        x = (f & 0xFFFFu) * 8u + lid.x;
        let z = bz * 8u + lid.y;
        if (x < dims.x && z < dims.z) {
            var y = i32(dims.y) - 1;
            loop {
                if (y < 0) { break; }
                if (any(textureLoad(cells, vec3<i32>(i32(x), y, i32(z)), 0) != vec4<u32>(0u))) {
                    t = u32(y) + 1u;
                    break;
                }
                y -= 1;
            }
            walkTop[z * dims.x + x] = t;
        }
    }
    tops[lid.y * 8u + lid.x] = t;
    workgroupBarrier();
    if (valid && lid.y == 0u && x < dims.x) {
        var m = 0u;
        for (var i = 0u; i < 8u; i++) {
            m = max(m, tops[i * 8u + lid.x]);
        }
        walkTop[dims.x * dims.z + bz * dims.x + x] = m;
    }
}

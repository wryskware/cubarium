// RF-SWITCH 3: the glow grid's terrain counts from RF-WORLD's terrain lane
// (`life_planes::glow_terrain_counts`' rule on the GPU): per glow cell (GLOW_CELL³ voxels)
// its voxels inside the world and its air voxels, `total | air << 16`. A voxel is air when
// its `Material` code is not solid (`solid`, one bit a code).

struct Params {
    w: u32,
    h: u32,
    d: u32,
    gw: u32,
    gh: u32,
    gd: u32,
    cell: u32,
    _pad: u32,
    solid: array<vec4<u32>, 2>,
}

@group(0) @binding(0) var<uniform> P: Params;
// Material bytes, x fastest, then y, then z.
@group(0) @binding(1) var<storage, read> terrain: array<u32>;
@group(0) @binding(2) var<storage, read_write> counts: array<u32>;

@compute @workgroup_size(64)
fn glow_terrain(@builtin(global_invocation_id) id: vec3<u32>, @builtin(num_workgroups) groups: vec3<u32>) {
    let g = id.y * groups.x * 64u + id.x;
    if (g >= P.gw * P.gh * P.gd) {
        return;
    }
    let o = vec3(g % P.gw, (g / P.gw) % P.gh, g / (P.gw * P.gh)) * P.cell;
    let e = min(o + vec3(P.cell), vec3(P.w, P.h, P.d));
    var total = 0u;
    var air = 0u;
    for (var z = o.z; z < e.z; z += 1u) {
        for (var y = o.y; y < e.y; y += 1u) {
            for (var x = o.x; x < e.x; x += 1u) {
                let at = (z * P.h + y) * P.w + x;
                let code = (terrain[at >> 2u] >> ((at & 3u) * 8u)) & 0xFFu;
                total += 1u;
                if (((P.solid[code >> 7u][(code >> 5u) & 3u] >> (code & 31u)) & 1u) == 0u) {
                    air += 1u;
                }
            }
        }
    }
    counts[g] = total | (air << 16u);
}

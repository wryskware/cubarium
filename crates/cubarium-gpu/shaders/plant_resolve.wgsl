// The draw texture is a cache. Both edits to a plant page (including its
// eviction) and the terrain compose's GPU list refresh it from the same inputs.
@group(0) @binding(0) var terrain: texture_3d<u32>;
@group(0) @binding(1) var atlas: texture_2d<u32>;
@group(0) @binding(2) var canopy: texture_2d<u32>;
@group(0) @binding(3) var resolved: texture_storage_3d<rgba8uint, write>;
@group(0) @binding(4) var<storage, read> work: array<u32>;
@group(0) @binding(5) var<uniform> params: vec4<u32>; // whole, lit

fn word(i: u32) -> u32 {
    return textureLoad(atlas, vec2(i & 4095u, i >> 12u), 0).r;
}

fn transmission(c: vec3<u32>) -> u32 {
    let a = textureLoad(canopy, vec2(c.x, 2u*c.z), 0);
    if (a.r <= c.y) { return 255u; }
    if (a.b <= c.y) { return a.g; }
    let b = textureLoad(canopy, vec2(c.x, 2u*c.z+1u), 0);
    if (b.r <= c.y) { return a.a; }
    if (b.b <= c.y) { return b.g; }
    return b.a;
}

@compute @workgroup_size(64)
fn resolve(@builtin(workgroup_id) wg: vec3<u32>, @builtin(num_workgroups) groups: vec3<u32>,
           @builtin(local_invocation_index) lane: u32) {
    let dims = textureDimensions(terrain);
    let grid = (dims + 7u) / 8u;
    let i = wg.x + groups.x * wg.y;
    var brick = i;
    if (params.x == 0u) {
        if (i >= work[1]) { return; }
        brick = work[8u + i];
    } else if (i >= grid.x * grid.y * grid.z) { return; }
    let origin = 8u * vec3(brick % grid.x, (brick / grid.x) % grid.y, brick / (grid.x * grid.y));
    let base = word(brick) & ~511u;
    for (var j = lane; j < 512u; j += 64u) {
        let c = origin + vec3(j & 7u, (j >> 3u) & 7u, j >> 6u);
        if (all(c < dims)) {
            var v = textureLoad(terrain, c, 0);
            if (base != 0u && (v.r & 3u) == 0u) {
                let p = word(base + j);
                if ((p & (1u << 30u)) != 0u && ((p & (1u << 17u)) == 0u || v.g == 0u)) {
                    v.r = (p & 63u) << 2u;
                    v.b = (p >> 6u) & 255u;
                    v.a = 251u + ((p >> 14u) & 7u);
                } else if (params.y != 0u && (p & (1u << 31u)) != 0u) {
                    v.b = (transmission(c) * 15u + 127u) / 255u;
                }
            }
            textureStore(resolved, c, v);
        }
    }
}

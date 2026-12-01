// One invocation per 2x2 tile. Skip zero sums in empty regions.
@group(0) @binding(0) var writes: texture_2d<f32>;
struct Counts {
    header: vec4<u32>,
    n: array<atomic<u32>>,
}
@group(0) @binding(1) var<storage, read_write> counts: Counts;

@compute @workgroup_size(8, 8)
fn totalWrites(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(writes);
    var total = 0u;
    var limited = 0u;
    for (var y = 0u; y < 2u; y++) {
        for (var x = 0u; x < 2u; x++) {
            let p = 2u * id.xy + vec2(x, y);
            if (all(p < size)) {
                let n = u32(textureLoad(writes, p, 0).r);
                total += n;
                limited += u32(n >= 2048u);
            }
        }
    }
    if (total > 0u) { atomicAdd(&counts.n[10], total); }
    if (limited > 0u) { atomicAdd(&counts.n[11], limited); }
}

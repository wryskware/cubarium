// One group publishes an 8³ page from the resolved claim bins. The directory
// carries its eight occupied 4³ subblocks. Separate jobs publish 16³ skip bits.
@group(0) @binding(0) var<uniform> dims: vec4<u32>;
@group(0) @binding(1) var<storage, read> jobs: array<vec4<u32>>;
@group(0) @binding(2) var<storage, read> offsets: array<u32>;
@group(0) @binding(3) var<storage, read> bins: array<vec4<u32>>;
@group(0) @binding(4) var<storage, read> marks: array<u32>;
@group(0) @binding(5) var atlas: texture_storage_2d<rg32uint, write>;
var<workgroup> cells: array<u32, 512>;
var<workgroup> slots: array<u32, 512>;
var<workgroup> handles: array<u32, 512>;
var<workgroup> occupied: atomic<u32>;

fn storeWord(i: u32, v: u32, handle: u32) {
    let w = textureDimensions(atlas).x;
    textureStore(atlas, vec2(i % w, i / w), vec4(v, handle, 0u, 0u));
}

@compute @workgroup_size(64)
fn publish(@builtin(workgroup_id) group: vec3<u32>, @builtin(local_invocation_index) lane: u32) {
    let job = jobs[group.x];
    if (job.z != 0u || job.y == 0u) {
        if (lane == 0u) { storeWord(job.x, job.y, 0u); }
        return;
    }
    let b = job.x;
    let bw = (dims.x + 7u) / 8u;
    let bh = (dims.y + 7u) / 8u;
    let origin = 8u * vec3(b % bw, (b / bw) % bh, b / (bw * bh));
    for (var i = offsets[2u * b] + lane; i < offsets[2u * b + 1u]; i += 64u) {
        let e = bins[i];
        if ((e.y & 64u) != 0u) {
            slots[e.x & 511u] = e.x >> 12u;
            handles[e.x & 511u] = e.z + 1u;
            cells[e.x & 511u] = (e.y & 0x00ffff3fu) | (1u << 30u) | (((e.x >> 9u) & 7u) << 24u);
        }
    }
    workgroupBarrier();
    for (var c = lane; c < 512u; c += 64u) {
        let local = vec3(c & 7u, (c >> 3u) & 7u, c >> 6u);
        let xyz = origin + local;
        var word = cells[c];
        if (all(xyz < dims.xyz)) {
            let mark = marks[xyz.x + dims.x * (xyz.y + dims.y * xyz.z)];
            let present = (mark & (1u << 24u)) != 0u;
            let priority = (word >> 24u) & 7u;
            if (present && ((mark & (1u << 25u)) != 0u || priority >= 3u || (priority == 2u && (mark & 7u) == 0u))) {
                word = 0u;
            }
            if (present && (mark & (1u << 26u)) != 0u) { word |= 1u << 31u; }
        }
        if ((word & (1u << 30u)) != 0u) {
            let sub = local / 4u;
            atomicOr(&occupied, 1u << (sub.x + 2u * sub.y + 4u * sub.z));
        }
        // Two words: life(6), shade(8), role(3), leaving, slot low(12),
        // present, canopy mark; physical handle+1(24) and the slot high bits.
        let slot = slots[c];
        let packed = (word & 63u) | (((word >> 8u) & 255u) << 6u)
            | ((((word >> 16u) & 255u) - 251u) & 7u) << 14u
            | select(0u, 1u << 17u, ((word >> 24u) & 7u) == 2u)
            | ((slot & 4095u) << 18u) | (word & 0xc0000000u);
        storeWord(job.y + c, packed, handles[c] | ((slot >> 12u) << 24u));
    }
    workgroupBarrier();
    if (lane == 0u) { storeWord(b, job.y | atomicLoad(&occupied), 0u); }
}

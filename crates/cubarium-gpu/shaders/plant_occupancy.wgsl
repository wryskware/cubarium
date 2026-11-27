// One group publishes an 8³ page from the resolved claim bins. The directory texel
// carries the page with its eight 4³ subblocks holding a part that may stop the sun (r),
// and those holding a drawn part (g), as `rcore_bricks.wgsl` sorts them. Separate jobs
// publish a 16³ block's two flags from its eight pages' bins (r sun, g drawn).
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
var<workgroup> sunlit: atomic<u32>;
fn storeWord(i: u32, v: u32, handle: u32) {
    let w = textureDimensions(atlas).x;
    textureStore(atlas, vec2(i % w, i / w), vec4(v, handle, 0u, 0u));
}

// Whether a winner (its priority) keeps cell `xyz` against the mark lane there.
fn kept(xyz: vec3<u32>, priority: u32) -> bool {
    if (any(xyz >= dims.xyz)) { return true; }
    let mark = marks[xyz.x + dims.x * (xyz.y + dims.y * xyz.z)];
    let present = (mark & (1u << 24u)) != 0u;
    return !(present && ((mark & (1u << 25u)) != 0u || priority >= 3u || (priority == 2u && (mark & 7u) == 0u)));
}

// `rcore_bricks.wgsl`'s bits 2 and 4 of a part.
fn drawnPart(part: u32) -> bool { return part >= 1u && part <= 6u; }
fn sunPart(part: u32) -> bool { return drawnPart(part) && part != 4u; }

// A 16³ block's flags: every kept winner of its (up to) eight 8³ bricks.
fn parent(job: vec4<u32>, lane: u32) {
    let bw = (dims.x + 7u) / 8u;
    let bh = (dims.y + 7u) / 8u;
    let bd = (dims.z + 7u) / 8u;
    let cw = (bw + 1u) / 2u;
    let ch = (bh + 1u) / 2u;
    let k = job.x - bw * bh * bd;
    let p = vec3(k % cw, (k / cw) % ch, k / (cw * ch));
    for (var j = 0u; j < 8u; j++) {
        let q = 2u * p + vec3(j & 1u, (j >> 1u) & 1u, j >> 2u);
        if (q.x < bw && q.y < bh && q.z < bd) {
            let b = q.x + bw * (q.y + bh * q.z);
            for (var i = offsets[2u * b] + lane; i < offsets[2u * b + 1u]; i += 64u) {
                let e = bins[i];
                let part = e.y & 7u;
                if ((e.y & 64u) != 0u && drawnPart(part)) {
                    let l = e.x & 511u;
                    if (kept(8u * q + vec3(l & 7u, (l >> 3u) & 7u, l >> 6u), (e.x >> 9u) & 7u)) {
                        atomicOr(&occupied, 1u);
                        if (sunPart(part)) { atomicOr(&sunlit, 1u); }
                    }
                }
            }
        }
    }
    workgroupBarrier();
    if (lane == 0u) {
        storeWord(job.x, atomicLoad(&sunlit), atomicLoad(&occupied));
    }
}

@compute @workgroup_size(64)
fn publish(@builtin(workgroup_id) group: vec3<u32>, @builtin(local_invocation_index) lane: u32) {
    let job = jobs[group.x];
    if (job.z != 0u) {
        parent(job, lane);
        return;
    }
    if (job.y == 0u) {
        if (lane == 0u) { storeWord(job.x, 0u, 0u); }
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
            if (!kept(xyz, (word >> 24u) & 7u)) { word = 0u; }
            let mark = marks[xyz.x + dims.x * (xyz.y + dims.y * xyz.z)];
            if ((mark & (1u << 24u)) != 0u && (mark & (1u << 26u)) != 0u) { word |= 1u << 31u; }
        }
        let part = word & 7u;
        let sub = local / 4u;
        let s = sub.x + 2u * sub.y + 4u * sub.z;
        let present = (word & (1u << 30u)) != 0u;
        if (present && drawnPart(part)) {
            atomicOr(&occupied, 1u << s);
            if (sunPart(part)) { atomicOr(&sunlit, 1u << s); }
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
    if (lane == 0u) { storeWord(b, job.y | atomicLoad(&sunlit), atomicLoad(&occupied)); }
}

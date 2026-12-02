// FAR-COVER-2: the far level of the plant cells, drawn into the plant visibility layer
// (`render_core/plant_far.rs`, `render_core/plant_far.wgsl`), composed after
// `rcore_plant_feed.wgsl` under FEED_LIFE. Its draw binds the far buffer at group 1 binding 7
// (`lifeCull`'s place: the far draw reads no cull list), every other binding as the cells'.
//
// One instance a listed block on its lap: the box of its occupied voxels, its faces toward the
// camera. A fragment finds the voxel of the block under it on the face (`farSampleOf`), front
// layer first, then the one behind it where the front is empty or its glyph has a hole there,
// and writes that voxel's own cell and texel, as the cell's draw would have: the shade lights
// it as that cell (its colours, glow and sun), and a pick names that cell's stand. Where no
// voxel of the block is under it, the fragment is discarded (`pc.k.x` 0), or takes the block's
// first occupied voxel (`pc.k.x` 1: the block drawn solid over its box).

const FAR_STORE_AT = 36u;

struct FarV {
    @builtin(position) position: vec4<f32>,
    @location(0) @interpolate(flat) vId: u32,   // entry << 3 | face
    @location(1) world: vec3<f32>,              // the point on the face, lap removed
    @location(2) vDepth: f32,
}

fn farCull() -> FarV {
    var out: FarV;
    out.position = vec4(2.0, -2.0, 2.0, 1.0);
    out.vId = 0u;
    out.world = vec3(0.0);
    out.vDepth = 0.0;
    return out;
}

fn farCorner(at: u32) -> vec3<i32> {
    let packed = lifeCull[at];
    return vec3<i32>(i32(packed & 4095u), i32((packed >> 12u) & 1023u), i32(packed >> 22u));
}

// Voxel `s`'s cell (bit 0 x, bit 1 y, bit 2 z of the block): eight 24-bit indices in six words.
fn farCellIndex(at: u32, s: u32) -> u32 {
    let bit = 24u * (s & 3u);
    let word = at + 2u + 3u * (s >> 2u) + bit / 32u;
    let shift = bit % 32u;
    var v = lifeCull[word] >> shift;
    if (shift > 8u) { v = v | (lifeCull[word + 1u] << (32u - shift)); }
    return v & 0xFFFFFFu;
}

@vertex
fn rcPlantFarVert(@builtin(instance_index) instanceIndex: u32, @builtin(vertex_index) vertexIndex: u32) -> FarV {
    setWorld();
    let word = lifeCull[lifeCull[0] + instanceIndex];
    let entry = word & 0x0FFFFFFFu;
    let lap = word >> 28u;
    let at = FAR_STORE_AT + entry * 8u;
    let mask = lifeCull[at + 1u] & 255u;
    var lo = vec3(2.0);
    var hi = vec3(0.0);
    for (var s = 0u; s < 8u; s++) {
        if ((mask & (1u << s)) != 0u) {
            let d = vec3<f32>(f32(s & 1u), f32((s >> 1u) & 1u), f32(s >> 2u));
            lo = min(lo, d);
            hi = max(hi, d + 1.0);
        }
    }
    let off = vec3(bitcast<f32>(lifeCull[4u + 2u * lap]), 0.0, bitcast<f32>(lifeCull[5u + 2u * lap]));
    let base = vec3<f32>(farCorner(at)) + off;
    let ctr = base + 0.5 * (lo + hi);
    let ext = 0.5 * (hi - lo);
    let vertex = i32(vertexIndex);
    // `rcPlantVert`'s compact faces: of each axis's two, the one toward the camera.
    let dir = select(-life.eye.xyz, life.eye.xyz - ctr, life.eye.w > 0.5);
    let x = select(3, 4, dir.x > 0.0);
    let y = select(5, 1, dir.y > 0.0);
    let z = select(0, 2, dir.z > 0.0);
    let first = min(y, z);
    let last = max(x, y);
    let k = vec3(first, x + y + z - first - last, last)[(vertex % 18) / 6];
    let ni = lifeFaceN(k);
    let n = vec3<f32>(ni);
    let fc = ctr + n * ext;
    var out = farCull();
    if (mask != 0u && lifeFacing(n, fc)) {
        let ab = CORNER[vertex % 6];
        let u = plantFaceU(ni);
        let v = plantFaceV(ni);
        let p = fc + u * (ab.x - 0.5) * 2.0 * dot(abs(u), ext) + v * (0.5 - ab.y) * 2.0 * dot(abs(v), ext);
        out.position = lifeProject(p);
        out.vId = (entry << 3u) | u32(k);
        out.world = p - off;
        out.vDepth = lifeDepth(p);
    }
    return out;
}

// The sample of the block's voxel under the fragment, or false where none shows (see the head).
fn farSampleOf(in: FarV, out: ptr<function, vec2<u32>>, fill: ptr<function, bool>) -> bool {
    let entry = in.vId >> 3u;
    let k = i32(in.vId & 7u);
    let ni = lifeFaceN(k);
    let n = vec3<f32>(ni);
    let at = FAR_STORE_AT + entry * 8u;
    let corner = farCorner(at);
    let mask = lifeCull[at + 1u] & 255u;
    let q0 = clamp(vec3<i32>(floor(in.world - n * 0.5)), corner, corner + vec3(1));
    var found = false;
    for (var layer = 0; layer < 2; layer++) {
        let q = q0 - ni * layer;
        let d = q - corner;
        if (!found && all(d >= vec3(0)) && all(d <= vec3(1))) {
            let s = u32(d.x) | (u32(d.y) << 1u) | (u32(d.z) << 2u);
            let i = farCellIndex(at, s);
            if ((mask & (1u << s)) != 0u && i < arrayLength(&cells)) {
                let c = cells[i];
                var v: vec4<u32>;
                if (plantVoxel(i, c, &v)) {
                    lifeColours(i, c, &v);
                    let rel = in.world - (vec3<f32>(q) + 0.5 + n * 0.5);
                    let uv = vec2(dot(rel, plantFaceU(ni)) + 0.5, 0.5 - dot(rel, plantFaceV(ni)));
                    let du = clamp(i32(floor(uv.x * f32(S))), 0, S - 1);
                    let dv = clamp(i32(floor(uv.y * f32(S))), 0, S - 1);
                    if (!ownCord(v) && (plantHoleFree(v) || rcGlyphOpaque(q, ni, v, rcFrameAt(q, ni, du, dv)))) {
                        *out = plantIdPack(i + 1u, u32(k) | (u32(du) << 3u) | (u32(dv) << 7u), in.vDepth);
                        found = true;
                    }
                }
            }
        }
    }
    *fill = false;
    if (!found && pc.k.x != 0) {
        let s = firstTrailingBit(mask);
        let i = farCellIndex(at, s);
        if (mask != 0u && i < arrayLength(&cells)) {
            *out = plantIdPack(i + 1u, u32(k), in.vDepth);
            found = true;
            *fill = true;
        }
    }
    return found;
}

@fragment
fn rcPlantFarVis(in: FarV) -> @location(0) vec2<u32> {
    rcSetup();
    var out: vec2<u32>;
    var fill = false;
    if (!farSampleOf(in, &out, &fill)) { discard; }
    return out;
}

// The far draw in the visibility pass's counting build (`rcPlantVisCount`'s outputs).
@fragment
fn rcPlantFarVisCount(in: FarV) -> CountedPlant {
    rcSetup();
    plantTally(57u, 1u);
    var out: vec2<u32>;
    var fill = false;
    if (!farSampleOf(in, &out, &fill)) { discard; }
    plantTally(58u, 1u);
    plantTally(59u, u32(fill));
    plantTally(PL_N_WRITTEN, 1u);
    return CountedPlant(out, 1.0);
}

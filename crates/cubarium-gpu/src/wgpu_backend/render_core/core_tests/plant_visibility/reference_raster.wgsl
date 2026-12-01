struct PlantV {
    @builtin(position) position: vec4<f32>,
    @location(0) @interpolate(flat) vId: u32,   // cell << 3 | face
    @location(1) vUV: vec2<f32>,                // across the face, and down from its dv = 0 edge
    @location(2) vDepth: f32,
}

fn plantCull() -> PlantV {
    var out: PlantV;
    out.position = vec4(2.0, -2.0, 2.0, 1.0);
    out.vId = 0u;
    out.vUV = vec2(0.0);
    out.vDepth = 0.0;
    return out;
}

// Face k's across (du) and down-from (toward dv = 0) axes, as `rcFrame`'s.
fn plantFaceU(n: vec3<i32>) -> vec3<f32> {
    if (n.y != 0) { return vec3(1.0, 0.0, 0.0); }
    if (n.z != 0) { return vec3(f32(-n.z), 0.0, 0.0); }
    return vec3(0.0, 0.0, f32(n.x));
}
fn plantFaceV(n: vec3<i32>) -> vec3<f32> {
    if (n.y != 0) { return vec3(0.0, 0.0, 1.0); }
    return vec3(0.0, 1.0, 0.0);
}

@vertex
fn rcPlantVert(@builtin(instance_index) instanceIndex: u32, @builtin(vertex_index) vertexIndex: u32) -> PlantV {
    setWorld();
    let inst = i32(lifeCellOf(instanceIndex));
    let vertex = i32(vertexIndex);
    if (u32(inst) >= arrayLength(&cells)) { return plantCull(); }
    let c = cells[inst];
    if (plantScale(c) <= 0.0) { return plantCull(); }
    var v: vec4<u32>;
    if (!plantVoxel(u32(inst), c, &v)) { return plantCull(); }
    let k = vertex / 6;
    let cord = plantCord(c, v);
    if (cord && k != 0) { return plantCull(); }
    var ab = CORNER[vertex % 6];
    var ctr: vec3<f32>;
    var h: f32;
    plantBox(c, &ctr, &h);
    ctr.x += f32(pc.k.z) * life.k.x;
    // WRAP-RENDER: on a torus this draw's lap in z rides in `k.w` (the world's depth on a ring,
    // which the core's passes do not read).
    if (WRAP_Z) { ctr.z += f32(pc.k.w) * f32(D); }
    let ni = lifeFaceN(k);
    let n = vec3<f32>(ni);
    let fc = ctr + n * h;
    if (!cord && !lifeFacing(n, fc)) { return plantCull(); }
    // A drape cell's card reaches the long wave's swing either side (`plant.vert.wgsl`).
    var span = vec2(0.0, 1.0);
    if (cord && pc.t.w > 0.5) { span = vec2(0.5 - pc.t.w, 0.5 + pc.t.w); }
    ab.x = mix(span.x, span.y, ab.x);
    let p = fc + plantFaceU(ni) * (ab.x - 0.5) * 2.0 * h + plantFaceV(ni) * (0.5 - ab.y) * 2.0 * h;
    var out: PlantV;
    out.position = life.viewProj * vec4(p, 1.0);
    out.vId = (u32(inst) << 3u) | u32(k);
    out.vUV = ab;
    out.vDepth = lifeDepth(p);
    return out;
}

// The sample's words: `rcore_plant_id.wgsl` (prepended).

// A fragment's sample, or false where the glyph or the leaf has a hole (discarded).
fn plantVisOf(in: PlantV, out: ptr<function, vec2<u32>>) -> bool {
    let inst = i32(in.vId >> 3u);
    let k = i32(in.vId & 7u);
    let c = cells[inst];
    var v: vec4<u32>;
    if (!plantVoxel(u32(inst), c, &v)) { return false; }
    lifeColours(u32(inst), c, &v);
    let p = plantCellAt(c);
    let uv = in.vUV;
    if (ownCord(v)) {
        if (!plantCordShows(c, p, uv)) { return false; }
    } else if (uv.x < 0.0 || uv.x >= 1.0) {
        return false;
    }
    let n = lifeFaceN(k);
    let du = clamp(i32(floor(uv.x * f32(S))), 0, S - 1);
    let dv = clamp(i32(floor(uv.y * f32(S))), 0, S - 1);
    if (!rcGlyphOpaque(p, n, v, rcFrameAt(p, n, du, dv))) { return false; }
    let texel = u32(k) | (u32(du) << 3u) | (u32(dv) << 7u);
    *out = plantIdPack(u32(inst + 1), texel, in.vDepth);
    return true;
}

@fragment
fn rcPlantVis(in: PlantV) -> @location(0) vec2<u32> {
    rcSetup();
    var out: vec2<u32>;
    if (!plantVisOf(in, &out)) { discard; }
    return out;
}

// FAR-512: the visibility pass's counting build (`Life::set_counting`), the same samples.
@fragment
fn rcPlantVisCount(in: PlantV) -> @location(0) vec2<u32> {
    rcSetup();
    plantTally(PL_N_FRAGS, 1u);
    var out: vec2<u32>;
    if (!plantVisOf(in, &out)) { discard; }
    plantTally(PL_N_WRITTEN, 1u);
    return out;
}


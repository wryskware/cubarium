// Each workgroup owns one complete row of a 32 × 32 tile, including its fade word.
// jobs starts with the two bank descriptors: each public rcExtra header followed by the shown top.
@group(1) @binding(24) var<storage, read> smJobs: array<u32>;
var<workgroup> smRow: array<u32, 32>;

fn smVector(i: u32) -> vec3<f32> {
    return bitcast<vec3<f32>>(vec3(smJobs[i], smJobs[i+1u], smJobs[i+2u]));
}

fn smOpacity(c: vec3<i32>) -> f32 {
    let v = at(c.x, c.y, c.z);
    if (solidV(v)) { return select(1.0, 0.0, rcHidden(c)); }
    let part = partOf(v);
    if (rcOpaqueMark(v, part)) { return 1.0; }
    if (rcCastingPlant(v, part, c)) { return rcPlantSize(c); }
    return 0.0;
}

fn smRay(o: vec3<f32>, d: vec3<f32>, top: i32, unit: f32) -> u32 {
    // Clip against both the horizontal slab and the open ends of a non-wrapping strip.
    let inv = rcRcp(d);
    var enter = max(0.0, (f32(top) - o.y) / d.y);
    var leave = -o.y / d.y;
    if (!WRAP_Z) {
        if (abs(d.z) > 1e-7) {
            let z0 = -o.z * inv.z;
            let z1 = (f32(D) - o.z) * inv.z;
            enter = max(enter, min(z0, z1));
            leave = min(leave, max(z0, z1));
        } else if (o.z < 0.0 || o.z >= f32(D)) { leave = enter; }
    }
    let start = o + enter * d;
    let st = vec3<i32>(sign(d));
    // ceil(p)-1 is the half-open entry cell along a negative axis, including exact ties.
    var c = select(vec3<i32>(floor(start)), vec3<i32>(ceil(start)) - vec3(1), st < vec3(0));
    c.y = clamp(c.y, 0, top-1);
    if (!WRAP_Z) { c.z = clamp(c.z, 0, D-1); }
    var t = enter;
    var bounds = rcBounds(o, d, inv, st, c);
    var depth = 65535u;
    var fade = 0u;
    var known = vec3(-1);
    while (t < leave && c.y >= 0 && !offZ(c.z)) {
        let brick = rcB1(c);
        if (any(brick != known)) {
            let mask = select(BIT_SUN, BIT_SOLID | BIT_SUN, depth == 65535u);
            var size = 0;
            if ((textureLoad(brick2, rcB2(c), 0).r & mask) == 0u) { size = 16; }
            else if ((textureLoad(brick1, brick, 0).r & mask) == 0u) { size = 4; }
            if (size != 0) {
                let skip = rcSkip(o, d, inv, st, c, size);
                c = skip.c;
                t = skip.t;
                bounds = rcBounds(o, d, inv, st, c);
                continue;
            }
            known = brick;
        }
        let next = min(bounds.x, min(bounds.y, bounds.z));
        if (next > t) {
            let opacity = smOpacity(c);
            if (opacity >= 1.0 && depth == 65535u) {
                depth = u32(clamp(round(t / unit), 0.0, 65534.0));
            }
            if (opacity > 0.0 && opacity < 1.0) { fade = 1u; }
            if (depth != 65535u && fade != 0u) { break; }
        }
        let axes = bounds <= vec3(next);
        c += select(vec3(0), st, axes);
        bounds += select(vec3(0.0), abs(inv), axes);
        t = next;
    }
    return depth | (fade << 16u);
}

@compute @workgroup_size(32)
fn sunMapBuild(@builtin(workgroup_id) group: vec3<u32>, @builtin(local_invocation_index) lane: u32) {
    setWorld();
    let job = smJobs[42u + group.x];
    let h = (job >> 31u) * 21u;
    let tile = job & 0x7fffffffu;
    let width = smJobs[h+1u];
    let across = width / 32u;
    let xy = 32u * vec2(tile % across, tile / across) + vec2(lane, group.y);
    let uv = (vec2<f32>(xy) + vec2(0.5)) / bitcast<f32>(smJobs[h+16u]);
    let origin = smVector(h+13u) + uv.x * smVector(h+7u) + uv.y * smVector(h+10u);
    smRow[lane] = smRay(origin, -smVector(h+4u), i32(smJobs[h+20u]), bitcast<f32>(smJobs[h+17u]));
    workgroupBarrier();
    let pixel = xy.y * width + xy.x;
    if ((lane & 1u) == 0u) {
        rcExtra[smJobs[h+3u] + pixel / 2u] = (smRow[lane] & 65535u) | (smRow[lane+1u] << 16u);
    }
    if (lane == 0u) {
        var flags = 0u;
        for (var i = 0u; i < 32u; i++) { flags |= (smRow[i] >> 16u) << i; }
        rcExtra[smJobs[h+18u] + pixel / 32u] = flags;
    }
}

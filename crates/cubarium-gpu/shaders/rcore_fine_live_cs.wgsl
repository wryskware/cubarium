// FINE-RIG Arm LIVE (live voxelising; Wrysk's idea of 2026-10-10, design/backlog.md §16):
// every frame each drawn instance's rigged mesh is skinned by its pose's bone rows (the rows
// Arm SKIN bends its voxels by: `fine_pose`, model frame, world voxels) and voxelised afresh
// onto a world-axis-aligned lattice at its level's voxel (upright cubes; it moves voxel by
// voxel), coloured from the mesh, and its open faces listed for the fine pass to draw
// (`rcore_fine_live.wgsl`). `crate::fine_live` holds the CPU reference of each rule.
//
// One job is one instance at one level and layer (a change of level or of style fading draws
// two). Passes, each one dispatch over every job (the job is the workgroup's y):
//
// 1. `liveSkin`: each vertex by linear blend skinning (its weighted joints' rows), into the
//    job's box coordinates.
// 2. `liveBits`: each triangle sets the bit of every voxel of its box it touches (the box /
//    triangle separating axes, `fine_live::tri_box`): a closed mesh gives a closed shell.
// 3. `liveCompact`: each word of 32 bits (along x) gets the voxel list's slots of its set bits.
// 4. `liveArgs` (one thread, `mode` 0): the faces pass's dispatch from the voxel count.
// 5. `liveColour`: each triangle again; every voxel it touches takes the mesh colour at the
//    voxel's middle from the nearest triangle (an atomic max of nearness over colour).
// 6. `liveFaces`: each listed voxel's open faces (no set neighbour), with the AO crease of its
//    open plane as `fine::Grid::faces` gives it.
// 7. `liveArgs` (`mode` 1): the draw's vertex count from the face count.

struct LiveVert {
    pos: vec4<f32>,    // rest position, model frame (world voxels)
    info: vec4<u32>,   // x: colour (sRGB, r in the low byte), y: joints, z: weights (u8 x 4), -
}

struct LiveJob {
    r0: vec4<f32>,     // model frame (world voxels) -> box coordinates, rows
    r1: vec4<f32>,
    r2: vec4<f32>,
    origin: vec4<f32>, // the box's first corner in the world (voxels, its first lap); w: the voxel edge
    dims: vec4<u32>,   // the box's voxels a side; w: words a row
    mesh: vec4<u32>,   // first vertex, vertices, first triangle, triangles
    k: vec4<u32>,      // first skinned vertex, first bit word, layer B (bit 0) | laps in view << 1, figure (local)
    bone: vec4<u32>,   // x: its first row in `liveRows` (three vec4s a bone), -
}

struct LivePush {
    k: vec4<u32>,      // jobs, mode (`liveArgs`), -, -
}
var<immediate> lp: LivePush;

@group(0) @binding(0) var<storage, read> liveVerts: array<LiveVert>;
@group(0) @binding(1) var<storage, read> liveTris: array<u32>;
// Three rows `[m0, m1, m2, t]` a bone, model frame: a rest point p goes to M p + t.
@group(0) @binding(2) var<storage, read> liveRows: array<vec4<f32>>;
@group(0) @binding(3) var<storage, read> liveJobs: array<LiveJob>;
@group(0) @binding(4) var<storage, read_write> liveSkinned: array<vec4<f32>>;
@group(0) @binding(5) var<storage, read_write> liveBitsW: array<atomic<u32>>;
@group(0) @binding(6) var<storage, read_write> liveBase: array<u32>;
// Per listed voxel: x | y << 10 | z << 20 in its box, its job.
@group(0) @binding(7) var<storage, read_write> liveVox: array<vec2<u32>>;
@group(0) @binding(8) var<storage, read_write> liveVoxColour: array<atomic<u32>>;
// Per face: its voxel (as `liveVox`), face | crease << 3 | job << 11, colour (sRGB), -.
@group(0) @binding(9) var<storage, read_write> liveFacesW: array<vec4<u32>>;
// 0: voxels listed (asked), 1: faces (asked), 2: voxels past the room, 3: faces past it,
// 4: triangles skipped as too large.
@group(0) @binding(10) var<storage, read_write> liveCount: array<atomic<u32>>;
// `liveArgs`'s own group (an indirect buffer is not bound where it is used): 0..2 the faces
// pass's dispatch, 4..7 the draw's.
@group(1) @binding(0) var<storage, read_write> liveArgsOut: array<u32>;

const LIVE_MAX_VOX: u32 = 2097152u;
const LIVE_MAX_FACES: u32 = 2097152u;
const LIVE_MAX_TRI_VOXELS: u32 = 65536u;
const LIVE_NONE: u32 = 0xffffffffu;

fn liveByte(w: u32, k: u32) -> u32 { return (w >> (8u * k)) & 255u; }

@compute @workgroup_size(256)
fn liveSkin(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (gid.y >= lp.k.x) { return; }
    let job = liveJobs[gid.y];
    let v = gid.x;
    if (v >= job.mesh.y) { return; }
    let vert = liveVerts[job.mesh.x + v];
    var sum = 0.0;
    for (var k = 0u; k < 4u; k++) { sum += f32(liveByte(vert.info.z, k)); }
    var b0 = vec4(0.0);
    var b1 = vec4(0.0);
    var b2 = vec4(0.0);
    for (var k = 0u; k < 4u; k++) {
        let w8 = liveByte(vert.info.z, k);
        if (w8 == 0u) { continue; }
        let row = job.bone.x + 3u * liveByte(vert.info.y, k);
        let w = f32(w8) / sum;
        b0 += w * liveRows[row];
        b1 += w * liveRows[row + 1u];
        b2 += w * liveRows[row + 2u];
    }
    let r = vec4(vert.pos.xyz, 1.0);
    let p = vec3(dot(b0, r), dot(b1, r), dot(b2, r));
    let q = vec3(dot(job.r0.xyz, p) + job.r0.w, dot(job.r1.xyz, p) + job.r1.w, dot(job.r2.xyz, p) + job.r2.w);
    liveSkinned[job.k.x + v] = vec4(q, 0.0);
}

// `fine_live::tri_box`: whether the triangle (relative to a cube's middle) touches the cube of
// half-edge h.
fn liveTriBox(v0: vec3<f32>, v1: vec3<f32>, v2: vec3<f32>, h: f32) -> bool {
    let lo = min(min(v0, v1), v2);
    let hi = max(max(v0, v1), v2);
    if (any(lo > vec3(h)) || any(hi < vec3(-h))) { return false; }
    let e0 = v1 - v0;
    let e1 = v2 - v1;
    let e2 = v0 - v2;
    let n = cross(e0, e1);
    if (abs(dot(n, v0)) > h * (abs(n.x) + abs(n.y) + abs(n.z))) { return false; }
    // SHADER-3070: no return inside the loops (`rtx3070_rules.rs`): a separating axis ends both.
    var overlaps = true;
    for (var i = 0u; i < 3u; i++) {
        var e = e0;
        if (i == 1u) { e = e1; }
        if (i == 2u) { e = e2; }
        for (var k = 0u; k < 3u; k++) {
            var axis = vec3(0.0);
            axis[k] = 1.0;
            let a = cross(axis, e);
            let p = vec3(dot(a, v0), dot(a, v1), dot(a, v2));
            let r = h * (abs(a.x) + abs(a.y) + abs(a.z));
            if (min(min(p.x, p.y), p.z) > r || max(max(p.x, p.y), p.z) < -r) { overlaps = false; break; }
        }
        if (!overlaps) { break; }
    }
    return overlaps;
}

fn liveWord(job: LiveJob, p: vec3<u32>) -> u32 {
    return job.k.y + (p.z * job.dims.y + p.y) * job.dims.w + (p.x >> 5u);
}

fn liveSet(job: LiveJob, p: vec3<i32>) -> bool {
    if (any(p < vec3(0)) || any(vec3<u32>(p) >= job.dims.xyz)) { return false; }
    let q = vec3<u32>(p);
    return ((atomicLoad(&liveBitsW[liveWord(job, q)]) >> (q.x & 31u)) & 1u) == 1u;
}

fn liveUnpack(c: u32) -> vec4<f32> {
    return vec4(f32(c & 255u), f32((c >> 8u) & 255u), f32((c >> 16u) & 255u), 0.0);
}

// The mesh colour at m (a voxel's middle) on triangle (a, b, c), and how near its plane m is
// (255 on it), as one word that an atomic max takes the nearest triangle's colour by.
fn liveColourKey(m: vec3<f32>, a: vec3<f32>, b: vec3<f32>, c: vec3<f32>, ca: u32, cb: u32, cc: u32) -> u32 {
    let n = cross(b - a, c - a);
    let nn = dot(n, n);
    var w = vec3(1.0 / 3.0);
    var dist = 0.0;
    if (nn > 1e-12) {
        dist = abs(dot(n, m - a)) / sqrt(nn);
        let wb = dot(cross(m - a, c - a), n) / nn;
        let wc = dot(cross(b - a, m - a), n) / nn;
        w = max(vec3(1.0 - wb - wc, wb, wc), vec3(0.0));
        w = w / max(w.x + w.y + w.z, 1e-6);
    }
    let rgb = liveUnpack(ca) * w.x + liveUnpack(cb) * w.y + liveUnpack(cc) * w.z;
    let q = vec3<u32>(clamp(round(rgb.xyz), vec3(0.0), vec3(255.0)));
    let near = 255u - u32(clamp(dist / 0.9, 0.0, 1.0) * 255.0);
    return (near << 24u) | q.x | (q.y << 8u) | (q.z << 16u);
}

// Every voxel of the job's box triangle `t` touches: its bit set (`colour` false) or its listed
// slot given the triangle's colour key (true).
fn liveTri(job: LiveJob, t: u32, colour: bool) {
    let o = 3u * (job.mesh.z + t);
    let ia = liveTris[o];
    let ib = liveTris[o + 1u];
    let ic = liveTris[o + 2u];
    let a = liveSkinned[job.k.x + ia].xyz;
    let b = liveSkinned[job.k.x + ib].xyz;
    let c = liveSkinned[job.k.x + ic].xyz;
    let top = vec3<i32>(job.dims.xyz) - vec3(1);
    let lo = max(vec3<i32>(floor(min(min(a, b), c))), vec3(0));
    let hi = min(vec3<i32>(floor(max(max(a, b), c))), top);
    if (any(hi < lo)) { return; }
    let span = vec3<u32>(hi - lo + vec3(1));
    if (span.x * span.y * span.z > LIVE_MAX_TRI_VOXELS) {
        if (!colour) { atomicAdd(&liveCount[4], 1u); }
        return;
    }
    var ca = 0u;
    var cb = 0u;
    var cc = 0u;
    if (colour) {
        ca = liveVerts[job.mesh.x + ia].info.x;
        cb = liveVerts[job.mesh.x + ib].info.x;
        cc = liveVerts[job.mesh.x + ic].info.x;
    }
    for (var z = lo.z; z <= hi.z; z++) {
        for (var y = lo.y; y <= hi.y; y++) {
            for (var x = lo.x; x <= hi.x; x++) {
                let m = vec3(f32(x), f32(y), f32(z)) + vec3(0.5);
                if (!liveTriBox(a - m, b - m, c - m, 0.5)) { continue; }
                let p = vec3<u32>(vec3(x, y, z));
                let word = liveWord(job, p);
                let bit = 1u << (p.x & 31u);
                if (!colour) {
                    atomicOr(&liveBitsW[word], bit);
                } else {
                    let base = liveBase[word];
                    if (base == LIVE_NONE) { continue; }
                    let below = atomicLoad(&liveBitsW[word]) & (bit - 1u);
                    atomicMax(&liveVoxColour[base + countOneBits(below)], liveColourKey(m, a, b, c, ca, cb, cc));
                }
            }
        }
    }
}

@compute @workgroup_size(256)
fn liveBits(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (gid.y >= lp.k.x) { return; }
    let job = liveJobs[gid.y];
    if (gid.x >= job.mesh.w) { return; }
    liveTri(job, gid.x, false);
}

@compute @workgroup_size(256)
fn liveColour(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (gid.y >= lp.k.x) { return; }
    let job = liveJobs[gid.y];
    if (gid.x >= job.mesh.w) { return; }
    liveTri(job, gid.x, true);
}

@compute @workgroup_size(256)
fn liveCompact(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (gid.y >= lp.k.x) { return; }
    let job = liveJobs[gid.y];
    let words = job.dims.w * job.dims.y * job.dims.z;
    let w = gid.x;
    if (w >= words) { return; }
    let bits = atomicLoad(&liveBitsW[job.k.y + w]);
    if (bits == 0u) {
        liveBase[job.k.y + w] = LIVE_NONE;
        return;
    }
    let n = countOneBits(bits);
    let slot = atomicAdd(&liveCount[0], n);
    if (slot + n > LIVE_MAX_VOX) {
        liveBase[job.k.y + w] = LIVE_NONE;
        atomicAdd(&liveCount[2], n);
        return;
    }
    liveBase[job.k.y + w] = slot;
    let row = w / job.dims.w;
    let x0 = (w % job.dims.w) * 32u;
    let y = row % job.dims.y;
    let z = row / job.dims.y;
    var rest = bits;
    var r = 0u;
    loop {
        if (rest == 0u) { break; }
        let b = firstTrailingBit(rest);
        rest &= rest - 1u;
        liveVox[slot + r] = vec2((x0 + b) | (y << 10u) | (z << 20u), gid.y);
        atomicStore(&liveVoxColour[slot + r], 0u);
        r++;
    }
}

@compute @workgroup_size(1)
fn liveArgs() {
    if (lp.k.y == 0u) {
        let n = min(atomicLoad(&liveCount[0]), LIVE_MAX_VOX);
        liveArgsOut[0] = (n + 255u) / 256u;
        liveArgsOut[1] = 1u;
        liveArgsOut[2] = 1u;
    } else {
        let n = min(atomicLoad(&liveCount[1]), LIVE_MAX_FACES);
        liveArgsOut[4] = 6u * n;
        liveArgsOut[5] = 1u;
        liveArgsOut[6] = 0u;
        liveArgsOut[7] = 0u;
    }
}

// `fine::Grid::faces`'s tables: each face's direction and its open plane's axes, and the
// crease mask's bits (open-plane neighbours at (du, dv)).
const LN = array(vec3(-1, 0, 0), vec3(1, 0, 0), vec3(0, -1, 0), vec3(0, 1, 0), vec3(0, 0, -1), vec3(0, 0, 1));
const LU = array(vec3(0, 0, -1), vec3(0, 0, 1), vec3(1, 0, 0), vec3(1, 0, 0), vec3(1, 0, 0), vec3(-1, 0, 0));
const LV = array(vec3(0, 1, 0), vec3(0, 1, 0), vec3(0, 0, -1), vec3(0, 0, 1), vec3(0, 1, 0), vec3(0, 1, 0));
const LE = array(vec2(-1, 0), vec2(1, 0), vec2(0, -1), vec2(0, 1), vec2(-1, -1), vec2(1, -1), vec2(-1, 1), vec2(1, 1));

var<workgroup> liveWgCount: atomic<u32>;
var<workgroup> liveWgBase: u32;

@compute @workgroup_size(256)
fn liveFaces(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    if (li == 0u) { atomicStore(&liveWgCount, 0u); }
    workgroupBarrier();
    let total = min(atomicLoad(&liveCount[0]), LIVE_MAX_VOX);
    let s = gid.x;
    var open = 0u;
    var v = vec2(0u);
    var p = vec3(0);
    var job: LiveJob;
    if (s < total) {
        v = liveVox[s];
        job = liveJobs[v.y];
        p = vec3(i32(v.x & 1023u), i32((v.x >> 10u) & 1023u), i32((v.x >> 20u) & 1023u));
        for (var f = 0u; f < 6u; f++) {
            if (!liveSet(job, p + LN[f])) { open |= 1u << f; }
        }
    }
    let n = countOneBits(open);
    var local = 0u;
    if (n > 0u) { local = atomicAdd(&liveWgCount, n); }
    workgroupBarrier();
    if (li == 0u) {
        let c = atomicLoad(&liveWgCount);
        var base = 0u;
        if (c > 0u) { base = atomicAdd(&liveCount[1], c); }
        liveWgBase = base;
    }
    workgroupBarrier();
    if (n == 0u) { return; }
    let first = liveWgBase + local;
    let colour = atomicLoad(&liveVoxColour[s]) & 0xffffffu;
    var at = first;
    for (var f = 0u; f < 6u; f++) {
        if (((open >> f) & 1u) == 0u) { continue; }
        if (at >= LIVE_MAX_FACES) {
            atomicAdd(&liveCount[3], 1u);
            at++;
            continue;
        }
        let q = p + LN[f];
        var crease = 0u;
        for (var e = 0u; e < 8u; e++) {
            let r = q + LE[e].x * LU[f] + LE[e].y * LV[f];
            if (liveSet(job, r)) { crease |= 1u << e; }
        }
        liveFacesW[at] = vec4(v.x, f | (crease << 3u) | (v.y << 11u), colour, 0u);
        at++;
    }
}

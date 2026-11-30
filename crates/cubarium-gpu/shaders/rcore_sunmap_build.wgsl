// Each workgroup owns one complete row of a 32 × 32 tile, including its fade and near words.
// jobs starts with the two bank descriptors: each public rcExtra header (the shown top its
// word 20, the near bits' first word its word 21).
//
// SUN-MAP-EDGES: a texel is more than the line through its centre. Its near bit says whether,
// within `rw` voxels of that line along each world axis (as far as a line through the texel's
// own square lies from it, so the nearest texel's line is that near any asker's own), a cell that stops any sun stands in front of the plane the line
// lands on: the lattice plane of the face through which it enters its first whole caster.
// Where the bit is clear, every line that near meets nothing in front of that plane, and the
// reader may call a point in front of it lit (`rcore.wgsl` `rcSunMap`). `sun_map/model.rs` is
// this walk on the CPU, step for step.
@group(1) @binding(24) var<storage, read> smJobs: array<u32>;
var<workgroup> smRow: array<u32, 32>;

// Half a texel (texels), a little over for f32, and that much more (voxels).
const SM_REACH = 0.505;
const SM_REACH_F32 = 0.002;
const SM_BIG = 1e30;

fn smVector(i: u32) -> vec3<f32> {
    return bitcast<vec3<f32>>(vec3(smJobs[i], smJobs[i+1u], smJobs[i+2u]));
}

fn smOf(v: vec3<i32>, i: i32) -> i32 { return select(select(v.z, v.y, i == 1), v.x, i == 0); }
fn smOfF(v: vec3<f32>, i: i32) -> f32 { return select(select(v.z, v.y, i == 1), v.x, i == 0); }
fn smOfB(v: vec3<bool>, i: i32) -> bool { return select(select(v.z, v.y, i == 1), v.x, i == 0); }

struct SmBox {
    lo: vec3<i32>,
    hi: vec3<i32>,
}
// The `B`^3 brick holding `c`, in `c`'s lap, cut at the seam as `rcSkip` cuts it.
fn smBrick(c: vec3<i32>, B: i32) -> SmBox {
    let wx = wrapX(c.x);
    let bx = (wx / B) * B;
    var b: SmBox;
    b.lo = vec3(c.x - (wx - bx), (c.y / B) * B, (c.z / B) * B);
    b.hi = b.lo + vec3(min(B, W - bx), B, B);
    if (WRAP_Z) {
        let wz = wrapZ(c.z);
        let bz = (wz / B) * B;
        b.lo.z = c.z - (wz - bz);
        b.hi.z = b.lo.z + min(B, D - bz);
    }
    return b;
}

// What stands within `rw` of the line (on every axis) while it is in the box `lo..hi`, from
// `t0` to `t1`: a cell (B = 1) or a `B`^3 brick. `ahead` and `behind` are when the line
// crosses the box's planes in front of and behind it on each axis; it is within `rw` of the
// plane ahead from `ahead - w` on and of the one behind until `behind + w` (`w` is `rw` over
// its speed on the axis; on an axis it keeps its place on, always or never). A neighbour of
// the box across one, two or three planes is within reach while the line is within `rw` of
// all of them at once.
// - B = 1: x is 1 where a neighbour cell stops any sun (`rcOpacity`), yzw the least index of
//   such cells along each axis in the line's direction. The cell the line came from (across
//   axis `came`) and the one it goes to (across `exit`) are not looked at here: the walk
//   looks at each as the line's own.
// - B > 1: x is 1 where a neighbour brick below the shown top holds anything (`mask`).
fn smAround(o: vec3<f32>, d: vec3<f32>, st: vec3<i32>, lo: vec3<i32>, hi: vec3<i32>, ahead: vec3<f32>, behind: vec3<f32>, t0: f32, t1: f32, B: i32, rw: vec3<f32>, w: vec3<f32>, came: i32, exit: i32, top: i32) -> vec4<i32> {
    let moves = abs(d) > vec3(1e-7);
    let nearHi = vec3<f32>(hi) - o < rw;
    let nearLo = o - vec3<f32>(lo) < rw;
    // Each axis's neighbour ahead (above, on an axis the line keeps its place on) ...
    let off1 = select(vec3(1), st, moves);
    let from1 = select(select(vec3(SM_BIG), vec3(-SM_BIG), nearHi), ahead - w, moves);
    let until1 = select(select(vec3(-SM_BIG), vec3(SM_BIG), nearHi), vec3(SM_BIG), moves);
    // ... and behind (below).
    let off2 = select(vec3(-1), -st, moves);
    let from2 = select(select(vec3(SM_BIG), vec3(-SM_BIG), nearLo), vec3(-SM_BIG), moves);
    let until2 = select(select(vec3(-SM_BIG), vec3(SM_BIG), nearLo), behind + w, moves);
    let ok1 = (from1 <= vec3(t1)) & (until1 >= vec3(t0));
    let ok2 = (from2 <= vec3(t1)) & (until2 >= vec3(t0));
    let mask = BIT_SOLID | BIT_SUN;
    var found = 0;
    var least = vec3(0x7fffffff);
    for (var ix = 0; ix < 3; ix++) {
        if ((ix == 1 && !ok1.x) || (ix == 2 && !ok2.x)) { continue; }
        for (var iy = 0; iy < 3; iy++) {
            if ((iy == 1 && !ok1.y) || (iy == 2 && !ok2.y)) { continue; }
            for (var iz = 0; iz < 3; iz++) {
                if ((iz == 1 && !ok1.z) || (iz == 2 && !ok2.z)) { continue; }
                let pick = vec3(ix, iy, iz);
                if (all(pick == vec3(0)) || (B > 1 && found != 0)) { continue; }
                let is1 = pick == vec3(1);
                let is2 = pick == vec3(2);
                let fro = select(select(vec3(-SM_BIG), from2, is2), from1, is1);
                let til = select(select(vec3(SM_BIG), until2, is2), until1, is1);
                if (max(t0, max(fro.x, max(fro.y, fro.z))) > min(t1, min(til.x, min(til.y, til.z)))) { continue; }
                let off = select(select(vec3(0), off2, is2), off1, is1);
                if (B == 1) {
                    let alone = i32(ix != 0) + i32(iy != 0) + i32(iz != 0);
                    if (alone == 1 && ((smOf(pick, came) == 2 && smOfB(moves, came)) || (smOf(pick, exit) == 1 && smOfB(moves, exit)))) { continue; }
                    let n = lo + off;
                    if (rcOpacity(n) > 0.0) {
                        found = 1;
                        least = min(least, n * st);
                    }
                } else {
                    // A cell of the neighbour brick: just past this one's face on each axis
                    // it lies across.
                    let rep = select(select(lo, lo - vec3(1), off < vec3(0)), hi, off > vec3(0));
                    if (rep.y >= 0 && rep.y < top && !offZ(rep.z)) {
                        var bits = 0u;
                        if (B == 16) { bits = textureLoad(brick2, rcB2(rep), 0).r; } else { bits = textureLoad(brick1, rcB1(rep), 0).r; }
                        if ((bits & mask) != 0u) { found = 1; }
                    }
                }
            }
        }
    }
    return vec4(found, least);
}

// Whether the line may skip the `B`^3 brick holding `c` (itself empty) from `t`: no brick it
// comes within `rw` of on the way through holds anything.
fn smClear(o: vec3<f32>, d: vec3<f32>, inv: vec3<f32>, st: vec3<i32>, c: vec3<i32>, B: i32, t: f32, rw: vec3<f32>, w: vec3<f32>, top: i32) -> bool {
    let b = smBrick(c, B);
    let fwd = st > vec3(0);
    let moves = abs(d) > vec3(1e-7);
    let ahead = select(vec3(SM_BIG), (vec3<f32>(select(b.lo, b.hi, fwd)) - o) * inv, moves);
    let behind = select(vec3(-SM_BIG), (vec3<f32>(select(b.hi, b.lo, fwd)) - o) * inv, moves);
    let t1 = min(ahead.x, min(ahead.y, ahead.z));
    return smAround(o, d, st, b.lo, b.hi, ahead, behind, t, t1, B, rw, w, 0, 0, top).x == 0;
}

// The texel of the line from `o` (on the sun-side plane) along `d` (away from the sun): the
// depth of its first whole caster, bit 16 its fade bit, bit 17 its near bit.
fn smRay(o: vec3<f32>, d: vec3<f32>, top: i32, unit: f32, rw: vec3<f32>) -> u32 {
    let inv = rcRcp(d);
    let st = vec3<i32>(sign(d));
    let w = rw * abs(inv);
    // The walk starts a cell above the cut and ends a cell below the floor (and a cell past
    // each open end of a non-wrapping strip), all open: a line within reach of this one may
    // be in the world where this one is not yet, or no longer.
    var enter = max(0.0, (f32(top) + 1.0 - o.y) / d.y);
    var leave = (-1.0 - o.y) / d.y;
    var axis = 1;
    if (!WRAP_Z) {
        if (abs(d.z) > 1e-7) {
            let z0 = (-1.0 - o.z) * inv.z;
            let z1 = (f32(D) + 1.0 - o.z) * inv.z;
            if (min(z0, z1) > enter) {
                enter = min(z0, z1);
                axis = 2;
            }
            leave = min(leave, max(z0, z1));
        } else if (o.z < -1.0 || o.z >= f32(D) + 1.0) { leave = enter; }
    }
    let start = o + enter * d;
    // ceil(p)-1 is the half-open entry cell along a negative axis, including exact ties.
    var c = select(vec3<i32>(floor(start)), vec3<i32>(ceil(start)) - vec3(1), st < vec3(0));
    c.y = clamp(c.y, -1, top);
    if (!WRAP_Z) { c.z = clamp(c.z, -1, D); }
    var t = enter;
    var bounds = rcBounds(o, d, inv, st, c);
    var depth = 65535u;
    var fade = 0u;
    // A reach of a voxel or more looks past a cell's neighbours: no texel is sure.
    var near = select(0u, 1u, any(rw >= vec3(1.0)));
    // The least index along each axis (in the line's direction) of a cell within reach that
    // stops any sun, and whether there is one.
    var least = vec3(0x7fffffff);
    var some = false;
    var hitAxis = 0;
    var hitIndex = 0;
    var tStop = 0.0;
    var known = vec3(-1);
    let mask = BIT_SOLID | BIT_SUN;
    while (t < leave && c.y >= -1 && (WRAP_Z || (c.z >= -1 && c.z <= D))) {
        let inside = c.y >= 0 && c.y < top && !offZ(c.z);
        let looking = depth == 65535u || t < tStop;
        if (inside && depth == 65535u) {
            let brick = rcB1(c);
            if (any(brick != known)) {
                var size = 0;
                if ((textureLoad(brick2, rcB2(c), 0).r & mask) == 0u && (near != 0u || smClear(o, d, inv, st, c, 16, t, rw, w, top))) { size = 16; }
                else if ((textureLoad(brick1, brick, 0).r & mask) == 0u && (near != 0u || smClear(o, d, inv, st, c, 4, t, rw, w, top))) { size = 4; }
                if (size != 0) {
                    let skip = rcSkip(o, d, inv, st, c, size);
                    c = skip.c;
                    t = skip.t;
                    axis = skip.axis;
                    bounds = rcBounds(o, d, inv, st, c);
                    continue;
                }
                known = brick;
            }
        }
        // The next step, in `rcSun`'s order (x, then y, then z on ties): one axis a step, so
        // each cell is entered through one face.
        let exit = select(select(2, 1, bounds.y < bounds.z), 0, bounds.x < bounds.y && bounds.x < bounds.z);
        let next = smOfF(bounds, exit);
        var opacity = 0.0;
        if (inside) { opacity = rcOpacity(c); }
        if (depth == 65535u) {
            if (opacity >= 1.0) {
                let units = round(t / unit);
                // A depth past the range would be read as another: never sure.
                if (units > 65534.0) { near = 1u; }
                depth = u32(clamp(units, 0.0, 65534.0));
                hitAxis = axis;
                hitIndex = smOf(c * st, axis);
                tStop = t + smOfF(w, axis);
            } else if (opacity > 0.0) { fade = 1u; }
        }
        if (looking && near == 0u) {
            let found = smAround(o, d, st, c, c + vec3(1), bounds, bounds - abs(inv), t, next, 1, rw, w, axis, exit, top);
            if (found.x != 0) {
                some = true;
                least = min(least, found.yzw);
            }
        }
        // Past the first whole caster nothing more is asked of the line once it has gone its
        // reach beyond the plane it landed on.
        if (depth != 65535u && next >= tStop) { break; }
        c += select(vec3(0), st, vec3(exit) == vec3(0, 1, 2));
        // Each cell's bounds afresh from its own planes: a bound stepped by adding the same
        // number drifts the same way every step (up to half a unit in the last place of a `t`
        // that starts thousands of voxels up the sun), and with it the line the walk follows.
        bounds = rcBounds(o, d, inv, st, c);
        t = next;
        axis = exit;
    }
    if (depth == 65535u) {
        if (some) { near = 1u; }
    } else if (smOf(least, hitAxis) < hitIndex) { near = 1u; }
    return depth | (fade << 16u) | (near << 17u);
}

@compute @workgroup_size(32)
fn sunMapBuild(@builtin(workgroup_id) group: vec3<u32>, @builtin(local_invocation_index) lane: u32) {
    setWorld();
    let job = smJobs[44u + group.x];
    let h = (job >> 31u) * 22u;
    let tile = job & 0x7fffffffu;
    let width = smJobs[h+1u];
    let across = width / 32u;
    let xy = 32u * vec2(tile % across, tile / across) + vec2(lane, group.y);
    let pitch = bitcast<f32>(smJobs[h+16u]);
    let uv = (vec2<f32>(xy) + vec2(0.5)) / pitch;
    let origin = smVector(h+13u) + uv.x * smVector(h+7u) + uv.y * smVector(h+10u);
    // The cell rules' shown top (`rcOpacity`) is this bank's.
    TOP = i32(smJobs[h+20u]);
    let rw = SM_REACH / pitch * (abs(smVector(h+7u)) + abs(smVector(h+10u))) + SM_REACH_F32;
    smRow[lane] = smRay(origin, -smVector(h+4u), TOP, bitcast<f32>(smJobs[h+17u]), rw);
    workgroupBarrier();
    let pixel = xy.y * width + xy.x;
    if ((lane & 1u) == 0u) {
        rcExtra[smJobs[h+3u] + pixel / 2u] = (smRow[lane] & 65535u) | (smRow[lane+1u] << 16u);
    }
    if (lane == 0u) {
        var fades = 0u;
        var nears = 0u;
        for (var i = 0u; i < 32u; i++) {
            fades |= ((smRow[i] >> 16u) & 1u) << i;
            nears |= ((smRow[i] >> 17u) & 1u) << i;
        }
        rcExtra[smJobs[h+18u] + pixel / 32u] = fades;
        rcExtra[smJobs[h+21u] + pixel / 32u] = nears;
    }
}

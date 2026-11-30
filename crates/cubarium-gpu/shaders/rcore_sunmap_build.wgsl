// Each workgroup owns one complete row of a 32 × 32 tile, including the two words of its
// texels' codes. jobs starts with the two bank descriptors: each public rcExtra header (the
// shown top its word 20, the codes' second bits' first word its word 21).
//
// SUN-MAP-EDGES: a texel is more than the line through its centre. Its builder looks at
// every cell that stops any sun and whose shadow meets the texel's own square (half a texel,
// and a little for f32, either side of the line along the map's U and V: any asker whose
// nearest texel this is has its own line in that square), from the sun-side plane to where
// the line has gone its reach past the plane it lands on: the lattice plane of the face
// through which it enters its first whole caster.
// SUN-MAP-SHARE: the texel's code (two bits) says what of that square is clear, for the
// reader to call a ray lit (`rcore.wgsl` `rcSunMap`): 0 no such cell stands in front of the
// landing plane; 1 or 2 some do, but none of them level with or sunward of the cell the line
// landed from along the first or the second of the two other axes (the inner corner of a
// step: the riser's cells are in front of the tread's plane, and all of them behind the
// tread's first column); 3 nothing is known clear (a cell level with the line every way, a
// part-way cell on the line itself, a reach of a voxel or more, a depth past the range).
// `sun_map/model.rs` is this walk on the CPU, step for step.
@group(1) @binding(24) var<storage, read> smJobs: array<u32>;
var<workgroup> smRow: array<u32, 32>;

// Half a texel (texels), a little over for f32, and that much more (voxels).
const SM_REACH = 0.505;
const SM_REACH_F32 = 0.002;
const SM_BIG = 1e30;
// The map's U and V, and along each how far a cell's centre may lie from a line with its
// shadow still meeting the line's square (half the cell's extent and half the square's side).
var<private> SM_U: vec3<f32>;
var<private> SM_V: vec3<f32>;
var<private> SM_WIDE: vec2<f32>;

fn smVector(i: u32) -> vec3<f32> {
    return bitcast<vec3<f32>>(vec3(smJobs[i], smJobs[i+1u], smJobs[i+2u]));
}

fn smOfB(v: vec3<bool>, i: i32) -> bool { return select(select(v.z, v.y, i == 1), v.x, i == 0); }

// Whether cell `n`'s shadow along the sun meets the square round the line through `q`.
fn smInSquare(n: vec3<i32>, q: vec3<f32>) -> bool {
    let rel = vec3<f32>(n) + 0.5 - q;
    return abs(dot(rel, SM_U)) <= SM_WIDE.x && abs(dot(rel, SM_V)) <= SM_WIDE.y;
}

// Sets of axes as bits (bit `s` of `seen`: the set `s`, its bit `a` axis `a`): the sets that
// do not hold axis `a`, and each set with axis `a` taken out.
fn smWithout(a: i32) -> u32 { return select(select(0x0fu, 0x33u, a == 1), 0x55u, a == 0); }
fn smDrop(seen: u32, a: i32) -> u32 {
    let keep = smWithout(a);
    return (seen & keep) | ((seen >> (1u << u32(a))) & keep);
}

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
// - B = 1: the neighbour cells that stop any sun (`rcOpacity`) and whose shadow meets the
//   square round the line through `q` (`smInSquare`), as sets of axes: bit `s` is set where
//   one is ahead of cell `held` (further from the sun; off it, on an axis the line keeps its
//   place on) along just the axes of set `s`. The cell the line came from (across axis
//   `came`) and the one it goes to (across `exit`) are not looked at here: the walk looks at
//   each as the line's own.
// - B > 1: 1 where a neighbour brick below the shown top holds anything (`mask`).
fn smAround(o: vec3<f32>, d: vec3<f32>, st: vec3<i32>, lo: vec3<i32>, hi: vec3<i32>, ahead: vec3<f32>, behind: vec3<f32>, t0: f32, t1: f32, B: i32, rw: vec3<f32>, w: vec3<f32>, came: i32, exit: i32, top: i32, held: vec3<i32>, q: vec3<f32>) -> u32 {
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
    var found = 0u;
    for (var ix = 0; ix < 3; ix++) {
        if ((ix == 1 && !ok1.x) || (ix == 2 && !ok2.x)) { continue; }
        for (var iy = 0; iy < 3; iy++) {
            if ((iy == 1 && !ok1.y) || (iy == 2 && !ok2.y)) { continue; }
            for (var iz = 0; iz < 3; iz++) {
                if ((iz == 1 && !ok1.z) || (iz == 2 && !ok2.z)) { continue; }
                let pick = vec3(ix, iy, iz);
                if (all(pick == vec3(0)) || (B > 1 && found != 0u)) { continue; }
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
                    if (rcOpacity(n) > 0.0 && smInSquare(n, q)) {
                        let far = select(n != held, (n - held) * st > vec3(0), moves);
                        found |= 1u << (u32(far.x) | (u32(far.y) << 1u) | (u32(far.z) << 2u));
                    }
                } else {
                    // A cell of the neighbour brick: just past this one's face on each axis
                    // it lies across.
                    let rep = select(select(lo, lo - vec3(1), off < vec3(0)), hi, off > vec3(0));
                    if (rep.y >= 0 && rep.y < top && !offZ(rep.z)) {
                        var bits = 0u;
                        if (B == 16) { bits = textureLoad(brick2, rcB2(rep), 0).r; } else { bits = textureLoad(brick1, rcB1(rep), 0).r; }
                        if ((bits & mask) != 0u) { found = 1u; }
                    }
                }
            }
        }
    }
    return found;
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
    return smAround(o, d, st, b.lo, b.hi, ahead, behind, t, t1, B, rw, w, 0, 0, top, c, o) == 0u;
}

// The texel of the line from `o` (on the sun-side plane) along `d` (away from the sun): the
// depth of its first whole caster, bits 16 and 17 its code.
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
    // A reach of a voxel or more looks past a cell's neighbours: no texel is sure.
    var never = any(rw >= vec3(1.0));
    // The cells found in the square, as sets of axes (`smAround`), against `held`: the cell
    // the line is in, and from its landing on the cell it landed from. As the line steps
    // along an axis, a cell that was ahead on it is level with it.
    var seen = 0u;
    var held = c;
    var hitAxis = 0;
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
                if ((textureLoad(brick2, rcB2(c), 0).r & mask) == 0u && (never || smClear(o, d, inv, st, c, 16, t, rw, w, top))) { size = 16; }
                else if ((textureLoad(brick1, brick, 0).r & mask) == 0u && (never || smClear(o, d, inv, st, c, 4, t, rw, w, top))) { size = 4; }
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
            // The sets follow the line to this cell, or at a landing to the one before it.
            var here = c;
            if (opacity >= 1.0) { here -= select(vec3(0), st, vec3(axis) == vec3(0, 1, 2)); }
            let moved = here != held;
            if (moved.x) { seen = smDrop(seen, 0); }
            if (moved.y) { seen = smDrop(seen, 1); }
            if (moved.z) { seen = smDrop(seen, 2); }
            held = here;
            if (opacity >= 1.0) {
                let units = round(t / unit);
                // A depth past the range would be read as another: never sure.
                if (units > 65534.0) { never = true; }
                depth = u32(clamp(units, 0.0, 65534.0));
                hitAxis = axis;
                tStop = t + smOfF(w, axis);
            } else if (opacity > 0.0) {
                // A part-way cell on the line itself: one found level with it every way.
                never = true;
            }
        }
        if (looking && !never) {
            let found = smAround(o, d, st, c, c + vec3(1), bounds, bounds - abs(inv), t, next, 1, rw, w, axis, exit, top, held, o + t * d);
            seen |= found;
            // One level with the line on every axis: nothing is clear.
            if ((found & 1u) != 0u) { never = true; }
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
    var code = 3u;
    if (!never) {
        if (depth == 65535u) {
            if (seen == 0u) { code = 0u; }
        } else {
            // In front of the landing plane: not ahead of the cell landed from along its axis.
            let front = seen & smWithout(hitAxis);
            if (front == 0u) { code = 0u; }
            else if ((front & smWithout(select(0, 1, hitAxis == 0))) == 0u) { code = 1u; }
            else if ((front & smWithout(select(2, 1, hitAxis == 2))) == 0u) { code = 2u; }
        }
    }
    return depth | (code << 16u);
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
    SM_U = smVector(h+7u);
    SM_V = smVector(h+10u);
    let half = SM_REACH / pitch + SM_REACH_F32;
    SM_WIDE = vec2(0.5 * (abs(SM_U.x) + abs(SM_U.y) + abs(SM_U.z)) + half, 0.5 * (abs(SM_V.x) + abs(SM_V.y) + abs(SM_V.z)) + half);
    let rw = SM_REACH / pitch * (abs(SM_U) + abs(SM_V)) + SM_REACH_F32;
    smRow[lane] = smRay(origin, -smVector(h+4u), TOP, bitcast<f32>(smJobs[h+17u]), rw);
    workgroupBarrier();
    let pixel = xy.y * width + xy.x;
    if ((lane & 1u) == 0u) {
        rcExtra[smJobs[h+3u] + pixel / 2u] = (smRow[lane] & 65535u) | (smRow[lane+1u] << 16u);
    }
    if (lane == 0u) {
        // The codes' first bits a word, their second bits another.
        var firsts = 0u;
        var seconds = 0u;
        for (var i = 0u; i < 32u; i++) {
            firsts |= ((smRow[i] >> 16u) & 1u) << i;
            seconds |= ((smRow[i] >> 17u) & 1u) << i;
        }
        rcExtra[smJobs[h+18u] + pixel / 32u] = firsts;
        rcExtra[smJobs[h+21u] + pixel / 32u] = seconds;
    }
}

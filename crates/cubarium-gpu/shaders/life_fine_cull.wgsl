// Composed with life_cull.wgsl. The camera's indirect grown plant prefix
// and optionally layer A. Neither the CPU's resident commands nor the
// copy list changes, so firstInstance still names the same sample and pick.
struct FineDraw {
    indices: u32,
    instances: u32,
    firstIndex: u32,
    baseVertex: i32,
    firstInstance: u32,
}
@group(0) @binding(18) var<storage, read> fineSource: array<FineDraw>;
@group(0) @binding(19) var<storage, read> fineArena: array<vec4<u32>>;
@group(0) @binding(20) var<storage, read> fineCopies: array<vec4<u32>>;
@group(0) @binding(21) var<storage, read_write> fineVisible: array<FineDraw>;

// CULL-SIZE: a box an entry's faces stay inside, and whether one was found (a test without
// one keeps the draw). The cull's own tests and the counted frame's census
// (`fine_census_tests.wgsl`) take their boxes from these.
struct FineBox {
    lo: vec3<f32>,
    hi: vec3<f32>,
    ok: bool,
}

fn fineNoBox() -> FineBox {
    return FineBox(vec3(0.0), vec3(0.0), false);
}

fn finePlantHidden(instance: u32, lane: u32, budget: u32) -> bool {
    let b = finePlantBox(instance);
    return b.ok && fineBoxHidden(b.lo, b.hi, lane, budget, false);
}

// One exit in each function here that returns a box or a rectangle, and no return from a loop
// (rtx3070_rules.rs, rules 1 and 2: the RTX 3070's driver crashed compiling callers of others).
fn finePlantBox(instance: u32) -> FineBox {
    // rcFinePlantVert follows the copy to a resident FineEntry. As in
    // pfEntry, skip 16384 candle words, then 20 vec4s per physical entry.
    let row = fineCopies[2u + instance].x;
    let at = 4096u + 20u * row;
    let pos = bitcast<vec4<f32>>(fineArena[at]);
    let ax = bitcast<vec4<f32>>(fineArena[at + 1u]).xyz;
    let ay = bitcast<vec4<f32>>(fineArena[at + 2u]).xyz;
    let az = bitcast<vec4<f32>>(fineArena[at + 3u]).xyz;
    let origin = bitcast<vec4<f32>>(fineArena[at + 4u]).xyz;
    let sway = bitcast<vec4<f32>>(fineArena[at + 5u]);
    let dims = (vec3(fineArena[at + 19u].z) >> vec3(0u, 10u, 20u)) & vec3(1023u);
    var box = fineNoBox();
    if (!(any(dims == vec3(0u)) || any(dims > vec3(512u)) || !(pos.w > 0.0))) {
        // Growth shrinks toward the cell centre. Even merged quads fit the
        // full level. With plant_frame's quarter turns, opposite corners give
        // both extrema along each world axis.
        let end = origin + vec3<f32>(dims) * pos.w;
        let a = pos.xyz + ax * origin.x + ay * origin.y + az * origin.z;
        let b = pos.xyz + ax * end.x + ay * end.y + az * end.z;
        var lo = min(a, b) - 0.03125;
        var hi = max(a, b) + 0.03125;
        var ok = true;
        if (sway.z > 0.5) {
            // fineCornerOf shifts x by the signed tip times a share in [0,1].
            ok = sway.x >= 0.0 && sway.x < f32(min(cp.slots, cp.slotCap)) &&
                 sway.y > 0.0 && sway.y <= 16777216.0 && abs(sway.w) <= 16777216.0;
            if (ok) {
                let tip = tips[u32(sway.x)];
                ok = abs(tip) <= 32768.0;
                if (ok) {
                    lo.x += min(0.0, tip);
                    hi.x += max(0.0, tip);
                }
            }
        }
        if (ok) { box = FineBox(lo, hi, true); }
    }
    return box;
}

fn fineCoverHidden(instance: u32, lane: u32, budget: u32) -> bool {
    let b = fineCoverBox(instance);
    return b.ok && fineBoxHidden(b.lo, b.hi, lane, budget, true);
}

fn fineCoverBox(instance: u32) -> FineBox {
    // fineCameraEntry: only a settled layered copy has a clear high bit.
    // A single ordinary entry keeps its entire run, including mixed runs.
    let copyRef = fineCopies[2u + instance];
    var box = fineNoBox();
    if ((copyRef.y & 0x80000000u) == 0u) {
        let params = fineCopies[1];
        let at = params.w + 3u * copyRef.x;
        let pos = bitcast<vec4<f32>>(fineCopies[at]);
        let origin = bitcast<vec4<f32>>(fineCopies[at + 1u]).xyz;
        let info = fineCopies[at + 2u];
        let shift = bitcast<vec2<f32>>(copyRef.zw);
        let anchor = pos.xyz + vec3(shift.x, 0.0, shift.y);
        let s = pos.w;
        let dims = (vec3(info.z) >> vec3(1u, 11u, 21u)) & vec3(1023u);
        let focal = bitcast<f32>(params.x);
        let farHi = bitcast<f32>(params.y);
        let sound = !(any(dims == vec3(0u)) || any(dims > vec3(512u)) ||
            !(s == 0.125 || s == 0.25 || s == 0.5 || s == 1.0) ||
            !all(abs(anchor) <= vec3(32768.0)) || !all(abs(origin) <= vec3(32768.0))) &&
            (focal > 0.0 && focal <= 1e12 && (farHi == 0.0 || (farHi >= 1e-6 && farHi <= 1e12)));
        if (sound) {
            // rcFineVert contracts each corner toward a support. Subtracting h
            // cancels its y corner fraction, leaving the column's root (y - tier).
            // All level weights are in [0,1]. Far caps also shorten toward the root.
            let retreat = f32((info.w >> 8u) & 15u);
            let tier = f32((info.w >> 12u) & 15u);
            let spill = vec2<f32>((vec2(info.w) >> vec2(16u, 17u)) & vec2(1u));
            // The foot is at most half a cell from the voxel centre on an ordinary
            // axis, or one cell with spill (the sign follows the centre's fraction).
            // Half-cell caps may widen another half either way. The level already
            // includes half a voxel on both sides of every centre.
            let pad = 0.5 * (1.0 + spill - s) + select(0.0, 0.5, s == 0.5);
            // Both wind fields have unit component bounds. The near tier slides
            // without the slope clamp that fineMeadowBend applies to coarser levels.
            let lean = select(0.5 * cp.ring.w, 0.0, (info.z & 1u) != 0u);
            let t = min(tier * s, 1.0);
            let h = min((tier + 1.0) * s * select(1.0, 0.75, s >= 1.0), 1.0);
            let reach = pad + select(h * min(lean, 1.0), t * t * lean, s < 0.25);
            let base = anchor + origin;
            let lo = base - vec3(reach.x, retreat * s, reach.y) - 0.03125;
            let hi = base + vec3<f32>(dims) * s + vec3(reach.x, 0.0, reach.y) + 0.03125;
            box = FineBox(lo, hi, true);
        }
    }
    return box;
}

// One group per command. Each lane checks its share of all the tiles
// touched, including interior tiles and gaps in cutaway views.
fn fineBoxHidden(low: vec3<f32>, high: vec3<f32>, lane: u32, budget: u32, cover: bool) -> bool {
    let b = fineBentBox(low, high, cover);
    if (!b.ok) { return false; }
    let r = fineBoxRect(b.lo, b.hi);
    return r.valid && fineRectHidden(r, lane, budget, cover);
}

// CULL-SIZE: the box round what the bend draws of `low..high` (none where the test keeps it).
fn fineBentBox(low: vec3<f32>, high: vec3<f32>, cover: bool) -> FineBox {
    var lo = low;
    var hi = high;
    var ok = all(abs(lo) <= vec3(32768.0)) && all(abs(hi) <= vec3(32768.0));

    // The bend is monotone in ground distance. Enclose both the lowered
    // vertices (lifeCamClip) and the lowered interpolant (lifeDepth).
    if (ok && cp.bend.z != 0.0) {
        // Round the cover's radial interval out before squaring as well:
        // a steep bend can magnify an error in the ground distance.
        let margin = select(0.0, 0.03125, cover);
        let near = max(length(clamp(cp.bend.xy, lo.xz, hi.xz) - cp.bend.xy) - cp.bend.w - margin, 0.0);
        let far = max(length(max(abs(lo.xz - cp.bend.xy), abs(hi.xz - cp.bend.xy))) - cp.bend.w + margin, 0.0);
        let drop = cp.bend.z * vec2(near, far) * vec2(near, far);
        ok = !(cover && !all(abs(drop) <= vec2(32768.0)));
        lo.y -= max(drop.x, drop.y) + 0.03125;
        hi.y -= min(drop.x, drop.y) - 0.03125;
    }
    var box = fineNoBox();
    if (ok) { box = FineBox(lo, hi, true); }
    return box;
}

// CULL-SIZE: a box's screen rectangle (render pixels, rounded out by two) and its nearest
// depth; not valid where a corner crosses either clip plane.
struct FineRect {
    first: vec2<f32>,
    last: vec2<f32>,
    nearest: f32,
    valid: bool,
}

fn fineBoxRect(lo: vec3<f32>, hi: vec3<f32>) -> FineRect {
    // With positive w the projected box lies in its corners' convex hull.
    // Give crossings of either clip plane to the rasterizer.
    var lowNdc = vec2(1e30);
    var highNdc = -lowNdc;
    var nearest = 1e30;
    var valid = true;
    for (var i = 0u; i < 8u; i++) {
        let p = select(lo, hi, (vec3(i) & vec3(1u, 2u, 4u)) != vec3(0u));
        let clip = cp.viewProj * vec4(p, 1.0);
        if (!(clip.w > 0.0 && clip.z > 0.0 && clip.z <= clip.w)) {
            valid = false;
            break;
        }
        let ndc = clip.xy / clip.w;
        lowNdc = min(lowNdc, ndc);
        highNdc = max(highNdc, ndc);
        nearest = min(nearest, select(clip.w, clip.z * cp.depth.z, cp.depth.z > 0.0));
    }
    var rect = FineRect(vec2(0.0), vec2(0.0), 0.0, false);
    if (valid) {
        // Match the camera's current jitter and round out by two render pixels.
        let size = cp.depth.xy;
        let first = (vec2(lowNdc.x, -highNdc.y) + 1.0) * (0.5 * size) - 2.0;
        let last = (vec2(highNdc.x, -lowNdc.y) + 1.0) * (0.5 * size) + 2.0;
        rect = FineRect(first, last, nearest, true);
    }
    return rect;
}

// This lane's share of the tiles a valid rectangle touches: all behind their farthest depth.
// A rectangle off the picture or over the budget is never hidden.
fn fineRectHidden(r: FineRect, lane: u32, budget: u32, cover: bool) -> bool {
    let size = cp.depth.xy;
    let first = r.first;
    let last = r.last;
    let nearest = r.nearest;
    if (any(last < vec2(0.0)) || any(first >= size)) { return false; }
    let start = vec2<u32>(clamp(first, vec2(0.0), size - 1.0)) / TILE;
    let stop = vec2<u32>(clamp(last, vec2(0.0), size - 1.0)) / TILE;
    let span = stop - start + 1u;
    let tiles = span.x * span.y;
    if (tiles > budget) { return false; }
    let width = (u32(size.x) + TILE - 1u) / TILE;
    // Same guard as behindTerrain for packed samples and depth ties.
    let guard = 0.125 + 0.000004 * nearest * nearest;
    var hiddenHere = true;
    for (var j = lane; j < tiles; j += 32u) {
        let tile = start + vec2(j % span.x, j / span.x);
        // A plant can use .r even at a vine. For a figure .g might reveal
        // a more distant blocker, so give the whole marked tile to the draw.
        let z = tileDepth[tile.y * width + tile.x];
        let limit = select(abs(z), z, cover);
        if (!(limit > 0.0 && nearest > limit + cp.depth.w + guard)) {
            hiddenHere = false;
            break;
        }
    }
    return hiddenHere;
}

var<workgroup> fineKeep: atomic<u32>;

@compute @workgroup_size(32)
fn cull_fine_draws(@builtin(workgroup_id) wg: vec3<u32>, @builtin(local_invocation_index) lane: u32) {
    var draw = fineSource[wg.x];
    if (lane == 0u) { atomicStore(&fineKeep, 0u); }
    workgroupBarrier();
    // Keep long instance runs or oversized boxes as-is. Every instance
    // must be hidden before the draw can lose its entire instance range.
    var keep = draw.instances > 16u;
    for (var i = 0u; i < draw.instances && !keep; i++) {
        if (wg.x < u32(cp.ring.z)) {
            keep = !finePlantHidden(draw.firstInstance + i, lane, 4096u / draw.instances);
        } else {
            keep = !fineCoverHidden(draw.firstInstance + i, lane, 4096u / draw.instances);
        }
    }
    if (keep) { atomicOr(&fineKeep, 1u); }
    workgroupBarrier();
    if (lane == 0u) {
        if (atomicLoad(&fineKeep) == 0u) { draw.instances = 0u; }
        fineVisible[wg.x] = draw;
    }
}

// --- HIDDEN-CULL: every entry tested by itself ------------------------------------------------
//
// The camera's records (the grown plants' prefix, then layer A's; a merged frame's dynamic list
// has records of its own) each draw a run of camera instances, and several records of one draw
// share their run. Each entry such a record draws is tested once, by itself: skipped when its
// box is wholly off the picture, or behind the terrain's farthest depth in every tile it
// touches (`fineRectHidden`, one entry's budget). The entries kept are numbered in their order
// (an exclusive sum over the instances, `life_scan.wgsl`), `fineRemapOut` names each kept one's
// instance and `fineRefsOut` holds its copy reference (COVER-CULL), and each record draws the
// kept part of its run: its first instance the number of its run's first, its count the kept
// among them. The vertex reads the kept instance's reference from that list in place of the
// copies' (`rcore_fine.wgsl`'s `fineCameraRef`: one read, as without the cull), so every
// sample, pick and figure row is the one the instance names, in the same order; only hidden
// entries are left out.
//
// Five passes: `cull_fine_mark` (a lane a record: its run's instances marked with its layer),
// `cull_fine_entries` (a group of 32 lanes an instance, sharing its tiles), the scan, then
// `cull_fine_remap` (a lane an instance) and `cull_fine_records` (a lane a record).

// Each instance's mark: 0 no culled record draws it, 1 a grown plant, 2 a layer-A entry.
@group(0) @binding(38) var<storage, read_write> fineMarks: array<u32>;
// 1 for each instance kept (0 hidden or unmarked), scanned in place into each one's number
// among the kept; past the last, the count kept.
@group(0) @binding(39) var<storage, read_write> fineKept: array<u32>;
@group(0) @binding(40) var<storage, read_write> fineRemapOut: array<u32>;
// x: the records; y: the grown plants' records among them (the first); z: the instances tested
// (every run's end within them); w bit 0: the cover's wind is known (a settled cover brick has a
// box: else it is kept), bit 1 (COVER-CULL): the terrain's tiles may skip a cover brick (else
// only a box wholly off the picture is).
@group(0) @binding(41) var<uniform> fineEntryU: vec4<u32>;
// COVER-CULL: each kept instance's copy reference (`fineCopies[2 + instance]`), in the kept
// order: what the camera vertex reads (the fine data group's binding 8).
@group(0) @binding(42) var<storage, read_write> fineRefsOut: array<vec4<u32>>;

@compute @workgroup_size(64)
fn cull_fine_mark(@builtin(global_invocation_id) g: vec3<u32>) {
    let r = g.x;
    if (r < fineEntryU.x) {
        let draw = fineSource[r];
        let kind = select(2u, 1u, r < fineEntryU.y);
        let end = min(draw.firstInstance + draw.instances, fineEntryU.z);
        for (var i = draw.firstInstance; i < end; i++) {
            fineMarks[i] = kind;
        }
    }
}

// The sphere the lister tests a layer-A entry by (its model's, `CULL_MARGIN` past it, on its
// lap): `fine.rs`'s `entry_sphere`, in the last word of a non-grown entry's change chain.
fn fineSphereBox(row: u32) -> FineBox {
    let at = 4096u + 20u * row;
    let grown = fineArena[at + 8u].x;
    let s = bitcast<vec4<f32>>(fineArena[at + 18u]);
    var b = fineNoBox();
    if ((grown & 1u) == 0u && s.w > 0.0 && s.w <= 32768.0 && all(abs(s.xyz) <= vec3(32768.0))) {
        b = FineBox(s.xyz - s.w, s.xyz + s.w, true);
    }
    return b;
}

// The box an instance is tested with (none: kept): a grown plant's; in layer A a settled
// cover brick's, an ordinary entry's sphere's, none for a plant's copy.
fn fineEntryBox(instance: u32, kind: u32) -> FineBox {
    var b = fineNoBox();
    if (kind == 1u) {
        b = finePlantBox(instance);
    } else if (kind == 2u) {
        let copyRef = fineCopies[2u + instance];
        if (copyRef.y == 0xffffffffu) {
            b = fineSphereBox(copyRef.x);
        } else if ((copyRef.y & 0x80000000u) == 0u && (fineEntryU.w & 1u) != 0u) {
            b = fineCoverBox(instance);
        }
    }
    return b;
}

// Whether all eight corners lie outside one plane of the picture: past an edge by the two
// render pixels the tile test rounds out by, in front of the near plane or past the far one.
// The planes are taken in clip space, so a box with corners behind the eye is outside only
// where every corner is outside the same plane (no point drawn lies there).
fn fineBoxOutside(lo: vec3<f32>, hi: vec3<f32>) -> bool {
    let k = vec2(1.0) + 4.0 / max(cp.depth.xy, vec2(1.0));
    var low = vec3(true);
    var high = vec3(true);
    for (var i = 0u; i < 8u; i++) {
        let p = select(lo, hi, (vec3(i) & vec3(1u, 2u, 4u)) != vec3(0u));
        let c = cp.viewProj * vec4(p, 1.0);
        let slack = 0.0001 * abs(c.w);
        low = low & vec3(c.x < -k.x * c.w, c.y < -k.y * c.w, c.z < -slack);
        high = high & vec3(c.x > k.x * c.w, c.y > k.y * c.w, c.z > c.w + slack);
    }
    return any(low) || any(high);
}

// COVER-CULL: whether the terrain's tiles may skip an instance: a grown plant and a layer-A
// entry tested by its sphere always, a settled cover brick where the cover's terrain test is on
// (`fineEntryU.w` bit 1). Off the picture is tested whatever this says.
fn fineEntryTerrain(instance: u32, kind: u32) -> bool {
    return kind != 2u || fineCopies[2u + instance].y == 0xffffffffu || (fineEntryU.w & 2u) != 0u;
}

// This lane's verdict on an instance: hidden only when off the picture, or when its share of
// the tiles all lie behind the terrain (every lane must agree for the entry to be skipped).
fn fineEntryHidden(instance: u32, kind: u32, lane: u32) -> bool {
    let b = fineEntryBox(instance, kind);
    var hidden = false;
    if (b.ok) {
        let cover = kind != 1u;
        let bent = fineBentBox(b.lo, b.hi, cover);
        if (bent.ok) {
            if (fineBoxOutside(bent.lo, bent.hi)) {
                hidden = true;
            } else if (fineEntryTerrain(instance, kind)) {
                let r = fineBoxRect(bent.lo, bent.hi);
                hidden = r.valid && fineRectHidden(r, lane, 4096u, cover);
            }
        }
    }
    return hidden;
}

var<workgroup> fineEntryKeep: atomic<u32>;

// One group an instance (x + 65535 y).
@compute @workgroup_size(32)
fn cull_fine_entries(@builtin(workgroup_id) wg: vec3<u32>, @builtin(local_invocation_index) lane: u32) {
    let row = wg.x + 65535u * wg.y;
    if (lane == 0u) { atomicStore(&fineEntryKeep, 0u); }
    workgroupBarrier();
    var kind = 0u;
    if (row < fineEntryU.z) { kind = fineMarks[row]; }
    if (kind != 0u && !fineEntryHidden(row, kind, lane)) { atomicOr(&fineEntryKeep, 1u); }
    workgroupBarrier();
    if (lane == 0u && row < fineEntryU.z) {
        fineKept[row] = select(0u, 1u, atomicLoad(&fineEntryKeep) != 0u);
    }
}

@compute @workgroup_size(64)
fn cull_fine_remap(@builtin(global_invocation_id) g: vec3<u32>) {
    let i = g.x;
    if (i < fineEntryU.z) {
        let at = fineKept[i];
        if (fineKept[i + 1u] > at) {
            fineRemapOut[at] = i;
            fineRefsOut[at] = fineCopies[2u + i];
        }
    }
}

@compute @workgroup_size(64)
fn cull_fine_records(@builtin(global_invocation_id) g: vec3<u32>) {
    let r = g.x;
    if (r < fineEntryU.x) {
        var draw = fineSource[r];
        let first = min(draw.firstInstance, fineEntryU.z);
        let end = min(draw.firstInstance + draw.instances, fineEntryU.z);
        draw.firstInstance = fineKept[first];
        draw.instances = fineKept[end] - fineKept[first];
        fineVisible[r] = draw;
    }
}

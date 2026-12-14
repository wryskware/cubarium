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
    if (any(dims == vec3(0u)) || any(dims > vec3(512u)) || !(pos.w > 0.0)) { return fineNoBox(); }

    // Growth shrinks toward the cell centre. Even merged quads fit the
    // full level. With plant_frame's quarter turns, opposite corners give
    // both extrema along each world axis.
    let end = origin + vec3<f32>(dims) * pos.w;
    let a = pos.xyz + ax * origin.x + ay * origin.y + az * origin.z;
    let b = pos.xyz + ax * end.x + ay * end.y + az * end.z;
    var lo = min(a, b) - 0.03125;
    var hi = max(a, b) + 0.03125;
    if (sway.z > 0.5) {
        // fineCornerOf shifts x by the signed tip times a share in [0,1].
        if (!(sway.x >= 0.0 && sway.x < f32(min(cp.slots, cp.slotCap)) &&
              sway.y > 0.0 && sway.y <= 16777216.0 && abs(sway.w) <= 16777216.0)) { return fineNoBox(); }
        let tip = tips[u32(sway.x)];
        if (!(abs(tip) <= 32768.0)) { return fineNoBox(); }
        lo.x += min(0.0, tip);
        hi.x += max(0.0, tip);
    }
    return FineBox(lo, hi, true);
}

fn fineCoverHidden(instance: u32, lane: u32, budget: u32) -> bool {
    let b = fineCoverBox(instance);
    return b.ok && fineBoxHidden(b.lo, b.hi, lane, budget, true);
}

fn fineCoverBox(instance: u32) -> FineBox {
    // fineCameraEntry: only a settled layered copy has a clear high bit.
    // A single ordinary entry keeps its entire run, including mixed runs.
    let copyRef = fineCopies[2u + instance];
    if ((copyRef.y & 0x80000000u) != 0u) { return fineNoBox(); }
    let params = fineCopies[1];
    let at = params.w + 3u * copyRef.x;
    let pos = bitcast<vec4<f32>>(fineCopies[at]);
    let origin = bitcast<vec4<f32>>(fineCopies[at + 1u]).xyz;
    let info = fineCopies[at + 2u];
    let shift = bitcast<vec2<f32>>(copyRef.zw);
    let anchor = pos.xyz + vec3(shift.x, 0.0, shift.y);
    let s = pos.w;
    let dims = (vec3(info.z) >> vec3(1u, 11u, 21u)) & vec3(1023u);
    if (any(dims == vec3(0u)) || any(dims > vec3(512u)) ||
        !(s == 0.125 || s == 0.25 || s == 0.5 || s == 1.0) ||
        !all(abs(anchor) <= vec3(32768.0)) || !all(abs(origin) <= vec3(32768.0))) { return fineNoBox(); }
    let focal = bitcast<f32>(params.x);
    let farHi = bitcast<f32>(params.y);
    if (!(focal > 0.0 && focal <= 1e12 && (farHi == 0.0 || (farHi >= 1e-6 && farHi <= 1e12)))) { return fineNoBox(); }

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
    return FineBox(lo, hi, true);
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
    if (!(all(abs(lo) <= vec3(32768.0)) && all(abs(hi) <= vec3(32768.0)))) { return fineNoBox(); }

    // The bend is monotone in ground distance. Enclose both the lowered
    // vertices (lifeCamClip) and the lowered interpolant (lifeDepth).
    if (cp.bend.z != 0.0) {
        // Round the cover's radial interval out before squaring as well:
        // a steep bend can magnify an error in the ground distance.
        let margin = select(0.0, 0.03125, cover);
        let near = max(length(clamp(cp.bend.xy, lo.xz, hi.xz) - cp.bend.xy) - cp.bend.w - margin, 0.0);
        let far = max(length(max(abs(lo.xz - cp.bend.xy), abs(hi.xz - cp.bend.xy))) - cp.bend.w + margin, 0.0);
        let drop = cp.bend.z * vec2(near, far) * vec2(near, far);
        if (cover && !all(abs(drop) <= vec2(32768.0))) { return fineNoBox(); }
        lo.y -= max(drop.x, drop.y) + 0.03125;
        hi.y -= min(drop.x, drop.y) - 0.03125;
    }
    return FineBox(lo, hi, true);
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
    for (var i = 0u; i < 8u; i++) {
        let p = select(lo, hi, (vec3(i) & vec3(1u, 2u, 4u)) != vec3(0u));
        let clip = cp.viewProj * vec4(p, 1.0);
        if (!(clip.w > 0.0 && clip.z > 0.0 && clip.z <= clip.w)) {
            return FineRect(vec2(0.0), vec2(0.0), 0.0, false);
        }
        let ndc = clip.xy / clip.w;
        lowNdc = min(lowNdc, ndc);
        highNdc = max(highNdc, ndc);
        nearest = min(nearest, select(clip.w, clip.z * cp.depth.z, cp.depth.z > 0.0));
    }
    // Match the camera's current jitter and round out by two render pixels.
    let size = cp.depth.xy;
    let first = (vec2(lowNdc.x, -highNdc.y) + 1.0) * (0.5 * size) - 2.0;
    let last = (vec2(highNdc.x, -lowNdc.y) + 1.0) * (0.5 * size) + 2.0;
    return FineRect(first, last, nearest, true);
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

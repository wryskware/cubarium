// Composed with life_cull.wgsl. Only the camera's indirect grown plant
// prefix comes through here. Neither the CPU's resident commands nor the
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

// One group per command. Each lane checks its share of all the tiles
// touched, including interior tiles and gaps in cutaway views.
fn fineLaneHidden(instance: u32, lane: u32, budget: u32) -> bool {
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
    if (any(dims == vec3(0u)) || any(dims > vec3(512u)) || !(pos.w > 0.0)) { return false; }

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
              sway.y > 0.0 && sway.y <= 16777216.0 && abs(sway.w) <= 16777216.0)) { return false; }
        let tip = tips[u32(sway.x)];
        if (!(abs(tip) <= 32768.0)) { return false; }
        lo.x += min(0.0, tip);
        hi.x += max(0.0, tip);
    }
    if (!(all(abs(lo) <= vec3(32768.0)) && all(abs(hi) <= vec3(32768.0)))) { return false; }

    // The bend is monotone in ground distance. Enclose both the lowered
    // vertices (lifeCamClip) and the lowered interpolant (lifeDepth).
    if (cp.bend.z != 0.0) {
        let near = max(length(clamp(cp.bend.xy, lo.xz, hi.xz) - cp.bend.xy) - cp.bend.w, 0.0);
        let far = max(length(max(abs(lo.xz - cp.bend.xy), abs(hi.xz - cp.bend.xy))) - cp.bend.w, 0.0);
        let drop = cp.bend.z * vec2(near, far) * vec2(near, far);
        lo.y -= max(drop.x, drop.y) + 0.03125;
        hi.y -= min(drop.x, drop.y) - 0.03125;
    }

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
    if (!valid) { return false; }
    // Match the camera's current jitter and round out by two render pixels.
    let size = cp.depth.xy;
    let first = (vec2(lowNdc.x, -highNdc.y) + 1.0) * (0.5 * size) - 2.0;
    let last = (vec2(highNdc.x, -lowNdc.y) + 1.0) * (0.5 * size) + 2.0;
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
        let limit = tileDepth[tile.y * width + tile.x];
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
        keep = !fineLaneHidden(draw.firstInstance + i, lane, 4096u / draw.instances);
    }
    if (keep) { atomicOr(&fineKeep, 1u); }
    workgroupBarrier();
    if (lane == 0u) {
        if (atomicLoad(&fineKeep) == 0u) { draw.instances = 0u; }
        fineVisible[wg.x] = draw;
    }
}

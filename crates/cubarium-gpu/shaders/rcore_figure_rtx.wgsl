// A geometric hit can settle the volume walk only when a positive-length
// segment is strictly inside a visible solid cell. The original walk may
// start in a different cell, and at ties it can visit cells with no such
// segment. It also weighs plants using its own combined brick skips.
fn rcFigRtxSun(p: vec3<f32>, cell: vec3<i32>) -> f32 {
    if (!SHADOWS) { return 1.0; }
    let maps = rcSunMaps(p);
    if (maps <= 0.0) { return 0.0; }
    let L = u.sunK.xyz;
    let a = abs(L);
    // Use the volume walk where its initial cell disagrees with the ray, it
    // treats a nonzero axis as stationary, or world coordinates lose precision.
    if (!SKIP || any(cell != vec3<i32>(floor(p))) || !rcShown(cell)
        || any(select(vec3(false), a <= vec3(1e-7), a > vec3(0.0))) || any(abs(p) > vec3(4096.0))) {
        return rcSunWalk(p, cell, maps, -1.0);
    }
    let tCap = f32(SUN_MARCH) / (a.x + a.y + a.z);
    let tEnd = min(tCap, (f32(TOP) - p.y) / L.y);
    figRays += 1u;
    let t = mrNearest(p, L, 1e-3, tEnd);
    // Inspect a point just beyond the entry face, using the same unwrapped
    // coordinates as the walk. A margin of 1/64 voxel covers float rounding
    // here and the walk's accumulated boundary times over SUN_MARCH steps
    // for the coordinate range above. The margin also guards exact edge ties.
    let inset = t + 0.0625;
    if (t >= 0.0 && inset < tEnd - 0.015625) {
        let q = p + L * inset;
        let interior = fract(q);
        if (all(interior > vec3(0.015625)) && all(interior < vec3(0.984375))) {
            let c = vec3<i32>(floor(q));
            if (rcSolid(c) && !rcHidden(c)
                && ((rcPlantBits(c, true) & rcPlantBits(c, false) & BIT_SOLID) != 0u)) {
                figRayBlocks += 1u;
                return 0.0;
            }
        }
    }
    // On a miss, check old terrain cells at uncertain boundaries while
    // preserving the exact plant traversal and attenuation order.
    let clearEnd = select(-1.0, tEnd, t < 0.0);
    return rcSunWalk(p, cell, maps, clearEnd);
}

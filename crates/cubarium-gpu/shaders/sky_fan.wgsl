// SKY-PLANES' fan march, shared by `sky_bake.wgsl` (the read-back bake) and RF-WORLD's
// `sky_resident.wgsl` (the resident bake): appended to each, which supplies `p` (`w`, `h`, `d`,
// `top` (the highest solid row or any row above it, -1 for none), `wrapZ`), `steps`, `rays`,
// `lut` and `isSolid(x, y, z)` (x wraps round the ring). See `sky_bake.wgsl`'s header for why
// this is the CPU's plane byte for byte.

fn escapes(r: u32, x: i32, fy: i32, z: i32) -> bool {
    let s = rays[r];
    let h = i32(p.h);
    let d = i32(p.d);
    // SHADER-3070: no return inside the loop (`rtx3070_rules.rs`): each end sets `res` and breaks.
    var res = false;
    for (var k = 0u; k < s.y; k++) {
        let o = steps[s.x + k];
        let sy = fy + o.y;
        if (sy >= h) { res = true; break; }
        var sz = z + o.z;
        if (sz < 0 || sz >= d) {
            if (p.wrapZ == 0u) { res = true; break; }
            sz = ((sz % d) + d) % d;
        }
        if (sy > p.top) { res = true; break; }
        if (isSolid(x + o.x, u32(sy), u32(sz))) { break; }
    }
    return res;
}

// The plane byte of cell (x, y, z): 0 for a solid cell, else the fan from its foot (the floor
// row's own), 255 where the foot is at or over `top`.
fn cellByte(x: u32, y: u32, z: u32) -> u32 {
    if (isSolid(i32(x), y, z)) { return 0u; }
    let foot = i32(max(y, 1u) - 1u);
    if (p.top < 0 || foot >= p.top) { return 255u; }
    var mask = 0u;
    for (var r = 0u; r < 17u; r++) {
        if (escapes(r, i32(x), foot, i32(z))) { mask |= 1u << r; }
    }
    return (lut[mask >> 2u] >> ((mask & 3u) * 8u)) & 255u;
}

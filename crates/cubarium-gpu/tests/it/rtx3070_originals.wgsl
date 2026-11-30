// SHADER-3070-TESTS: the functions as they were before SHADER-3070 (git show 2c08d9001^:<path>),
// verbatim, so that the tests can run each original beside its rewrite. Not a module.

// crates/cubarium-gpu/shaders/life_rows.wgsl
fn blendRows(a: Row, b: Row, s: f32) -> Row {
    if (s >= 1.0) {
        return b;
    }
    var o = b;
    o.wood = vec4<f32>(mix(a.wood.xyz, b.wood.xyz, s), b.wood.w);
    o.crown = vec4<f32>(mix(a.crown.xyz, b.crown.xyz, s), b.crown.w);
    o.heart = vec4<f32>(mix(a.heart.xyz, b.heart.xyz, s), b.heart.w);
    o.emit = vec4<f32>(mix(a.emit.xyz, b.emit.xyz, s), b.emit.w);
    return o;
}

// Where a fade from `prev` to `key` starts: the captured row (`FROM_BIT`; `fromAt` is the
// instance's region start plus one, 0: none) or the previous key's row.
fn startRow(v: RowView, prev: u32, fromAt: u32) -> Row {
    if ((prev & FROM_BIT) != 0u && fromAt != 0u) {
        return rows[fromAt - 1u + (prev & ~FROM_BIT)];
    }
    return rowAt(v, prev & ~FROM_BIT);
}

// What a cell of key `key`, fading from `prev`, shows at `now` for an instance changing
// from `t0`.
fn shownRow(v: RowView, key: u32, prev: u32, fromAt: u32, t0: f32, now: f32) -> Row {
    if (prev == key) {
        return rowAt(v, key);
    }
    return blendRows(startRow(v, prev, fromAt), rowAt(v, key), fadeShare(now, t0, v.fade));
}

// crates/cubarium-gpu/shaders/sky_fan.wgsl
fn escapes(r: u32, x: i32, fy: i32, z: i32) -> bool {
    let s = rays[r];
    let h = i32(p.h);
    let d = i32(p.d);
    for (var k = 0u; k < s.y; k++) {
        let o = steps[s.x + k];
        let sy = fy + o.y;
        if (sy >= h) { return true; }
        var sz = z + o.z;
        if (sz < 0 || sz >= d) {
            if (p.wrapZ == 0u) { return true; }
            sz = ((sz % d) + d) % d;
        }
        if (sy > p.top) { return true; }
        if (isSolid(x + o.x, u32(sy), u32(sz))) { return false; }
    }
    return false;
}


// crates/cubarium-gpu/shaders/mesh_shade.wgsl
fn msNeighbour(p: vec2<i32>, size: vec2<i32>, want: vec2<u32>) -> vec2<i32> {
    for (var j = -1; j <= 1; j++) {
        for (var k = -1; k <= 1; k++) {
            let q = clamp(p + vec2(k, j), vec2(0), size - 1);
            let m = msKeys[q.y * size.x + q.x];
            if (m.x == want.x && (m.y & KEY_TEXEL) == want.y) { return q; }
        }
    }
    return vec2(-1);
}

// crates/cubarium-gpu/shaders/rcore_fine_live_cs.wgsl
fn liveTriBox(v0: vec3<f32>, v1: vec3<f32>, v2: vec3<f32>, h: f32) -> bool {
    let lo = min(min(v0, v1), v2);
    let hi = max(max(v0, v1), v2);
    if (any(lo > vec3(h)) || any(hi < vec3(-h))) { return false; }
    let e0 = v1 - v0;
    let e1 = v2 - v1;
    let e2 = v0 - v2;
    let n = cross(e0, e1);
    if (abs(dot(n, v0)) > h * (abs(n.x) + abs(n.y) + abs(n.z))) { return false; }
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
            if (min(min(p.x, p.y), p.z) > r || max(max(p.x, p.y), p.z) < -r) { return false; }
        }
    }
    return true;
}


// crates/cubarium-gpu/shaders/world.wgsl
fn figureShades(p: vec3<f32>) -> bool {
    if (u.figSun.w < 0.5) { return false; }
    let fx = p.x - p.y * u.figSun.x;
    let fz = p.z - p.y * u.figSun.y - u.figSun.z;
    let t = vec2((fx - f32(W) * floor(fx / f32(W))) * u.figMap.x, fz * u.figMap.y);
    if (WRAP_Z) {
        // A torus: the map's z runs past the world's ends either side (rays through the box),
        // and a figure across the z seam shades `p` from a lap away: read `p`'s first-lap
        // place and its copies a lap either way.
        let zc = p.z - f32(D) * floor(p.z / f32(D)) - p.y * u.figSun.y - u.figSun.z;
        for (var k = -1; k <= 1; k++) {
            let ty = (zc + f32(k * D)) * u.figMap.y;
            if (ty < 0.0 || ty >= u.figMap.w) { continue; }
            let top = textureLoad(figSunTex, vec2<i32>(min(vec2(t.x, ty), u.figMap.zw - 1.0)), 0) * f32(H);
            if (top > p.y + 0.25) { return true; }
        }
        return false;
    }
    if (t.y < 0.0 || t.y >= u.figMap.w) { return false; }
    let top = textureLoad(figSunTex, vec2<i32>(min(t, u.figMap.zw - 1.0)), 0) * f32(H);
    return top > p.y + 0.25;
}

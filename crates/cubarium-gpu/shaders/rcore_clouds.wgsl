// CLOUDS and CLOUD-VOXELS (Wrysk, 2026-12-07: "obviously the clouds arent going to be generated
// by a shader... theyre objects in the sky now"): what the atmosphere pass (`rcore_sky.wgsl`'s
// `atmosClouds`) does with the stored cloud cells (`render_core/cloud_cells.rs`), and the
// helpers the cells' own pass (`rcore_cloud_cells.wgsl`) shares. Composed after
// `rcore_sky.wgsl` into the core's module. Nothing here makes a cloud up: the cells are drawn
// as translucent cubes by their own pass into `clAccum` and `clReveal` (an order-independent
// blend), and this lays that over the picture and darkens the ground under the cells' columns.
//
// The slab: world y from `sk.c0.x` to `sk.c0.y` (whole layers of `sk.c0.z`), every lap of the
// map, drawn under the curve as the land is (`rcBendDrop`). The clouds drift along +x by the
// weather's drift (`u.cloudK.y`): the cells sit in the clouds' own frame, world x = frame x +
// drift.

override CLOUD_VOLUME: bool = false;

// Optical depth a voxel through a cloud cell (the cells' shadows).
const CL_CELL_SIGMA: f32 = 0.5;

// The cells' columns: their field (0..1, the smooth shape's share of the slab) and how many of
// their cells hold cloud, x fastest then z (`CloudGrid::columns`).
@group(2) @binding(16) var<storage, read> clColumns: array<vec2<f32>>;
// The cells' pass: the weighted sum of their faces' colours (rgb) and weights (a), and how
// much of what is behind them shows through (r).
@group(2) @binding(17) var clAccum: texture_2d<f32>;
@group(2) @binding(18) var clReveal: texture_2d<f32>;

fn clLook() -> i32 { return i32(sk.c0.w + 0.5); }
fn clView() -> i32 { return i32(sk.c1.y + 0.5); }
fn clH() -> f32 { return max(sk.c0.y - sk.c0.x, 1.0); }
// How far from the eye clouds are drawn, ground voxels: the land's full haze distance
// (VIEW-DISTANCE; `Clouds::rows`'s reach), 0 none.
fn clReach() -> f32 { return max(sk.c2.w, 0.0); }

// The cloud's colour: `lit` the sun reaching it (0..1), `up` how high in the cloud (0..1,
// the sky's light). By day the painted clouds' body and shaded underside (storm-coloured as
// today); at night a dark shape against the sky, no glow; a flash lights it. `thick`, the
// column's field (0..1): a storm darkens its thick stretches most and keeps some light in its
// thin ones and on its sunward sides; the colours stay the weather's.
fn clColour(lit: f32, up: f32, thick: f32) -> vec3<f32> {
    let storm = u.cloudK.z;
    let sunUp = smoothstep(0.0, 0.15, u.sunK.y);
    let sunward = clamp(0.2 + 0.8 * lit * sunUp + 0.15 * up, 0.0, 1.0) * (1.0 - 0.45 * storm);
    let dayCol = mix(u.cloudShade.rgb, u.cloudDay.rgb, sunward) * (1.0 - storm * (0.3 + 0.6 * thick));
    // CLOUD-VOXELS-LOOK: out of the day sky's light while the sun is still up or just set
    // (dusk, dawn) the clouds' shade tone, dark (indigo violet), with a little of the sky's
    // zenith: no longer half the sky's horizon, which then is the warm band and made the clouds
    // a muddy brown. At night as before: a dark shape against the night sky.
    let dusk = smoothstep(-0.1, 0.0, u.dayL.w);
    let nightSky = mix(u.skyC.rgb, u.skyHorizon.rgb, 0.5) * (0.45 + 0.15 * up);
    let duskShade = mix(u.cloudShade.rgb * 0.3, u.skyC.rgb, 0.3) * (0.7 + 0.3 * up);
    let nightCol = mix(nightSky, duskShade, dusk) * (1.0 - 0.5 * storm);
    return mix(nightCol, dayCol, u.dayA.w) + u.flashC.rgb * (0.12 + 0.3 * up);
}

// How much of the cloud at drawn point `p` is drawn: faded out over the far half of the reach,
// and `clear-view`'s cone round the line from the eye to the focus (inside it, in front of the
// focus, the clouds thin out; elsewhere they stay).
fn clKeep(p: vec3<f32>) -> f32 {
    let reach = clReach();
    var keep = 1.0;
    if (reach > 0.0) {
        keep = 1.0 - smoothstep(0.5 * reach, reach, rcGroundDistance(p, sk.eye.xyz));
    }
    if (clView() == 1) {
        let rel = p - sk.eye.xyz;
        let z = dot(rel, cam.fwd.xyz);
        let focus = sk.c2.y;
        if (z > 0.0 && z < focus) {
            let r = length(rel - cam.fwd.xyz * z);
            let half = 0.5 * f32(rcSize().y) * sk.c2.x;
            let edge = select(half * sk.v.x, half * sk.right.w * z, skPerspective());
            let inCone = 1.0 - smoothstep(0.7 * edge, 1.3 * edge, r);
            keep *= 1.0 - inCone * (1.0 - smoothstep(0.85 * focus, focus, z));
        }
    }
    return keep;
}

// --- the shadows ---------------------------------------------------------------------------

// Column (i, j)'s field and count: x wraps round the map, z on a torus (off a ring's strip:
// none).
fn clColumn(i: i32, j: i32) -> vec2<f32> {
    let nx = max(i32(sk.c3.z + 0.5), 1);
    let nz = max(i32(sk.c3.w + 0.5), 1);
    var r = vec2(0.0);
    if (WRAP_Z || (j >= 0 && j < nz)) {
        r = clColumns[u32(wrapI(j, nz) * nx + wrapI(i, nx))];
    }
    return r;
}

// How much a cloud's shadow darkens drawn point `point` (drawn, so lifted by the curve's drop
// to the world's): the cells' columns where the sun's ray crosses the slab's middle, times the
// shadow's strength, the day and the sun's height. `smooth` (`sk.c2.z` 0): the columns' field
// filtered between their middles, a soft-edged shape; `cells`: the column's filled cells as
// they stand. A shadow takes the sun's share of the light (`dayL.y`), only while the day sky
// shows (no moon shadows), and eases out as the cover closes in (an overcast day is already
// dimmed by the weather's light).
fn clShadowAt(point: vec3<f32>) -> f32 {
    var s = 0.0;
    let L = u.sunK.xyz;
    let cover = u.cloudK.x;
    let sunShare = clamp(u.dayL.y, 0.0, 1.0) * smoothstep(0.0, 0.3, u.dayA.w);
    let strength = sk.c1.z * sunShare * (1.0 - smoothstep(0.55, 0.97, cover));
    var pw = point;
    pw.y += rcBendDrop(cam.bend, point);
    if (strength > 0.0 && L.y > 0.02 && cover > 0.0 && clLook() > 0 && pw.y < sk.c0.x) {
        let mid = 0.5 * (sk.c0.x + sk.c0.y);
        let xz = pw.xz + L.xz * ((mid - pw.y) / L.y);
        // In the clouds' frame, in columns, from their middles.
        let g = vec2(xz.x - u.cloudK.y, xz.y) / sk.c3.xy - 0.5;
        if (sk.c2.z < 0.5) {
            let i0 = floor(g);
            let t = g - i0;
            let a = clColumn(i32(i0.x), i32(i0.y)).x;
            let b = clColumn(i32(i0.x) + 1, i32(i0.y)).x;
            let c = clColumn(i32(i0.x), i32(i0.y) + 1).x;
            let d = clColumn(i32(i0.x) + 1, i32(i0.y) + 1).x;
            let f = mix(mix(a, b, t.x), mix(c, d, t.x), t.y);
            // The share of the slab the shape fills, its thin edges soft.
            s = 1.0 - exp(-4.8 * f * smoothstep(0.0, 0.3, f));
        } else {
            let n = clColumn(i32(floor(g.x + 0.5)), i32(floor(g.y + 0.5))).y;
            s = 1.0 - exp(-CL_CELL_SIGMA * sk.c0.z * n / L.y);
        }
    }
    return s * strength;
}

// --- what the atmosphere pass lays over the picture ------------------------------------------

// The cells' faces at pixel `p`, premultiplied (colour, coverage): their weighted mean colour
// over the share they cover. Nothing for `off` or the painted sky's look, or when no face was
// drawn this frame (CLOUD-VOXELS-FINISH: none in view; the images are then not read).
fn clComposite(p: vec2<i32>) -> vec4<f32> {
    var r = vec4(0.0);
    if (clView() != 2 && clLook() > 0 && sk.c1.x > 0.5) {
        let a = 1.0 - clamp(textureLoad(clReveal, p, 0).r, 0.0, 1.0);
        if (a > 1e-4) {
            let acc = textureLoad(clAccum, p, 0);
            r = vec4(acc.rgb / max(acc.a, 1e-6) * a, a);
        }
    }
    return r;
}

// The far deck: past the reach the clouds go on, unresolved, as a layer at the slab's middle
// height. A ray that would meet it beyond the reach (low in the sky) takes its mean colour, by
// how much of the sky the cover fills; nothing when the eye is above it. Flat land ends only:
// under the curve the slab sinks to the horizon within the reach.
fn clFar(d: vec3<f32>) -> vec4<f32> {
    var r = vec4(0.0);
    let cover = u.cloudK.x;
    let rise = 0.5 * (sk.c0.x + sk.c0.y) - sk.eye.y;
    let reach = clReach();
    if (sk.c1.w > 0.5 && clView() != 2 && clLook() > 0 && cover > 0.0 && rise > 0.0
        && WRAP_Z && reach > 0.0 && cam.bend.z <= 0.0) {
        let tanE = d.y / max(length(d.xz), 1e-4);
        let at = rise / reach;
        let a = smoothstep(0.1, 0.9, cover) * (1.0 - smoothstep(0.7 * at, 1.15 * at, tanE));
        r = vec4(clColour(0.55, 0.5, 0.7), a);
    }
    return r;
}

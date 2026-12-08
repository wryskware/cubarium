// CLOUD-VOXELS (Wrysk, 2026-12-07: "theyre just giant cubes with some alpha"): the stored cloud
// cells' faces (`render_core/cloud_cells.rs`'s quads) drawn as translucent geometry, before the
// atmosphere pass, into two images the atmosphere lays over the picture (`clComposite`): the
// faces' weighted colours and weights summed (`ccAccum`), and the product of what each lets
// through (`ccReveal`). The blend is order-independent (weighted, by view depth): no sorting,
// no popping between faces however the camera turns. Each face covers `cc.size.w` of what is
// behind it, so a look through n layers of cells crosses n + 1 faces and reads thicker.
//
// One instance a lap of the map round the eye (the cells hold one lap, in the clouds' own frame
// drifted by `cc.map.z`); faces past the reach are dropped whole. The vertices are drawn under
// the horizon's bend as the land's are. Each fragment is tested against what the world passes
// met at its pixel (`atSurface`, the atmosphere's input): in front it shows; behind land it
// shows only as much as the land has faded into the sky. Lit flat per side, the side facing
// the eye: the sun on it, the sky's light from above, storm-darkened (`clColour`).
//
// Composed after the core's module (`rcore.wgsl`, `rcore_sky.wgsl`, `rcore_clouds.wgsl`): group
// 0 the world, group 1 the core's camera, group 2 the atmosphere's colour (9), surface (11) and
// sky block (15), with this pass's own block (50) and faces (51).

struct CloudCam {
    vp: mat4x4<f32>,   // world to clip (wgpu); z is set per vertex
    size: vec4<f32>,   // picture width, height; perspective (1) or parallel rays (0); a face's opacity
    cell: vec4<f32>,   // a cell's x, y, z sides (voxels); the slab's floor (world y)
    map: vec4<f32>,    // the map's width and depth; the drift (voxels, +x); the reach (voxels, 0 none)
    laps: vec4<f32>,   // laps drawn each side of the eye's in x and in z; the eye's x and z
    jit: vec4<f32>,    // the scene's jitter (pixels); the slab's height (voxels); the low sun's glow
    sun: vec4<f32>,    // the blend from the faces' first sun depth to their second; the glow's reach (cells); -; -
}

@group(2) @binding(50) var<uniform> cc: CloudCam;
@group(2) @binding(51) var<storage, read> ccQuads: array<vec4<u32>>;
// CLOUD-VOXELS-LOOK: the first draw's nearest face depth (`ccFrontFrag`), read by the second.
@group(2) @binding(52) var ccFront: texture_2d<f32>;

struct CcVary {
    @builtin(position) pos: vec4<f32>,
    @location(0) world: vec3<f32>,                    // the world point (undrawn)
    @location(1) @interpolate(flat) normal: vec4<f32>, // the face's axis normal; w: cloud both sides
    @location(2) @interpolate(flat) shade: vec4<f32>,  // the cloud's density; the layer's height in the slab (0..1);
                                                       // its cloud's depth toward the sun (cells)
}

const CC_CORNERS = array<vec2<f32>, 6>(
    vec2(0.0, 0.0), vec2(1.0, 0.0), vec2(0.0, 1.0),
    vec2(0.0, 1.0), vec2(1.0, 0.0), vec2(1.0, 1.0),
);

@vertex
fn ccVert(@builtin(vertex_index) vi: u32, @builtin(instance_index) ii: u32) -> CcVary {
    let q = ccQuads[vi / 6u];
    let corner = CC_CORNERS[vi % 6u];
    let at = vec3(f32(q.x & 0xFFFFu), f32(q.y & 0xFFu), f32(q.x >> 16u));
    let axis = (q.y >> 8u) & 3u;
    let sgn = (q.y >> 10u) & 3u;
    let density = f32((q.y >> 16u) & 0xFFu) / 255.0;
    let span = vec2(f32(q.z & 0xFFFFu), f32(q.z >> 16u));
    let cs = cc.cell.xyz;
    let origin = vec3(at.x * cs.x, cc.cell.w + at.y * cs.y, at.z * cs.z);
    var du = vec3(0.0, 0.0, cs.z * span.x);
    var dv = vec3(0.0, cs.y * span.y, 0.0);
    var n = vec3(1.0, 0.0, 0.0);
    if (axis == 1u) {
        du = vec3(cs.x * span.x, 0.0, 0.0);
        dv = vec3(0.0, 0.0, cs.z * span.y);
        n = vec3(0.0, 1.0, 0.0);
    } else if (axis == 2u) {
        du = vec3(cs.x * span.x, 0.0, 0.0);
        dv = vec3(0.0, cs.y * span.y, 0.0);
        n = vec3(0.0, 0.0, 1.0);
    }
    if (sgn == 0u) { n = -n; }
    // This instance's lap, counted from the eye's.
    let wide = 2u * u32(cc.laps.x) + 1u;
    let a = f32(ii % wide) - cc.laps.x;
    let b = f32(ii / wide) - cc.laps.y;
    let lapX = floor((cc.laps.z - cc.map.z) / cc.map.x) + a;
    let lapZ = select(0.0, floor(cc.laps.w / cc.map.y) + b, cc.laps.y > 0.0);
    let off = vec3(cc.map.z + lapX * cc.map.x, 0.0, lapZ * cc.map.y);
    let p = origin + corner.x * du + corner.y * dv + off;
    let centre = origin + 0.5 * (du + dv) + off;
    var clip = cc.vp * vec4(p, 1.0) - rcBendDrop(cam.bend, p) * cc.vp[1];
    clip.z = 0.5 * clip.w;
    // A face wholly past the reach is dropped (every vertex of it alike).
    let gone = cc.map.w > 0.0 && length(centre.xz - cc.laps.zw) > cc.map.w + 0.5 * length(du + dv);
    var o: CcVary;
    o.pos = select(clip, vec4(2.0, 2.0, 2.0, 1.0), gone);
    o.world = p;
    o.normal = vec4(n, select(0.0, 1.0, sgn == 2u));
    let depth = mix(f32(q.w & 0xFFu), f32((q.w >> 8u) & 0xFFu), cc.sun.x);
    o.shade = vec4(density, clamp((p.y - cc.cell.w + 0.5 * cs.y) / max(cc.jit.z, 1.0), 0.0, 1.0), depth, 0.0);
    return o;
}

// CLOUD-VOXELS-LOOK: how much of the sun's light reaches a cloud cell `depth` cells deep toward
// the sun (`cloud_cells::sun_depth`): each cell in the way lets through `exp(-CC_LIGHT * its
// side)`, about two thirds of the light at cell 8. Tops and sun sides of a cloud get it all;
// its lower layers and its core less, its undersides least: the cloud reads as a volume in
// layered steps, as main's blocky march lit its cells by their depth under the cloud's roof.
const CC_LIGHT: f32 = 0.05;

fn ccSunLeft(depth: f32) -> f32 {
    return exp(-CC_LIGHT * depth * cc.cell.x);
}

// CLOUD-VOXELS (Wrysk, 2026-12-07: "sunsets with glows reflecting from the clouds (doesnt
// necessarily have to light anything, could just be like how the clouds are shaded)", and "some
// glow with color all teh way through"): how much a face of normal `n` (the side facing the eye),
// on a cloud cell `depth` cells deep toward the sun, takes the low sun's own colour; `against`
// the view ray's cosine to the sun. As real clouds do: thinner than the reach (`cc.sun.y`) a
// cloud glows all the way through; a thicker one glows on its sun side, its undersides and its
// rim, its core cooler (the shade tone). Strongest on the faces turned toward the sun or down,
// and on everything thin seen against the sun (light scattered forward). `cc.jit.w` the strength.
// CLOUD-VOXELS-LOOK: it follows the sun's own height (`dayL.w`). It was gated by the day sky,
// which is gone by 6 degrees (`weather::DAY_SKY_FROM_DEG`), so at dusk it was multiplied by 0
// and never showed; and faded by the light's height, which then never went under 12 degrees
// (the old shadow floor), so it never came in whole.
fn ccGlow(n: vec3<f32>, depth: f32, against: f32) -> f32 {
    let L = u.sunK.xyz;
    let h = u.dayL.w;
    var g = 0.0;
    if (cc.jit.w > 0.0 && dot(L, L) > 0.25 && h > -0.05) {
        // Low: whole under about 8 degrees, gone by 25; it sets with the sun.
        let low = 1.0 - smoothstep(0.14, 0.42, h);
        let up = smoothstep(-0.05, 0.0, h) * (1.0 - 0.8 * u.cloudK.z);
        let toward = clamp(dot(n, normalize(vec3(L.x, max(L.y, 0.0), L.z))), 0.0, 1.0);
        let under = clamp(-n.y, 0.0, 1.0);
        // How much of the glow gets this deep: falling off over the reach (31 or more: all the
        // way through), so a thick cloud's core stays in the cooler shade tone.
        let reach = cc.sun.y;
        let through = select(exp(-depth / max(reach, 0.5)), 1.0, reach >= 31.0);
        let rim = 0.6 * pow(clamp(against, 0.0, 1.0), 8.0);
        let side = 0.2 + 0.8 * max(toward, 0.8 * under) + rim;
        g = cc.jit.w * low * up * through * side;
    }
    return clamp(g, 0.0, 1.0);
}

// The glow's colour: the sun's own at this hour (`sunLean`: the palette's warm light at a low
// sun), at full brightness whatever the face's own shade (CLOUD-VOXELS-LOOK: it was scaled by
// the face's brightness, so on the dark dusk faces it only re-hued them brown), brighter still
// toward the sun.
fn ccGlowColour(against: f32) -> vec3<f32> {
    let sun = u.sunLean.rgb / max(max(u.sunLean.r, max(u.sunLean.g, u.sunLean.b)), 1e-4);
    return sun * (0.85 + 0.4 * pow(clamp(against, 0.0, 1.0), 4.0));
}

struct CcOut {
    @location(0) accum: vec4<f32>,
    @location(1) reveal: vec4<f32>,
}

// The face's view depth at its pixel (x) and the share of what is behind it it covers there
// (y): its opacity, faded by the reach and the clear view, and only as far as it is not behind
// what the world passes met.
fn ccSeen(v: CcVary) -> vec2<f32> {
    let q = v.pos.xy;
    let o = cam.origin.xyz + q.x * cam.originX.xyz + q.y * cam.originY.xyz;
    let d = normalize(cam.dir.xyz + q.x * cam.dirX.xyz + q.y * cam.dirY.xyz);
    let drawn = rcBent(v.world);
    let z = dot(drawn - o, cam.fwd.xyz);
    // What the world passes met here: in front of it the face shows; behind land, as much as
    // the land has faded into the sky.
    let px = vec2<i32>(q);
    let size = vec2<u32>(cc.size.xy);
    let s = textureLoad(atSurface, rcScenePixel(px, size, textureDimensions(atSurface), cc.jit.xy), 0);
    let depth = bitcast<f32>(s.z);
    var vis = 1.0;
    if (depth < 0.5 * SKY_DEPTH && z > depth) {
        let ca = clamp(textureLoad(atColour, px, 0).a, 0.0, 1.0);
        let point = o + d * (depth / max(dot(d, cam.fwd.xyz), 1e-6));
        vis = (1.0 - ca) + ca * rcFullHaze(rcGroundDistance(point, sk.eye.xyz));
    }
    // Under the layer with parallel rays (which start far behind the picture): only the clouds
    // past the focus.
    if (clView() == 3 && !skPerspective() && z < sk.c2.y) { vis = 0.0; }
    if (z <= 0.0) { vis = 0.0; }
    // CLOUD-VOXELS-LOOK: a face covers `cc.size.w` of what is behind it at a middling density,
    // less at a cloud's thin edges and more in its dense middle (the opacity as an optical
    // depth, times half to one and a half by the density).
    let face = 1.0 - pow(1.0 - clamp(cc.size.w, 0.0, 0.999), 0.5 + v.shade.x);
    return vec2(z, clamp(face * clKeep(drawn) * vis, 0.0, 0.999));
}

// No face at a pixel: the front image's clear value (the half float's largest).
const CC_NONE: f32 = 65504.0;

// CLOUD-VOXELS-LOOK: the first of the two draws: the nearest face that shows at each pixel
// (`ccFront`, a min blend), so the second can weigh each face by how far behind it it lies.
@fragment
fn ccFrontFrag(v: CcVary) -> @location(0) vec4<f32> {
    rcSetup();
    let seen = ccSeen(v);
    return vec4(select(CC_NONE, seen.x, seen.y > 0.02), 0.0, 0.0, 0.0);
}

@fragment
fn ccFrag(v: CcVary) -> CcOut {
    rcSetup();
    let q = v.pos.xy;
    let o = cam.origin.xyz + q.x * cam.originX.xyz + q.y * cam.originY.xyz;
    let d = normalize(cam.dir.xyz + q.x * cam.dirX.xyz + q.y * cam.dirY.xyz);
    let drawn = rcBent(v.world);
    let seen = ccSeen(v);
    let z = seen.x;
    let a = seen.y;
    var out: CcOut;
    out.accum = vec4(0.0);
    out.reveal = vec4(0.0);
    if (a > 0.0) {
        // The side facing the eye.
        var n = v.normal.xyz;
        if (dot(n, drawn - o) > 0.0) { n = -n; }
        // CLOUD-VOXELS-LOOK: lit by its side (the sun on it: tops bright, undersides in the
        // shade tone, sides between) times the sun's light left after the cloud cells in its
        // way; the sky's light from above.
        let L = u.sunK.xyz;
        let facing = clamp(dot(n, L), 0.0, 1.0);
        let skyward = 0.5 + 0.5 * n.y;
        let left = select(0.0, ccSunLeft(v.shade.z), dot(L, L) > 0.25);
        var col = clColour(left * (0.35 + 0.65 * facing), clamp(0.5 * v.shade.y + 0.5 * skyward, 0.0, 1.0), v.shade.x);
        let against = dot(d, L);
        col = mix(col, ccGlowColour(against), ccGlow(n, v.shade.z, against));
        // CLOUD-VOXELS-LOOK: each face weighs as much as the faces in front of it at this pixel
        // let through: by its depth behind the nearest (`ccFront`), a face's opacity lost each
        // cell's side of it. So the face the eye meets first gives the cloud its colour, as an
        // opaque cube's would, and the ones behind show through as much as the cloud is thin
        // (the order-independent blend's weight was a slow fall with the distance from the eye,
        // which gave every face a ray crossed about the same say: a washed mean of them all).
        let front = textureLoad(ccFront, vec2<i32>(q), 0).r;
        let behind = max(z - front, 0.0);
        let per = -log(1.0 - clamp(cc.size.w, 0.05, 0.95)) / max(cc.cell.x, 1.0);
        let w = a * max(exp(-per * behind), 1e-3);
        out.accum = vec4(col * w, w);
        out.reveal = vec4(a);
    }
    return out;
}

// A model of the visible surfaces. The core supplies the same picks, camera rays and
// water depths in orthographic and perspective views. All colours here are linear light.
struct Plan {
    style: vec4<f32>,   // line width at 1080p, emission gain, bloom gain, scanline strength
    mode: vec4<f32>,    // fill opacity, treatment, crossfade, contour interval (voxels)
    blue: vec4<f32>,
    violet: vec4<f32>,
    water: vec4<f32>,
    dark: vec4<f32>,
    volShade: vec4<f32>,  // solid only: share of the volumetric shading, its fill opacity, its bloom gain
}
struct Rays {
    origin: vec4<f32>, stepX: vec4<f32>, stepY: vec4<f32>,
    ray: vec4<f32>, turnX: vec4<f32>, turnY: vec4<f32>, forward: vec4<f32>,
}
@group(0) @binding(0) var<uniform> look: Plan;
@group(0) @binding(1) var<uniform> cam: Rays;
@group(0) @binding(2) var surface: texture_2d<u32>;
@group(0) @binding(3) var waterZ: texture_2d<f32>;
@group(0) @binding(4) var colour: texture_2d<f32>;
@group(0) @binding(5) var sceneOut: texture_storage_2d<rgba16float, write>;

struct Hit { cell: u32, kind: u32, face: u32, depth: f32 }
// A surface texel `s` with the water's depth `w` there (SENSOR: the sensor view reads its own
// snapshot of the surface through this too).
fn hitOf(s: vec4<u32>, w: f32) -> Hit {
    let z = bitcast<f32>(s.z);
    let wet = w < min(1e29, z - 0.001);
    return Hit(s.x, select((s.y >> 11u) & 3u, 4u, wet), select(s.y & 7u, 1u, wet), min(z, w));
}
fn hit(p: vec2<i32>) -> Hit {
    return hitOf(textureLoad(surface, p, 0), textureLoad(waterZ, p, 0).r);
}
fn world(px: vec2<f32>, depth: f32) -> vec3<f32> {
    let d = cam.ray.xyz + px.x * cam.turnX.xyz + px.y * cam.turnY.xyz;
    return cam.origin.xyz + px.x * cam.stepX.xyz + px.y * cam.stepY.xyz
        + d * (depth / max(dot(d, cam.forward.xyz), 0.0001));
}
fn boundary(h: Hit, n: Hit) -> f32 {
    if (h.kind != n.kind || h.face != n.face) { return 1.0; }
    if (h.kind == 3u && h.cell != n.cell) { return 1.0; }
    if (h.kind == 2u && h.cell != n.cell) { return 0.48; }
    if (h.kind == 1u && ((h.cell ^ n.cell) & (511u << 12u)) != 0u) { return 0.85; }
    return 0.0;
}
fn periodic(v: f32, footprint: f32, width: f32) -> f32 {
    let d = abs(fract(v + 0.5) - 0.5) / max(footprint, 0.00001);
    return (1.0 - smoothstep(max(0.0, width * 0.5 - 0.45), width * 0.5 + 0.45, d))
        * (1.0 - smoothstep(0.14, 0.49, footprint));
}
fn lattice(p: vec3<f32>, footprint: vec3<f32>, face: u32, width: f32, spacing: f32) -> f32 {
    let q = p / spacing;
    let f = footprint / spacing;
    let x = periodic(q.x, f.x, width);
    let y = periodic(q.y, f.y, width);
    let z = periodic(q.z, f.z, width);
    if (face == 1u || face == 5u) { return max(x, z); }
    return select(max(x, y), max(y, z), face == 3u || face == 4u);
}
// One pixel's footprint on this face. Intersect the two neighbouring rays with the
// same plane, so a cliff or a stem in the neighbouring pixel cannot inflate its width.
fn onPlane(px: vec2<f32>, pos: vec3<f32>, axis: u32) -> vec3<f32> {
    let origin = cam.origin.xyz + px.x * cam.stepX.xyz + px.y * cam.stepY.xyz;
    let dir = cam.ray.xyz + px.x * cam.turnX.xyz + px.y * cam.turnY.xyz;
    let component = dir[axis];
    let denom = select(-1.0, 1.0, component >= 0.0) * max(0.0001, abs(component));
    return origin + dir * ((pos[axis] - origin[axis]) / denom);
}
// The volumetric treatment's path through one cell: the distance to the cell's back face
// and the recessed lattice found there.
fn throughCell(px: vec2<f32>, pos: vec3<f32>, footprint: vec3<f32>, width: f32) -> vec2<f32> {
    let d = normalize(cam.ray.xyz + px.x * cam.turnX.xyz + px.y * cam.turnY.xyz);
    let inset = pos + d * 0.003;
    let next = floor(inset) + select(vec3(0.0), vec3(1.0), d >= vec3(0.0));
    let dist = (next - inset) / (select(vec3(-1.0), vec3(1.0), d >= vec3(0.0)) * max(abs(d), vec3(1e-6)));
    let t = max(0.0, min(dist.x, min(dist.y, dist.z)));
    let backFace = select(select(0u, 3u, t == dist.x), 1u, t == dist.y);
    return vec2(t, lattice(inset + t * d, footprint, backFace, width, 1.0));
}
fn traversal(t: f32) -> f32 { return 0.25 + 0.75 * (1.0 - exp(-1.8 * t)); }

// The line's width at 1080 lines, scaled to a picture `dims` tall, and how far off a
// pixel's four neighbours are read for its edges.
fn planWidth(dims: vec2<i32>) -> f32 { return max(0.01, look.style.x * f32(dims.y) / 1080.0); }
fn planRadius(dims: vec2<i32>) -> i32 { return max(1, i32(round(planWidth(dims) * 0.65))); }
// Neighbour `i` (+x, -x, +y, -y) of pixel `p` at `radius`, held in the picture.
fn planNeighbour(p: vec2<i32>, i: i32, radius: i32, dims: vec2<i32>) -> vec2<i32> {
    let step = array(vec2(1,0), vec2(-1,0), vec2(0,1), vec2(0,-1))[i];
    return clamp(p + step * radius, vec2(0), dims - 1);
}

// **The model's colour of one surface** (`h`, not the sky) at pixel `p` of a picture `dims`
// big: its four neighbours `n` (`planNeighbour` at `planRadius`), its own colour `own` and,
// for a figure (kind 3), its neighbours' `others`. SENSOR: `rcore_sensor.wgsl` draws the
// drone's sensor view with it.
fn planInk(p: vec2<i32>, dims: vec2<i32>, h: Hit, n: array<Hit, 4>, own: vec3<f32>, others: array<vec3<f32>, 4>) -> vec3<f32> {
    return planInkFilled(p, dims, h, n, own, others, 1.0);
}

// `planInk` with a living thing's (plant or figure, kind 2 or 3) fill times `lifeFill`
// (SENSOR-PROTO-3: the sensor view fills its animal more, so it reads as a solid body; the
// plan view passes 1 and is unchanged).
fn planInkFilled(p: vec2<i32>, dims: vec2<i32>, h: Hit, n: array<Hit, 4>, own: vec3<f32>, others: array<vec3<f32>, 4>, lifeFill: f32) -> vec3<f32> {
    let dark = look.dark.rgb;
    let px = vec2<f32>(p) + 0.5;
    let pos = world(px, h.depth);
    let axis = select(select(2u, 0u, h.face == 3u || h.face == 4u), 1u, h.face == 1u || h.face == 5u);
    let footprint = max(abs(onPlane(px + vec2(1.,0.), pos, axis)-pos),
                        abs(onPlane(px + vec2(0.,1.), pos, axis)-pos));
    let width = planWidth(dims);
    var edge = 0.0;
    var lifeDetail = 0.0;
    var terrace = 0.0;
    let interval = max(0.25, look.mode.w);
    for (var i = 0; i < 4; i++) {
        let neighbour = n[i];
        edge = max(edge, boundary(h, neighbour));
        if (look.mode.y > 1.5 && h.kind == 1u && neighbour.kind == 1u) {
            let y = (h.cell >> 12u) & 511u;
            let ny = (neighbour.cell >> 12u) & 511u;
            if (floor(f32(y) / interval) != floor(f32(ny) / interval)) { terrace = 1.0; }
        }
        if (h.kind == 3u) {
            let other = others[i];
            lifeDetail = max(lifeDetail, length(own - other) / (0.08 + length(own) + length(other)));
        }
    }
    let elevation = 0.5 + 0.5 * sin(pos.y * 0.115);
    var hue = mix(look.blue.rgb, look.violet.rgb, 0.17 + 0.66 * elevation);
    let isLife = h.kind == 2u || h.kind == 3u;
    if (isLife) {
        // Keep the plant/figure palette, even in a dimly lit part of the habitat.
        hue = mix(own / max(max(own.r, max(own.g, own.b)), 0.006), vec3(1.0), 0.075);
        edge = max(edge, 0.75 * smoothstep(0.10, 0.48, lifeDetail));
    } else if (h.kind == 4u) {
        hue = look.water.rgb;
    }
    let side = h.face != 1u && h.face != 5u;
    let planeLight = select(0.95, select(0.44, 0.66, axis == 0u), side);
    let water = h.kind == 4u;
    let grid = lattice(pos, footprint, h.face, width, select(1.0, 2.0, water));
    let major = lattice(pos, footprint, h.face, width, 8.0);
    var fill = look.mode.x * planeLight;
    if (look.mode.y < 0.5) {
        // A. Quiet internal wire, bright silhouettes; living things retain their own outlines.
        if (!isLife) { edge = max(edge, max(grid * 0.15, major * 0.26)); }
    } else if (look.mode.y < 1.5) {
        // B. Light passing through the cell to its back face reveals a second, recessed
        // lattice. Integrated emission increases with the distance traversed in the cell.
        if (!isLife) {
            let through = throughCell(px, pos, footprint, width);
            fill *= traversal(through.x);
            edge = max(edge, max(0.22 * grid, max(0.30 * major, 0.10 * through.y)));
        }
    } else {
        // C. Closed dark planes with elevation bands following the exposed terrain faces.
        if (!isLife) {
            if (h.kind == 1u && side) {
                terrace = max(terrace, periodic(pos.y / interval, footprint.y / interval, width * 1.6));
            }
            // A dark, continuous plane between survey lines. Give major elevations a
            // separate colour so the contour can be followed around a bluff.
            if (h.kind == 1u) {
                hue = mix(look.violet.rgb, look.blue.rgb, terrace);
                edge = max(0.56 * edge, terrace);
            } else {
                edge = max(edge, 0.32 * major);
            }
        }
        fill *= 0.4 + 0.6 * elevation;
        // A share of the volumetric treatment's face shading on top of the dark planes:
        // its fill lift, grown by the distance through each cell, and the recessed lattice.
        let share = look.volShade.x;
        if (share > 0.0) {
            var lift = look.volShade.y * planeLight;
            if (!isLife) {
                let through = throughCell(px, pos, footprint, width);
                lift *= traversal(through.x);
                edge = max(edge, share * 0.10 * through.y);
            }
            fill += share * lift;
        }
    }
    if (isLife && lifeFill != 1.0) { fill *= lifeFill; }
    let ink = hue * (fill + edge * look.style.y);
    return dark + ink;
}

@compute @workgroup_size(8, 8)
fn scene(@builtin(global_invocation_id) gid: vec3<u32>) {
    let dims = vec2<i32>(textureDimensions(surface));
    let p = vec2<i32>(gid.xy);
    if (any(p >= dims)) { return; }
    let h = hit(p);
    if (h.kind == 0u) {
        textureStore(sceneOut, p, vec4(look.dark.rgb, 1.0));
        return;
    }
    let radius = planRadius(dims);
    var n: array<Hit, 4>;
    var others: array<vec3<f32>, 4>;
    for (var i = 0; i < 4; i++) {
        let q = planNeighbour(p, i, radius, dims);
        n[i] = hit(q);
        if (h.kind == 3u) { others[i] = textureLoad(colour, q, 0).rgb; }
    }
    textureStore(sceneOut, p, vec4(planInk(p, dims, h, n, textureLoad(colour, p, 0).rgb, others), 1.0));
}

@group(0) @binding(6) var sceneIn: texture_2d<f32>;
@group(0) @binding(7) var haloOut: texture_storage_2d<rgba16float, write>;
@group(0) @binding(8) var haloIn: texture_2d<f32>;
@group(0) @binding(9) var linearSampler: sampler;
@group(0) @binding(10) var normalIn: texture_2d<f32>;
@group(0) @binding(11) var shownOut: texture_storage_2d<rgba16float, write>;

// Collect the energy from the full-resolution lines before spreading it. Narrow strokes
// and marks survive even between quarter-resolution texel centres.
@compute @workgroup_size(8, 8)
fn downsample(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (any(gid.xy >= textureDimensions(haloOut))) { return; }
    let dims = vec2<f32>(textureDimensions(sceneIn));
    let centre = vec2<f32>(gid.xy * 4u) + 2.0;
    var sum = vec3(0.0);
    for (var j = -1; j <= 1; j += 2) {
        for (var i = -1; i <= 1; i += 2) {
            sum += textureSampleLevel(sceneIn, linearSampler, (centre + vec2<f32>(f32(i), f32(j))) / dims, 0.0).rgb;
        }
    }
    textureStore(haloOut, gid.xy, vec4(sum * 0.25, 1.0));
}

// The scanlines' share of row `y` of a picture `height` rows tall.
fn planScan(y: i32, height: u32) -> f32 {
    let scan = 0.5 + 0.5 * cos(6.2831853 * (f32(y) + 0.5) / max(2.0, 3.0 * f32(height) / 1080.0));
    return 1.0 - look.style.w * scan;
}

@compute @workgroup_size(8, 8)
fn finish(@builtin(global_invocation_id) gid: vec3<u32>) {
    let dims = textureDimensions(sceneIn);
    if (any(gid.xy >= dims)) { return; }
    let p = vec2<i32>(gid.xy);
    let uv = (vec2<f32>(p) + 0.5) / vec2<f32>(textureDimensions(haloIn) * 4u);
    let spread = max(0.75, f32(dims.y) / 1080.0) * 1.6 / vec2<f32>(textureDimensions(haloIn));
    var halo = textureSampleLevel(haloIn, linearSampler, uv, 0.0).rgb * 0.25;
    for (var i = 0; i < 4; i++) {
        let delta = array(vec2(1.,0.), vec2(-1.,0.), vec2(0.,1.), vec2(0.,-1.))[i];
        halo += 0.1875 * textureSampleLevel(haloIn, linearSampler, uv + spread * delta, 0.0).rgb;
    }
    var rgb = (textureLoad(sceneIn, p, 0).rgb + max(halo - look.dark.rgb, vec3(0.0)) * mix(look.style.z, look.volShade.z, look.volShade.x))
        * planScan(p.y, dims.y);
    if (look.mode.z < 1.0) { rgb = mix(textureLoad(normalIn, p, 0).rgb, rgb, look.mode.z); }
    textureStore(shownOut, p, vec4(rgb, 1.0));
}

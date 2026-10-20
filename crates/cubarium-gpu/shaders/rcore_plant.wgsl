// RC-LIFE: the plant pass in the render core, today's plant path (`plant.vert.wgsl`,
// `plant_vis.frag.wgsl`, `plant_shade.frag.wgsl`) rastered from the free camera. The core's
// own walk leaves out the dry plant cells this pass draws (`rcPassed`).
//
// **Visibility.** One instance a plant cell, its box this frame (`plantBox`: swayed by its
// plant's tip times its weight, scaled about its centre by its grow-in or shrink-out) on each
// lap the view sees, its faces toward the camera into the layer (the picture at `pc.k.y`
// samples a pixel axis, today's plant supersample). A sample records the cell, which face and
// which of its S x S texels, and its view depth, or nothing where the face's glyph or leaf
// cutout has a hole there (`rcGlyphOpaque`). A drape cord is today's: a card in its cell's
// front plane, seen from either side, widened by the long wave's swing, the cord tested
// where the swaying cell puts it (`plantCordShows`).
//
// **Shade**, full screen: each pixel's samples in front of the core's depth, each distinct
// texel lit once at the cell's resting place by the core's own face rule (`rcGlyphFace`), so
// a plant cell shows the stamped cell's colours, light and shadow; their mean goes over the
// core's colour by coverage. It writes the occluder for every pixel: the core's depth, or
// the nearest plant sample in front of it, which the animals test against; and, where a pixel
// is at least half plant, its surface (the cell at rest, its view depth and the glow it sends
// the bloom).

@group(3) @binding(16) var plantLayer: texture_2d<u32>;
@group(3) @binding(17) var plantCoreDepth: texture_2d<f32>;
@group(3) @binding(18) var plantSurface: texture_storage_2d<rgba32uint, write>;

// FAR-512: the plant passes' work counters (`Life::work_counts`), a debug switch: the shade
// pass adds while `on` is set; the visibility pass only in its counting entry point
// (`rcPlantVisCount`: a fragment shader that writes storage loses its early depth test, so
// the drawn one has no write in it).
struct PlantCount {
    on: u32,
    pad0: u32,
    pad1: u32,
    pad2: u32,
    n: array<atomic<u32>, 28>,
}
@group(2) @binding(5) var<storage, read_write> plantCount: PlantCount;
const PL_N_FRAGS = 0u;     // visibility: fragments run
const PL_N_WRITTEN = 1u;   // visibility: fragments written (not discarded)
const PL_N_PIXELS = 2u;    // shade: pixels with a plant sample in the layer
const PL_N_SAMPLES = 3u;   // shade: the layer's plant samples
const PL_N_HIDDEN = 4u;    // shade: samples behind the core's surface
const PL_N_TEXELS = 5u;    // shade: distinct texels shaded
const PL_N_SUNS = 6u;      // shade: sun queries
const PL_N_SHOWN = 7u;     // shade: pixels a plant covers

fn plantTally(i: u32, k: u32) {
    if (plantCount.on != 0u && k != 0u) { atomicAdd(&plantCount.n[i], k); }
}

const CORNER = array(vec2(0.0, 0.0), vec2(1.0, 0.0), vec2(1.0, 1.0), vec2(0.0, 0.0), vec2(1.0, 1.0), vec2(0.0, 1.0));

// `plant_main.wgsl`'s: which voxel a cell draws.
fn plantVoxel(c: vec4<u32>, v: ptr<function, vec4<u32>>) -> bool {
    if (plantDying(c)) {
        *v = plantCarried(c);
        return true;
    }
    let p = plantCellAt(c);
    *v = at(p.x, p.y, p.z);
    return plantHidden(*v);
}

// `plant_vis.frag.wgsl`'s: a drape cord's sample at `uv` across and down the swaying cell's
// front face.
fn plantCordShows(c: vec4<u32>, p: vec3<i32>, uv: vec2<f32>) -> bool {
    let wc = plantWeight(c);
    var wf = vec2(wc);
    if (!plantDying(c) && (c.w >> 31u) != 0u) {
        wf = vec2(f32((c.w >> 12u) & 4095u), f32(c.w & 4095u)) / 4095.0;
    }
    let sh = tips[plantOf(c)] * (wf - wc) * f32(S);
    if (cordWave()) { return cordWaveCovers(p, uv.y, uv.x * f32(S), cordAmp(false), sh); }
    let e = cordEnds(p.x, p.y, p.z) + sh;
    return cordCovers(e.x, e.y, uv.y, uv.x * f32(S));
}

struct PlantV {
    @builtin(position) position: vec4<f32>,
    @location(0) @interpolate(flat) vId: u32,   // cell << 3 | face
    @location(1) vUV: vec2<f32>,                // across the face, and down from its dv = 0 edge
    @location(2) vDepth: f32,
}

fn plantCull() -> PlantV {
    var out: PlantV;
    out.position = vec4(2.0, -2.0, 2.0, 1.0);
    out.vId = 0u;
    out.vUV = vec2(0.0);
    out.vDepth = 0.0;
    return out;
}

// Face k's across (du) and down-from (toward dv = 0) axes, as `rcFrame`'s.
fn plantFaceU(n: vec3<i32>) -> vec3<f32> {
    if (n.y != 0) { return vec3(1.0, 0.0, 0.0); }
    if (n.z != 0) { return vec3(f32(-n.z), 0.0, 0.0); }
    return vec3(0.0, 0.0, f32(n.x));
}
fn plantFaceV(n: vec3<i32>) -> vec3<f32> {
    if (n.y != 0) { return vec3(0.0, 0.0, 1.0); }
    return vec3(0.0, 1.0, 0.0);
}

@vertex
fn rcPlantVert(@builtin(instance_index) instanceIndex: u32, @builtin(vertex_index) vertexIndex: u32) -> PlantV {
    setWorld();
    let inst = i32(instanceIndex);
    let vertex = i32(vertexIndex);
    let c = cells[inst];
    if (plantScale(c) <= 0.0) { return plantCull(); }
    var v: vec4<u32>;
    if (!plantVoxel(c, &v)) { return plantCull(); }
    let k = vertex / 6;
    let cord = cordCell(v);
    if (cord && k != 0) { return plantCull(); }
    var ab = CORNER[vertex % 6];
    var ctr: vec3<f32>;
    var h: f32;
    plantBox(c, &ctr, &h);
    ctr.x += f32(pc.k.z) * life.k.x;
    let ni = lifeFaceN(k);
    let n = vec3<f32>(ni);
    let fc = ctr + n * h;
    if (!cord && !lifeFacing(n, fc)) { return plantCull(); }
    // A drape cell's card reaches the long wave's swing either side (`plant.vert.wgsl`).
    var span = vec2(0.0, 1.0);
    if (cord && pc.t.w > 0.5) { span = vec2(0.5 - pc.t.w, 0.5 + pc.t.w); }
    ab.x = mix(span.x, span.y, ab.x);
    let p = fc + plantFaceU(ni) * (ab.x - 0.5) * 2.0 * h + plantFaceV(ni) * (0.5 - ab.y) * 2.0 * h;
    var out: PlantV;
    out.position = life.viewProj * vec4(p, 1.0);
    out.vId = (u32(inst) << 3u) | u32(k);
    out.vUV = ab;
    out.vDepth = lifeDepth(p);
    return out;
}

// A fragment's sample, or false where the glyph or the leaf has a hole (discarded).
fn plantVisOf(in: PlantV, out: ptr<function, vec4<u32>>) -> bool {
    let inst = i32(in.vId >> 3u);
    let k = i32(in.vId & 7u);
    let c = cells[inst];
    var v: vec4<u32>;
    if (!plantVoxel(c, &v)) { return false; }
    let p = plantCellAt(c);
    let uv = in.vUV;
    if (cordCell(v)) {
        if (!plantCordShows(c, p, uv)) { return false; }
    } else if (uv.x < 0.0 || uv.x >= 1.0) {
        return false;
    }
    let n = lifeFaceN(k);
    let du = clamp(i32(floor(uv.x * f32(S))), 0, S - 1);
    let dv = clamp(i32(floor(uv.y * f32(S))), 0, S - 1);
    if (!rcGlyphOpaque(p, n, v, rcFrameAt(p, n, du, dv))) { return false; }
    *out = vec4(u32(inst + 1), u32(k) | (u32(du) << 3u) | (u32(dv) << 7u), bitcast<u32>(in.vDepth), 0u);
    return true;
}

@fragment
fn rcPlantVis(in: PlantV) -> @location(0) vec4<u32> {
    rcSetup();
    var out: vec4<u32>;
    if (!plantVisOf(in, &out)) { discard; }
    return out;
}

// FAR-512: the visibility pass's counting build (`Life::set_counting`), the same samples.
@fragment
fn rcPlantVisCount(in: PlantV) -> @location(0) vec4<u32> {
    rcSetup();
    plantTally(PL_N_FRAGS, 1u);
    var out: vec4<u32>;
    if (!plantVisOf(in, &out)) { discard; }
    plantTally(PL_N_WRITTEN, 1u);
    return out;
}

const PLANT_SAMPLES = 16;

// RC-LOD: whether a plant face texel at view depth `z` spans fewer than `life.lod.x` pixels
// (a pixel's footprint there: the ray step a pixel down plus the fan's), so its cell is
// shaded as one box.
fn plantOneBox(z: f32) -> bool {
    if (life.lod.x <= 0.0) { return false; }
    let foot = length(cam.originY.xyz) + length(cam.dirY.xyz) * z / max(abs(dot(cam.dir.xyz, cam.fwd.xyz)), 1e-6);
    return 1.0 < life.lod.x * f32(S) * foot;
}

struct PlantShadeOut {
    @location(0) colour: vec4<f32>,
    @location(1) occluder: f32,
}

@fragment
fn rcPlantShade(@builtin(position) fragCoord: vec4<f32>) -> PlantShadeOut {
    rcSetup();
    let px = vec2<i32>(fragCoord.xy);
    let wz = textureLoad(plantCoreDepth, px, 0).r;
    var out: PlantShadeOut;
    out.colour = vec4(0.0);
    out.occluder = wz;
    let aa = clamp(pc.k.y, 1, 4);
    var keys: array<vec2<u32>, PLANT_SAMPLES>;
    // Each key's texel: its own, or under RC-LOD's one box the first sample's on that face.
    var texel: array<u32, PLANT_SAMPLES>;
    var counts: array<f32, PLANT_SAMPLES>;
    var depths: array<f32, PLANT_SAMPLES>;
    var m = 0;
    var nSamples = 0u;
    var nHidden = 0u;
    for (var j = 0; j < aa; j++) {
        for (var i = 0; i < aa; i++) {
            let s = textureLoad(plantLayer, px * aa + vec2(i, j), 0);
            if (s.x == 0u) { continue; }
            nSamples += 1u;
            let z = bitcast<f32>(s.z);
            // The core's own surface in front hides the sample.
            if (z > wz + life.k.y) { nHidden += 1u; continue; }
            var key = s.xy;
            if (plantOneBox(z)) { key.y = key.y & 7u; }
            var e = 0;
            for (; e < m; e++) {
                if (all(keys[e] == key)) { break; }
            }
            if (e == m) {
                keys[m] = key;
                texel[m] = s.y;
                counts[m] = 0.0;
                depths[m] = z;
                m += 1;
            }
            counts[e] += 1.0;
            depths[e] = min(depths[e], z);
        }
    }
    if (plantCount.on != 0u && nSamples > 0u) {
        plantTally(PL_N_PIXELS, 1u);
        plantTally(PL_N_SAMPLES, nSamples);
        plantTally(PL_N_HIDDEN, nHidden);
        plantTally(PL_N_TEXELS, u32(m));
    }
    if (m == 0) { return out; }
    var col = vec3(0.0);
    var em = vec3(0.0);
    var cover = 0.0;
    var zNear = 3.0e38;
    var best = -1;
    for (var e = 0; e < m; e++) {
        let c = cells[i32(keys[e].x) - 1];
        var v: vec4<u32>;
        plantVoxel(c, &v);
        let p = plantCellAt(c);
        let k = i32(texel[e] & 7u);
        let n = lifeFaceN(k);
        let f = rcFrameAt(p, n, i32((texel[e] >> 3u) & 15u), i32((texel[e] >> 7u) & 15u));
        var rgb = vec3(0.0);
        RC_EMIT = vec3(0.0);
        RC_DEPTH = depths[e];
        if (!rcGlyphFace(p, n, v, f, &rgb)) { continue; }
        col += counts[e] * rgb;
        em += counts[e] * RC_EMIT;
        cover += counts[e];
        zNear = min(zNear, depths[e]);
        if (best < 0 || counts[e] > counts[best]) { best = e; }
    }
    if (plantCount.on != 0u) {
        plantTally(PL_N_SUNS, RC_SUNS);
        plantTally(PL_N_SHOWN, select(0u, 1u, cover > 0.0));
    }
    if (cover <= 0.0) { return out; }
    let inv = 1.0 / f32(aa * aa);
    out.colour = vec4(col * inv, cover * inv);
    out.occluder = min(wz, zNear);
    if (cover * inv >= 0.5) {
        let p = plantCellAt(cells[i32(keys[best].x) - 1]);
        textureStore(plantSurface, px, vec4(lifeCellKey(p), texel[best] | (2u << 11u), bitcast<u32>(depths[best]),
            pack4x8unorm(vec4(rcSrgb(em * inv), 0.0))));
    }
    return out;
}

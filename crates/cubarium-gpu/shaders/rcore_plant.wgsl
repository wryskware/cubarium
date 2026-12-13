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
// PLANT-MV: the velocity target (`fsr_game.rs`; one unwritten texel when the picture has none).
@group(3) @binding(29) var plantMotionOut: texture_storage_2d<r32uint, write>;

// FAR-512: the plant passes' work counters (`Life::work_counts`), a debug switch: the shade
// pass adds while `on` is set; the visibility pass only in its counting entry point
// (`rcPlantVisCount`: a fragment shader that writes storage loses its early depth test, so
// the drawn one has no write in it).
struct PlantCount {
    on: u32,
    pad0: u32,
    pad1: u32,
    pad2: u32,
    n: array<atomic<u32>, 72>,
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
// PLANT-WHY: the light jobs the plan listed (before the room's cap), the job pass's sun
// queries (of PL_N_SUNS), and the texels the shade lit itself (no room for its jobs).
const PL_N_JOBS_LISTED = 32u;
const PL_N_JOB_SUNS = 33u;
const PL_N_SELF_LIT = 34u;

fn plantTally(i: u32, k: u32) {
    if (plantCount.on != 0u && k != 0u) { atomicAdd(&plantCount.n[i], k); }
}

const CORNER = array(vec2(0.0, 0.0), vec2(1.0, 0.0), vec2(1.0, 1.0), vec2(0.0, 0.0), vec2(1.0, 1.0), vec2(0.0, 1.0));

// `plant_main.wgsl`'s: which voxel cell `i` (`c`) draws. Under FEED_LIFE, the expansion's
// cell as it carries it (`lifeVoxel`), its colours set apart (`lifeColours`).
fn plantVoxel(i: u32, c: vec4<u32>, v: ptr<function, vec4<u32>>) -> bool {
    if (FEED_LIFE) { return lifeVoxel(i, c, v); }
    if (plantDying(c)) {
        *v = plantCarried(c);
        return true;
    }
    let p = plantCellAt(c);
    *v = at(p.x, p.y, p.z);
    return plantHidden(*v);
}

// Whether cell `c` (voxel `v`) is a drape cord: under FEED_LIFE its shape cell's drape bit
// (the vertex stage has no colour row to read the role from).
fn plantCord(c: vec4<u32>, v: vec4<u32>) -> bool {
    if (FEED_LIFE) { return u.tex.z > 0 && partOf(v) == CROWN && ((c.w >> 30u) & 1u) != 0u; }
    return cordCell(v);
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
    @location(3) @interpolate(flat) certified: u32,
}

fn plantCull() -> PlantV {
    var out: PlantV;
    out.position = vec4(2.0, -2.0, 2.0, 1.0);
    out.vId = 0u;
    out.vUV = vec2(0.0);
    out.vDepth = 0.0;
    out.certified = 0u;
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

// A witness must actually be in this lap's draw. The adjacent volume texel alone
// cannot prove that: it loses overlapping slots, fine replacements and live scale.
// The witness test's clip position: the camera's, bent as the plant is drawn
// (`lifeCamClip`); a sun caster's test keeps the camera's plain projection, as before.
fn plantWitnessClip(p: vec3<f32>) -> vec4<f32> {
    if (SUN_CASTER == 0u) { return lifeCamClip(p); }
    return life.viewProj * vec4(p, 1.0);
}
fn coveredPlantFace(instance: u32, c: vec4<u32>, ni: vec3<i32>, fc: vec3<f32>, h: f32) -> bool {
    if (!FEED_LIFE || instance == 0u || life.lod.w == 0.0) { return false; }
    let j = lifeCellOf(instance - 1u) & 0x7fffffffu;
    if (j >= arrayLength(&cells)) { return false; }
    let other = cells[j];
    if (any(plantCellAt(other) != plantCellAt(c) + ni) || plantScale(other) != 1.0) { return false; }
    let n = vec3<f32>(ni);
    var ctr: vec3<f32>;
    var radius: f32;
    plantBox(other, &ctr, &radius);
    ctr.x += f32(pc.k.z) * life.k.x;
    if (WRAP_Z) { ctr.z += f32(pc.k.w) * f32(D); }
    let front = ctr + n * radius;
    if (!lifeFacing(n, front)) { return false; }
    // Four strictly interior corners of a convex quad suffice. Clip both planes
    // before using z/w. Reject clipped witnesses and degenerate projections.
    let uAxis = plantFaceU(ni);
    let vAxis = plantFaceV(ni);
    let toEye = select(-life.eye.xyz, life.eye.xyz - fc, life.eye.w > 0.5);
    let along = dot(toEye, n);
    if (!(along > 0.0)) { return false; }
    let intercept = fc + toEye * (dot(front - fc, n) / along) - front;
    let across = abs(vec2(dot(intercept, uAxis), dot(intercept, vAxis)));
    if (any(across > vec2(radius))) { return false; }
    if (life.eye.w < 0.5 && h == radius && any(across != vec2(0.0))) { return false; }
    var projected: array<vec2<f32>, 4>;
    var cover: array<vec2<f32>, 4>;
    var nearest = 1.0;
    var farthest = 0.0;
    var same = true;
    var inside = true;
    for (var i = 0u; i < 4u; i++) {
        let a = select(-1.0, 1.0, i == 1u || i == 2u);
        let b = select(1.0, -1.0, i >= 2u);
        // HORIZON: both faces as the camera draws them (`lifeCamClip`, bent).
        let ca = plantWitnessClip(fc + uAxis * (a * 0.5) * 2.0 * h + vAxis * (b * 0.5) * 2.0 * h);
        let cb = plantWitnessClip(front + uAxis * (a * 0.5) * 2.0 * radius + vAxis * (b * 0.5) * 2.0 * radius);
        inside = inside && ca.w > 0.0 && cb.w > 0.0 && ca.z > 0.0 && cb.z > 0.0 &&
            ca.z < ca.w && cb.z < cb.w && all(abs(cb.xy) < vec2(cb.w));
        same = same && all(ca.xyw == cb.xyw);
        projected[i] = ca.xy / ca.w * pc.layer.xy * 0.5;
        cover[i] = cb.xy / cb.w * pc.layer.xy * 0.5;
        nearest = min(nearest, ca.z / ca.w);
        farthest = max(farthest, cb.z / cb.w);
    }
    if (!inside || !(farthest + 0.0001 < nearest)) { return false; }
    if (!same) {
        let centre = (cover[0] + cover[1] + cover[2] + cover[3]) * 0.25;
        for (var i = 0u; i < 4u; i++) {
            let edge = cover[(i + 1u) % 4u] - cover[i];
            let normal = vec2(-edge.y, edge.x);
            let inward = normal * sign(dot(normal, centre - cover[i]));
            // A whole layer pixel covers raster subpixel snapping and the half-open UV edge.
            let guard = length(normal);
            for (var k = 0u; k < 4u; k++) {
                inside = inside && dot(inward, projected[k] - cover[i]) > guard;
            }
        }
    }
    if (!inside) { return false; }
    var v: vec4<u32>;
    if (!plantVoxel(j, other, &v) || plantCord(other, v)) { return false; }
    lifeColours(j, other, &v);
    return plantHoleFree(v);
}

@vertex
fn rcPlantVert(@builtin(instance_index) instanceIndex: u32, @builtin(vertex_index) vertexIndex: u32) -> PlantV {
    setWorld();
    let listed = lifeCellOf(instanceIndex);
    let inst = i32(listed & 0x7fffffffu);
    let vertex = i32(vertexIndex);
    if (u32(inst) >= arrayLength(&cells)) { return plantCull(); }
    let c = cells[inst];
    if (plantScale(c) <= 0.0) { return plantCull(); }
    var v: vec4<u32>;
    if (!plantVoxel(u32(inst), c, &v)) { return plantCull(); }
    let compact = vertex >= 36;
    var k = (vertex % 36) / 6;
    if (SUN_CASTER != 0u && plantCellAt(c).y >= i32(cam.dir.w)) { return plantCull(); }
    // The proxy keeps one face per stopping cell, perpendicular to the largest
    // component of the light. Gaps between cells and hashed crown holes survive.
    if (SUN_CASTER == 2u) {
        let part = partOf(v);
        if (!(part == TRUNK || ((part == CROWN || part == CROWN_HEART) && !crownLets(v, plantCellAt(c)) && !plantCord(c, v)))) { return plantCull(); }
        let l = u.sunK.xyz;
        k = 1;
        if (abs(l.x) >= max(l.y, abs(l.z))) { k = select(3, 4, l.x > 0.0); }
        else if (abs(l.z) > l.y) { k = select(0, 2, l.z > 0.0); }
    }
    let cord = plantCord(c, v);
    if (cord && k != 0) { return plantCull(); }
    var ab = CORNER[vertex % 6];
    var ctr: vec3<f32>;
    var h: f32;
    plantBox(c, &ctr, &h);
    ctr.x += f32(pc.k.z) * life.k.x;
    // WRAP-RENDER: on a torus this draw's lap in z rides in `k.w` (the world's depth on a ring,
    // which the core's passes do not read).
    if (WRAP_Z) { ctr.z += f32(pc.k.w) * f32(D); }
    if (compact && !cord) {
        // At most one of the two planes normal to each axis can face the camera.
        // Choose its side at the centre. The original test at fc below still rejects
        // both when the eye lies between them, or a parallel view is edge-on.
        let dir = select(-life.eye.xyz, life.eye.xyz - ctr, life.eye.w > 0.5);
        let x = select(3, 4, dir.x > 0.0);
        let y = select(5, 1, dir.y > 0.0);
        let z = select(0, 2, dir.z > 0.0);
        // Ascending face IDs preserve main's primitive order at equal-depth edges.
        let first = min(y, z);
        let last = max(x, y);
        k = vec3(first, x + y + z - first - last, last)[k];
    }
    let ni = lifeFaceN(k);
    let n = vec3<f32>(ni);
    let fc = ctr + n * h;
    if (!cord && !lifeFacing(n, fc)) { return plantCull(); }
    if (compact && !cord && coveredPlantFace(instanceIndex, c, ni, fc, h)) { return plantCull(); }
    // A drape cell's card reaches the long wave's swing either side (`plant.vert.wgsl`).
    var span = vec2(0.0, 1.0);
    if (cord && pc.t.w > 0.5) { span = vec2(0.5 - pc.t.w, 0.5 + pc.t.w); }
    ab.x = mix(span.x, span.y, ab.x);
    let p = fc + plantFaceU(ni) * (ab.x - 0.5) * 2.0 * h + plantFaceV(ni) * (0.5 - ab.y) * 2.0 * h;
    var out: PlantV;
    out.position = lifeProject(p);
    out.vId = (u32(inst) << 3u) | u32(k);
    out.vUV = ab;
    out.vDepth = lifeDepth(p);
    out.certified = listed >> 31u;
    return out;
}

// The sample's words: `rcore_plant_id.wgsl` (prepended).

// The atlas proof covers every front/cap texel, including the bottom's last front row.
// Use the colour row and glyph chosen for this very fragment (including a retarget fade
// or the emissive glyph bit). Only leaf and drape roles can discard on material alpha.
fn plantHoleFree(v: vec4<u32>) -> bool {
    let part = partOf(v);
    let role = i32(stylePigment(0, v).a + 0.5);
    let mask = u32(life.lod.y) | (u32(life.lod.z) << 16u);
    let noFaceTextures = speciesSlot(v, false) < 0 && speciesSlot(v, true) < 0
        && !texOn(roleSlot(v, false)) && !texOn(roleSlot(v, true));
    return plantBlockPart(part) && !ownCord(v) && (role <= ROLE_BARK || role > ROLE_DRAPE || noFaceTextures)
        && (mask & (1u << u32(part * 8 + glyphOf(v)))) != 0u;
}

// A fragment's sample, or false where the glyph or the leaf has a hole (discarded).
fn plantVisOf(in: PlantV, out: ptr<function, vec2<u32>>, holeFree: ptr<function, bool>) -> bool {
    let inst = i32(in.vId >> 3u);
    let k = i32(in.vId & 7u);
    if (in.certified != 0u) {
        if (in.vUV.x < 0.0 || in.vUV.x >= 1.0) { return false; }
        let uv = vec2<u32>(clamp(floor(in.vUV * f32(S)), vec2(0.0), vec2(f32(S - 1))));
        let texel = u32(k) | (uv.x << 3u) | (uv.y << 7u);
        *holeFree = true;
        *out = plantIdPack(u32(inst + 1), texel, in.vDepth);
        return true;
    }
    let c = cells[inst];
    var v: vec4<u32>;
    if (!plantVoxel(u32(inst), c, &v)) { return false; }
    lifeColours(u32(inst), c, &v);
    let p = plantCellAt(c);
    let uv = in.vUV;
    if (ownCord(v)) {
        if (!plantCordShows(c, p, uv)) { return false; }
    } else if (uv.x < 0.0 || uv.x >= 1.0) {
        return false;
    }
    let n = lifeFaceN(k);
    let du = clamp(i32(floor(uv.x * f32(S))), 0, S - 1);
    let dv = clamp(i32(floor(uv.y * f32(S))), 0, S - 1);
    *holeFree = plantHoleFree(v);
    if (!*holeFree && !rcGlyphOpaque(p, n, v, rcFrameAt(p, n, du, dv))) { return false; }
    let texel = u32(k) | (u32(du) << 3u) | (u32(dv) << 7u);
    *out = plantIdPack(u32(inst + 1), texel, in.vDepth);
    return true;
}

// FINE-PLANTS-3: the plants handing over between their coarse cells and their fine models
// (`fine.rs`'s `FineFrame::handing`): the count, then one word each, sorted, the plant's slot
// over a byte counting its fine Bayer samples (0..16); then each fine copy's x, then its z (f32
// bits), the share taken on that copy's lap alone. The fine model's samples take the first share of a 4 x 4
// dither on the layer's samples (`rcore_fine.wgsl`'s `rcFinePlantVis`), its coarse cells the
// rest, so the one layer holds one plant's sample at each. FINE-PLANTS-6: the list rides in
// `rcExtra` from word PLANT_HAND_AT (`fine_sun.rs`'s `HAND_AT`; a buffer without it lists none),
// so the plant shade and jobs bind no buffer of their own for it.
const PLANT_HAND_AT = 16448u;
const PLANT_HAND_WORDS = 1u + 3u * PF_MAX_ENTRIES;
fn plantHand(i: u32) -> u32 {
    let j = PLANT_HAND_AT + min(i, PLANT_HAND_WORDS - 1u);
    return select(0u, rcExtra[min(j, arrayLength(&rcExtra) - 1u)], j < arrayLength(&rcExtra));
}
const PLANT_BAYER = array(0u, 8u, 2u, 10u, 12u, 4u, 14u, 6u, 3u, 11u, 1u, 9u, 15u, 7u, 13u, 5u);

// The fine share of plant cell `c` on this draw's lap: its slot's, where this lap draws the
// copy the fine pass draws it on (its centre within half a map of that copy's anchor on x and,
// on a torus, on z: `life_cull::HiddenPlant::hides`), else none.
fn plantHandShare(c: vec4<u32>) -> u32 {
    let slot = plantOf(c);
    let n = min(plantHand(0u), PF_MAX_ENTRIES);
    var lo = 0u;
    var hi = n;
    loop {
        if (lo >= hi) { break; }
        let mid = (lo + hi) / 2u;
        if ((plantHand(1u + mid) >> 8u) < slot) { lo = mid + 1u; } else { hi = mid; }
    }
    var share = 0u;
    if (lo < n && (plantHand(1u + lo) >> 8u) == slot) {
        let w = life.k.x;
        let dx = f32(c.x & 4095u) + 0.5 + f32(pc.k.z) * w - bitcast<f32>(plantHand(1u + n + lo));
        var on = dx >= -0.5 * w && dx < 0.5 * w;
        if (WRAP_Z && on) {
            let dz = f32(c.x >> 22u) + 0.5 + f32(pc.k.w) * f32(D) - bitcast<f32>(plantHand(1u + 2u * n + lo));
            on = dz >= -0.5 * f32(D) && dz < 0.5 * f32(D);
        }
        if (on) { share = plantHand(1u + lo) & 255u; }
    }
    return share;
}

// Whether the sample at layer pixel `px` of plant cell `inst` is its fine model's, not its own.
fn plantHandedOver(px: vec2<f32>, inst: u32) -> bool {
    if (!FEED_LIFE || plantHand(0u) == 0u || inst >= arrayLength(&cells)) { return false; }
    let h = plantHandShare(cells[inst]);
    if (h == 0u) { return false; }
    let p = vec2<u32>(px) & vec2(3u);
    return PLANT_BAYER[p.y * 4u + p.x] < h;
}

@fragment
fn rcPlantVis(in: PlantV) -> @location(0) vec2<u32> {
    rcSetup();
    if (plantHandedOver(in.position.xy, in.vId >> 3u)) { discard; }
    var out: vec2<u32>;
    var holeFree = false;
    if (!plantVisOf(in, &out, &holeFree)) { discard; }
    return out;
}

@fragment
fn plantSunMask(in: PlantV) {
    rcSetup();
    var sample: vec2<u32>;
    var holeFree = false;
    if (!plantVisOf(in, &sample, &holeFree)) { discard; }
}

struct CountedPlant {
    @location(0) id: vec2<u32>,
    @location(1) depthWrites: f32,
}

// FAR-512: the visibility pass's counting build (`Life::set_counting`), the same samples.
// Account for the actual swayed, growing cell in this lap. Vertical projection
// scale is independent of camera yaw and applies to parallel views as well.
fn censusBin(i: u32) -> u32 {
    let c = cells[i];
    var centre: vec3<f32>;
    var h: f32;
    plantBox(c, &centre, &h);
    centre.x += f32(pc.k.z) * life.k.x;
    if (WRAP_Z) { centre.z += f32(pc.k.w * D); }
    let clip = life.viewProj * vec4(centre, 1.0);
    let up = vec3(life.viewProj[0].y, life.viewProj[1].y, life.viewProj[2].y);
    let edge = h * life.k.w * length(up) / max(clip.w, 1e-6);
    return censusSpecies(i) * 4u + u32(edge >= 1.0) + u32(edge >= 2.0) + u32(edge >= 4.0);
}

@group(3) @binding(57) var<storage, read> censusDraws: array<vec4<u32>>;
@compute @workgroup_size(256)
fn countPlantCells(@builtin(global_invocation_id) id: vec3<u32>, @builtin(num_workgroups) groups: vec3<u32>) {
    let ordinal = id.x + id.y * groups.x * 256u;
    if (ordinal < censusDraws[u32(pc.k.x)].y) {
        setWorld();
        let i = lifeCellOf(ordinal) & 0x7fffffffu;
        if (i < arrayLength(&cells)) { plantTally(44u + censusBin(i), 1u); }
    }
}

@fragment
fn rcPlantVisCount(in: PlantV) -> CountedPlant {
    rcSetup();
    plantTally(PL_N_FRAGS, 1u);
    // FAR-COVER-2: fragment bins follow the cell bins and the far draw's counters.
    plantTally(60u + censusBin(in.vId >> 3u), 1u);
    plantTally(56u, in.certified);
    // This measures adjacency at rest, including holed and sheared neighbours.
    // The composed volume holds one winner per voxel, not every plant instance.
    let neighbour = plantCellAt(cells[in.vId >> 3u]) + lifeFaceN(i32(in.vId & 7u));
    if (inY(neighbour.y) && !offZ(neighbour.z)) {
        let v = at(neighbour.x, neighbour.y, neighbour.z);
        if (!solidV(v) && plantBlockPart(partOf(v))) { plantTally(8u, 1u); }
    }
    let pixel = vec2<i32>(in.position.xy) / pc.k.y;
    if (in.vDepth > textureLoad(plantCoreDepth, pixel, 0).x + life.k.y) { plantTally(9u, 1u); }
    if (plantHandedOver(in.position.xy, in.vId >> 3u)) { discard; }
    var out: vec2<u32>;
    var holeFree = false;
    if (!plantVisOf(in, &out, &holeFree)) { discard; }
    if (holeFree) { plantTally(13u, 1u); }
    plantTally(PL_N_WRITTEN, 1u);
    // Blending adds one only when the original strict depth test accepts the write.
    return CountedPlant(out, 1.0);
}

const PLANT_SAMPLES = 16;
// Where a FEED_LIFE plant pixel's slot plus one sits in the surface output's info word.
const PLANT_PICK_SHIFT = 13u;

// RC-LOD: whether a plant face texel at view depth `z` spans fewer than `life.lod.x` pixels
// (a pixel's footprint there: the ray step a pixel down plus the fan's), so its cell is
// shaded as one box.
fn plantOneBox(z: f32) -> bool {
    if (life.lod.x <= 0.0) { return false; }
    let foot = length(cam.originY.xyz) + length(cam.dirY.xyz) * z / max(abs(dot(cam.dir.xyz, cam.fwd.xyz)), 1e-6);
    return 1.0 < life.lod.x * f32(S) * foot;
}

// PLANT-MV: point `w` (as drawn) in last picture's centred picture, UV (y down); `now` where
// last picture's camera cannot see it.
fn plantWas(w: vec3<f32>, now: vec2<f32>) -> vec2<f32> {
    let c = life.prevViewProj * vec4(w, 1.0);
    if (c.w <= 1e-6) { return now; }
    return c.xy / c.w * vec2(0.5, -0.5) + 0.5;
}

// PLANT-MV: unbent world point `p` as last picture's bend drew it.
fn plantBentPrev(p: vec3<f32>) -> vec3<f32> {
    return vec3(p.x, p.y - rcBendDrop(life.bendPrev, p), p.z);
}

// PLANT-MV: where the bit of coarse cell `c` at unbent world point `p` (on this draw's lap, on
// face `face`) was last picture less where it is: its plant's tip then less now times the
// cell's weight; a drape cord's own share down the cord (`plantCordShows`'s shift, by the
// face's weights); and the grow-in's scale about the cell's centre then (`plantScaleAt` at last
// picture's clock). Exactly zero where the tip and the scale are unchanged.
fn plantCellBack(c: vec4<u32>, p: vec3<f32>, face: u32) -> vec3<f32> {
    let slot = plantOf(c);
    let tipNow = tips[slot];
    let tipWas = plantPrevTip(slot);
    let wc = plantWeight(c);
    var ctr: vec3<f32>;
    var h: f32;
    plantBox(c, &ctr, &h);
    // The cell's centre on p's lap.
    let ring = life.k.x;
    ctr.x += round((p.x - ctr.x) / ring) * ring;
    if (WRAP_Z) { ctr.z += round((p.z - ctr.z) / f32(D)) * f32(D); }
    let rel = p - ctr;
    let sNow = max(2.0 * h, 1e-6);
    let sWas = plantScaleAt(c, life.motion.z);
    var cordNow = 0.0;
    var cordWas = 0.0;
    let v = vec4(((c.w >> 24u) & 63u) << 2u, 0u, 0u, 0u);
    if (face == 0u && !plantDying(c) && (c.w >> 31u) != 0u && plantCord(c, v)) {
        let wf = vec2(f32((c.w >> 12u) & 4095u), f32(c.w & 4095u)) / 4095.0 - vec2(wc);
        let t = clamp(0.5 - rel.y / sNow, 0.0, 1.0);
        var g = cordAt(wf.x, wf.y, t);
        if (cordWave()) { g = mix(wf.x, wf.y, t); }
        cordNow = tipNow * g * sNow;
        cordWas = tipWas * g * sWas;
    }
    let k = sWas / sNow - 1.0;
    return vec3((tipWas - tipNow) * wc + k * (rel.x - cordNow) + (cordWas - cordNow), k * rel.y, k * rel.z);
}

// PLANT-MV: the motion of the plant sample at pixel centre `px` (its cell or grown face plus
// one `cell1`, its texel bits, its view depth `z`): where it was in last picture's centred
// picture less where it is in this one's, UV (y down, no jitter). The camera's part is FSR's
// inputs pass's own (the point along the pixel's ray at the depth, as last picture's camera
// and bend drew it; none while the camera is unchanged); the sway's part moves the point by
// where its plant was (none while the tips are unchanged).
fn plantVelocity(px: vec2<f32>, cell1: u32, texel: u32, z: f32) -> vec2<f32> {
    let o = cam.origin.xyz + px.x * cam.originX.xyz + px.y * cam.originY.xyz;
    let d = cam.dir.xyz + px.x * cam.dirX.xyz + px.y * cam.dirY.xyz;
    let drawn = o + d * (z / max(dot(d, cam.fwd.xyz), 1e-6));
    let now = (px + life.shift.xy) / life.k.zw;
    var v = vec2(0.0);
    if (life.motion.w == 0.0) {
        var w = drawn;
        w.y += rcBendDrop(life.bend, w) - rcBendDrop(life.bendPrev, w);
        v = plantWas(w, now) - now;
    }
    if (life.motion.y != 0.0) {
        let p = vec3(drawn.x, drawn.y + rcBendDrop(life.bend, drawn), drawn.z);
        var back = vec3(0.0);
        if (plantIsFine(texel)) {
            back.x = plantFineSwayBack(cell1, texel);
        } else {
            back = plantCellBack(cells[cell1 - 1u], p, texel & 7u);
        }
        if (any(back != vec3(0.0))) {
            v += plantWas(plantBentPrev(p + back), now) - plantWas(plantBentPrev(p), now);
        }
    }
    return v;
}

struct PlantShadeOut {
    @location(0) colour: vec4<f32>,
    @location(1) occluder: vec2<f32>,
}

// A pixel's plant samples in front of the core's surface grouped by texel: each texel's key,
// its own texel bits (under RC-LOD's one box the first sample's on that face), its share and
// nearest depth, in the order the samples met them; and the samples and those hidden.
struct PlantGroups {
    keys: array<vec2<u32>, PLANT_SAMPLES>,
    texel: array<u32, PLANT_SAMPLES>,
    counts: array<f32, PLANT_SAMPLES>,
    depths: array<f32, PLANT_SAMPLES>,
    m: i32,
    samples: u32,
    hidden: u32,
}

fn plantGroups(px: vec2<i32>, wz: f32) -> PlantGroups {
    var g: PlantGroups;
    g.m = 0;
    g.samples = 0u;
    g.hidden = 0u;
    let aa = clamp(pc.k.y, 1, 4);
    for (var j = 0; j < aa; j++) {
        for (var i = 0; i < aa; i++) {
            let s = textureLoad(plantLayer, px * aa + vec2(i, j), 0);
            if (plantIdEmpty(s.xy)) { continue; }
            g.samples += 1u;
            let z = plantIdDepth(s.xy);
            // The core's own surface in front hides the sample.
            if (z > wz + life.k.y) { g.hidden += 1u; continue; }
            let texel = plantIdTexel(s.xy);
            var key = vec2(plantIdCell(s.xy), texel);
            // FINE-PLANTS-3: a grown plant's sample names a face of its own (its texel bits).
            if (plantOneBox(z) && !plantIsFine(texel)) { key.y = key.y & 7u; }
            var e = 0;
            for (; e < g.m; e++) {
                if (all(g.keys[e] == key)) { break; }
            }
            if (e == g.m) {
                g.keys[g.m] = key;
                g.texel[g.m] = texel;
                g.counts[g.m] = 0.0;
                g.depths[g.m] = z;
                g.m += 1;
            }
            g.counts[e] += 1.0;
            g.depths[e] = min(g.depths[e], z);
        }
    }
    return g;
}

// One plant texel lit (`rcGlyphFace`): its colour and the light it sends the bloom, or false
// where its glyph has a hole.
fn plantTexelShade(inst: u32, texel: u32, depth: f32, rgb: ptr<function, vec3<f32>>) -> bool {
    if (plantIsFine(texel)) { return plantFineShade(inst, texel, depth, rgb); }
    let c = cells[i32(inst) - 1];
    var v: vec4<u32>;
    plantVoxel(inst - 1u, c, &v);
    lifeColours(inst - 1u, c, &v);
    let p = plantCellAt(c);
    let k = i32(texel & 7u);
    let n = lifeFaceN(k);
    let f = rcFrameAt(p, n, i32((texel >> 3u) & 15u), i32((texel >> 7u) & 15u));
    RC_EMIT = vec3(0.0);
    RC_DEPTH = depth;
    if (rcExtra[24] != 0u) {
        var centre: vec3<f32>;
        var h: f32;
        plantBox(c, &centre, &h);
        RC_PLANT_CENTRE = vec3<f32>(p) + 0.5;
        RC_PLANT_BOX = vec4(centre, 2.0 * h);
    }
    let visible = rcGlyphFace(p, n, v, f, rgb);
    RC_PLANT_BOX = vec4(0.0);
    return visible;
}

// FAR-512: `rcPlantPlan` lists every pixel's texels as jobs, `rcPlantArgs` finalizes the
// dispatch, `rcPlantJob` lights each on a thread of its own (a warp lights one
// texel a thread, coherent sun rays through the canopy, instead of waiting on its slowest
// pixel's loop), and `rcPlantShade` takes their colours. The same computation's colours: the
// picture does not change. A pixel whose jobs find no room (base 0) lights them itself.
struct PlantJobHead {
    groups: atomic<u32>,
    y: u32,
    z: u32,
    count: atomic<u32>,
}
// A job: first its texel's key (`a.x`), texel bits and depth; then its colour's bits (`a.xyz`,
// f32, exact) and the bloom's light (`a.w`, `plantPackLight`), or `PLANT_JOB_HOLE` in `a.x`
// where its glyph has a hole. RF-PLANT-COST: 16 bytes, so the same memory holds two jobs a
// pixel (`life::PLANT_JOB_ROOM`).
struct PlantJob {
    a: vec4<u32>,
}
const PLANT_JOB_HOLE = 0xFFFFFFFFu;

// RF-PLANT-COST: the light a texel sends the bloom in one word, shared-exponent (rgb9e5: 9
// bits each, a 5-bit exponent; non-negative, to 65408). The bloom takes it at 8 bits.
fn plantPackLight(c: vec3<f32>) -> u32 {
    let rc = clamp(c, vec3(0.0), vec3(65408.0));
    let m = max(rc.x, max(rc.y, rc.z));
    if (m <= 0.0) { return 0u; }
    var e = max(-16.0, floor(log2(m))) + 16.0;
    var denom = exp2(e - 24.0);
    if (floor(m / denom + 0.5) >= 512.0) {
        e += 1.0;
        denom *= 2.0;
    }
    let q = vec3<u32>(min(floor(rc / denom + 0.5), vec3(511.0)));
    return q.x | (q.y << 9u) | (q.z << 18u) | (u32(e) << 27u);
}
fn plantUnpackLight(w: u32) -> vec3<f32> {
    let q = vec3(w & 511u, (w >> 9u) & 511u, (w >> 18u) & 511u);
    return vec3<f32>(q) * exp2(f32(w >> 27u) - 24.0);
}
struct PlantJobs {
    head: PlantJobHead,
    job: array<PlantJob>,
}
@group(3) @binding(19) var<storage, read_write> plantJobs: PlantJobs;
// Per pixel: its first job + 1, or 0 (no plant texel, or no room). FINE-PLANTS-6: an image,
// so the plant shade's and jobs' storage buffers stay within the shared device's 13.
// The composite reads this only when this frame had a plan (pc.k.x).
@group(3) @binding(20) var plantJobBase: texture_storage_2d<r32uint, read_write>;

@compute @workgroup_size(8, 8)
fn rcPlantPlan(@builtin(global_invocation_id) gid: vec3<u32>) {
    rcSetup();
    let size = vec2<u32>(pc.layer.zw);
    if (gid.x >= size.x || gid.y >= size.y) { return; }
    let px = vec2<i32>(gid.xy);
    let g = plantGroups(px, textureLoad(plantCoreDepth, px, 0).r);
    var base = 0u;
    let k = u32(g.m);
    if (k > 0u) {
        let b = atomicAdd(&plantJobs.head.count, k);
        if (b + k <= arrayLength(&plantJobs.job)) {
            for (var e = 0; e < g.m; e++) {
                plantJobs.job[b + u32(e)] = PlantJob(vec4(g.keys[e].x, g.texel[e], bitcast<u32>(g.depths[e]), 0u));
            }
            base = b + 1u;
        } else {
            // The first pixel that doesn't fit lights itself. Its partial reservation
            // is inside the dispatch, but contains colours from a previous frame.
            for (var i = b; i < arrayLength(&plantJobs.job); i++) {
                plantJobs.job[i].a.x = PLANT_JOB_HOLE;
            }
        }
    }
    textureStore(plantJobBase, vec2<i32>(gid.xy), vec4(base, 0u, 0u, 0u));
}

// Finalize after every planner invocation has finished. Indirect dispatches over the
// device's 65535-group dimension limit are discarded; 4K can need more than one row.
// Only stored jobs need threads: pixels that ran out of room shade themselves.
@compute @workgroup_size(1)
fn rcPlantArgs() {
    let listed = atomicLoad(&plantJobs.head.count);
    plantTally(PL_N_JOBS_LISTED, listed);
    let count = min(listed, arrayLength(&plantJobs.job));
    let groups = (count + 63u) / 64u;
    let rows = max(1u, (groups + 65534u) / 65535u);
    atomicStore(&plantJobs.head.groups, (groups + rows - 1u) / rows);
    plantJobs.head.y = rows;
    plantJobs.head.z = 1u;
}

fn plantJobIndex(gid: vec3<u32>, groups: vec3<u32>) -> u32 {
    return gid.x + gid.y * groups.x * 64u;
}

@compute @workgroup_size(64)
fn rcPlantJob(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(num_workgroups) groups: vec3<u32>) {
    rcSetup();
    let index = plantJobIndex(gid, groups);
    if (index >= min(atomicLoad(&plantJobs.head.count), arrayLength(&plantJobs.job))) { return; }
    let a = plantJobs.job[index].a;
    if (a.x == PLANT_JOB_HOLE) { return; }
    var rgb = vec3(0.0);
    let drawn = plantTexelShade(a.x, a.y, bitcast<f32>(a.z), &rgb);
    var out = vec4(bitcast<vec3<u32>>(rgb), plantPackLight(RC_EMIT));
    if (!drawn) { out.x = PLANT_JOB_HOLE; }
    plantJobs.job[index] = PlantJob(out);
    if (plantCount.on != 0u) {
        plantTally(PL_N_SUNS, RC_SUNS);
        plantTally(PL_N_JOB_SUNS, RC_SUNS);
    }
}

@fragment
fn rcPlantShade(@builtin(position) fragCoord: vec4<f32>) -> PlantShadeOut {
    rcSetup();
    let px = vec2<i32>(fragCoord.xy);
    let depth = textureLoad(plantCoreDepth, px, 0);
    let wz = depth.r;
    var out: PlantShadeOut;
    out.colour = vec4(0.0);
    out.occluder = select(vec2(select(depth.r, depth.g, depth.g != 0.0), 0.0), depth.rg, RC_FIGURE_WALK);
    let aa = clamp(pc.k.y, 1, 4);
    let g = plantGroups(px, wz);
    let m = g.m;
    if (plantCount.on != 0u && g.samples > 0u) {
        plantTally(PL_N_PIXELS, 1u);
        plantTally(PL_N_SAMPLES, g.samples);
        plantTally(PL_N_HIDDEN, g.hidden);
        plantTally(PL_N_TEXELS, u32(m));
    }
    if (m == 0) { return out; }
    var jobs = 0u;
    if (pc.k.x != 0) { jobs = textureLoad(plantJobBase, px).r; }
    var col = vec3(0.0);
    var em = vec3(0.0);
    // GLOW-HAZE: the same light, each fine sample's times its plant's glow strength.
    var emHaze = vec3(0.0);
    var cover = 0.0;
    var zNear = 3.0e38;
    var best = -1;
    for (var e = 0; e < m; e++) {
        var rgb = vec3(0.0);
        var emit = vec3(0.0);
        if (jobs != 0u) {
            let o = plantJobs.job[jobs - 1u + u32(e)].a;
            if (o.x == PLANT_JOB_HOLE) { continue; }
            rgb = bitcast<vec3<f32>>(o.xyz);
            emit = plantUnpackLight(o.w);
        } else {
            if (!plantTexelShade(g.keys[e].x, g.texel[e], g.depths[e], &rgb)) { continue; }
            emit = RC_EMIT;
        }
        col += g.counts[e] * rgb;
        em += g.counts[e] * emit;
        emHaze += g.counts[e] * emit * select(1.0, plantFineHaze(g.keys[e].x), plantIsFine(g.texel[e]));
        cover += g.counts[e];
        zNear = min(zNear, g.depths[e]);
        if (best < 0 || g.counts[e] > g.counts[best]) { best = e; }
    }
    if (plantCount.on != 0u) {
        plantTally(PL_N_SUNS, RC_SUNS);
        plantTally(PL_N_SHOWN, select(0u, 1u, cover > 0.0));
        plantTally(PL_N_SELF_LIT, select(0u, u32(m), jobs == 0u));
    }
    if (cover <= 0.0) { return out; }
    let inv = 1.0 / f32(aa * aa);
    out.colour = vec4(col * inv, cover * inv);
    out.occluder = lifePlantLimit(depth.rg, zNear);
    if (cover * inv >= 0.5) {
        // Picks (RF-LIFE, plan §2.4): under FEED_LIFE the cell's instance slot plus one over
        // the texel and kind (`life_feed::plant_pick_slot`). FINE-PLANTS-3: a grown plant's
        // face, its plant's slot and the world voxel its voxel lies in (its texel the top face's).
        var p: vec3<i32>;
        var slot: u32;
        var texel = g.texel[best];
        if (plantIsFine(texel)) {
            let f = plantFineFace(g.keys[best].x, texel);
            p = vec3<i32>(floor(f.cell));
            slot = f.slot;
            texel = 3u;
        } else {
            let c = cells[i32(g.keys[best].x) - 1];
            p = plantCellAt(c);
            slot = plantOf(c);
        }
        var info = texel | (2u << 11u);
        if (FEED_LIFE) { info |= (slot + 1u) << PLANT_PICK_SHIFT; }
        // GLOW-HAZE: the pixel's glow strength, its light's (1 where no fine sample has its own).
        let lit = max(em.x, max(em.y, em.z));
        let haze = select(1.0, max(emHaze.x, max(emHaze.y, emHaze.z)) / lit, lit > 0.0);
        textureStore(plantSurface, px, vec4(lifeCellKey(p), info, bitcast<u32>(g.depths[best]),
            pack4x8unorm(vec4(rcSrgb(em * inv), 0.0)) | rcHazeBits(haze)));
        // PLANT-MV: where this plant pixel was last picture, for FSR (object motion only).
        if (FEED_LIFE && life.motion.x != 0.0) {
            let mv = plantVelocity(fragCoord.xy, g.keys[best].x, g.texel[best], g.depths[best]);
            textureStore(plantMotionOut, px, vec4(pack2x16float(mv), 0u, 0u, 0u));
        }
    }
    return out;
}

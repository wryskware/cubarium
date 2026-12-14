// FINE-VOXEL trial (2026-10-23): fine voxel models from their level chains
// (`crates/cubarium-gpu/src/fine.rs`), drawn from the free camera into the figure pass's two
// layers (`rcore_figure.wgsl`) and composited with today's figures: a model whose level is
// changing draws the level it leaves into layer A and the one it reaches into layer B, and the
// composite mixes them by the arriving level's weight (its `Fig.anchor.z`), as it mixes a
// figure's two tiles.
//
// Composed after `voxel.wgsl`, `rcore.wgsl` (regrouped as the life passes' are) and
// `rcore_life.wgsl`.
//
// **Faces.** Every open face of a level is two words (`fine::Grid::faces`): its voxel in the
// level's box, the face (-x, +x, -y, +y, -z, +z), its palette entry, bone and AO crease mask.
// One draw per (model, level, layer): a face's four corners through the pass's shared quad
// index buffer (`pc.k.w` 1), or six unindexed vertices (0); one instance per drawn entry.
//
// **Place.** An entry is a model's level at one place on one lap: its anchor and axes (today's
// figure tile's for an animal, upright for a plant), the level's voxel and box origin in the
// model frame. A plant's voxels move by its tip (the plant pass's `tips`) times the share of
// it their height takes (today's `PlantConfig::weight` law, measured at each voxel's middle:
// the voxels stay cubes). A rigged model's voxels move by their bone's transform this frame
// (today's figure's bones, in the model frame).
//
// **Skin** (FINE-RIG Arm SKIN, `crates/cubarium-gpu/src/fine_skin.rs`): a skinned level's draw
// names its first skin record (`pc.k.z`, -1 none); each face's record holds its voxel's four
// joints, weights and weight gradients. The voxel's middle goes where the weighted sum of its
// bones' rows takes it, its cube turns by that sum's rotation (its first two columns made
// orthonormal), and its faces widen in their own plane by 1 + the first-order gap its
// neighbours open (`fineSkinned`; `fine_skin::skin_voxel` is the same sum on the CPU).
//
// **Shade.** Each face flat in its palette colour, with today's figure light at the fragment:
// the sun march (`rcSun`, with the figures' sun map), the sky plane, the canopy and the glow
// (`rcore_figure.wgsl`'s `rcFigLit`, asked one world voxel out: `FINE_LIFT`), the model crease
// of its open plane over a 4 x 4 grid a face, the haze. An emitting entry draws its glow, as a
// figure's emitter does.

struct FinePush {
    k: vec4<i32>,  // first face of the draw's level, the figures' count before the fine ones,
                   // the level's first skin record (-1: not skinned), 1: indexed quads
                   // (four vertices a face) or 0: six
    origin: vec4<i32>, // LAYER-B-RECT: the screen pixel the layer's texel (0, 0) stands for
                       // (xy); COVER-GUARD: z, this picture's layered focal length (f32 bits;
                       // 0 where a draw gives none); HIDDEN-CULL: w 1, the draw's records are
                       // the card's culled ones (`fineCameraRef`)
}
var<immediate> pc: FinePush;

struct FineEntry {
    pos: vec4<f32>,     // the anchor in the world (voxels), on this lap; w: the level's voxel
    ax: vec4<f32>,      // the model's x (forward), y (up) and z axes in the world
    ay: vec4<f32>,
    az: vec4<f32>,
    origin: vec4<f32>,  // the level's box origin in the model frame; w: the model's top
    sway: vec4<f32>,    // x: the plant's index in `fineTips`, y: the sway's exponent, z: 1 sways,
                        // w: the plant's highest cell over its root
    k: vec4<i32>,       // x: its first bone in `fineBones` (-1: none), y: its figure (local), z: its
                        // first palette entry, -
    sunCast: vec4<f32>, // MODELS-SHADOW, an entry the sun map draws: the whole laps it moves by
                        // into the map's window (x, z), and the share of the map's dither it
                        // covers (from z to w: a fade's two layers take complementary shares)
    // FINE-PLANTS-4, a grown plant's change chain (`fine.rs`'s `grown_words`; all zero
    // otherwise): [0] flags (1: a grown plant, 2: it thins by its fills, bits
    // 4-7 its states, 8-11 its model's), its id (low, high), the order's bit (1: out from the
    // axis) with the glow's dimming above bit 16; [1] the pass's window, grow seconds and
    // jitter, its top; [2].x its reach (f32 bits), .y the glow's ease, .z the glow's strength in the bloom
    // (GLOW-HAZE, `rcore_plant_fine.wgsl`'s `plantFineHaze`); [3 + k] state k's seconds since its change
    // began, colour share, look's first palette row and model state; [7 + k] its fills (24 bits).
    grown: array<vec4<u32>, 11>,
    // FINE-PLANTS-3: x, the entry's level's first face in `fineFaces` (a grown plant's sample in
    // the plant pass names its face from there); QUAD-MERGE: y, 1 when the plant layer draws the
    // level's quads (`rcFinePlantVert`); SENSOR: w, 1 for an animal (`FinePlace::Figure`).
    face: vec4<u32>,
}

struct FinePal {
    base: vec4<f32>,  // linear; w: 1 emits
    emit: vec4<f32>,
}

@group(1) @binding(0) var<storage, read> fineFaces: array<vec2<u32>>;
@group(1) @binding(1) var<storage, read> fineEntries: array<FineEntry>;
@group(1) @binding(2) var<storage, read> finePal: array<FinePal>;
// Three rows `[m0, m1, m2, t]` a bone, model frame: a rest point p goes to M p + t.
@group(1) @binding(3) var<storage, read> fineBones: array<vec4<f32>>;
// The plant pass's tips this frame (voxels along +x at full share).
@group(1) @binding(4) var<storage, read> fineTips: array<f32>;
// Per face of a skinned level: joints, weights (unorm bytes) and weight gradients (1/255 a voxel
// edge), a byte each of four (`fine_skin::SkinRecord`).
@group(1) @binding(5) var<storage, read> fineSkin: array<vec4<u32>>;
// MODELS-SHADOW: the sun map's frame (`render_core/fine_sun.rs`): the sun's x and z over its y,
// one over the heights' scale; the window's first x and z on the y = 0 plane, and its clip
// units a voxel along x and z.
struct FineSunU {
    k: vec4<f32>,
    win: vec4<f32>,
}
@group(1) @binding(6) var<uniform> fineSunU: FineSunU;
// fine/resident.rs: two frame words, a reference per camera instance and
// the resident cover levels. The sun uses fineEntries directly. A grown
// plant's reference carries its arena row and this draw's dither interval.
@group(1) @binding(7) var<storage, read> fineCopies: array<vec4<u32>>;
// HIDDEN-CULL: the card's camera cull (`life_fine_cull.wgsl`) keeps the entries that can show,
// in their order, and its records draw them as instances 0, 1, ... of this list: COVER-CULL:
// each the copy reference of the camera instance it stands for (`fineCopies[2 + instance]`).
@group(1) @binding(8) var<storage, read> fineKeptRefs: array<vec4<u32>>;

// The copy reference a draw's `instanceIndex` stands for: the copies' own, or (the cull's
// records) the cull's list's. One read either way.
fn fineCameraRef(instanceIndex: u32) -> vec4<u32> {
    if (pc.origin.w != 0) { return fineKeptRefs[instanceIndex]; }
    return fineCopies[2u + instanceIndex];
}

fn fineCameraEntry(instanceIndex: u32) -> FineEntry {
    let copyRef = fineCameraRef(instanceIndex);
    var e: FineEntry;
    if (copyRef.y == 0xffffffffu) {
        e = fineEntries[copyRef.x];
    } else {
        let params = fineCopies[1];
        let at = params.w + 3u * copyRef.x;
        let pos = bitcast<vec4<f32>>(fineCopies[at]);
        let shift = bitcast<vec2<f32>>(copyRef.zw);
        let info = fineCopies[at + 2u];
        e.pos = vec4(pos.x + shift.x, pos.y, pos.z + shift.y, pos.w);
        e.ax = vec4(1.0, 0.0, 0.0, 0.0);
        e.ay = vec4(0.0, 1.0, 0.0, 0.0);
        e.az = vec4(0.0, 0.0, 1.0, 0.0);
        e.origin = bitcast<vec4<f32>>(fineCopies[at + 1u]);
        // The high bits describe the level to life_fine_cull.wgsl.
        e.sway = vec4(bitcast<f32>(params.x), f32(info.z & 1u), -2.0, bitcast<f32>(params.y));
        e.k = vec4(-1, i32(copyRef.y), i32(info.x), i32((info.w & 255u) * params.z));
        e.sunCast = bitcast<vec4<f32>>(fineCopies[0]);
        e.face.x = info.y;
    }
    return e;
}

@group(3) @binding(16) var fineOccluder: texture_2d<f32>;

// `figure.wgsl`'s face tables (the faces' order and their unit-square corners).
const FV_O = array(vec3(0.0, 0.0, 1.0), vec3(1.0, 0.0, 0.0), vec3(0.0, 0.0, 1.0), vec3(0.0, 1.0, 0.0), vec3(0.0, 0.0, 0.0), vec3(1.0, 0.0, 1.0));
const FV_U = array(vec3(0.0, 0.0, -1.0), vec3(0.0, 0.0, 1.0), vec3(1.0, 0.0, 0.0), vec3(1.0, 0.0, 0.0), vec3(1.0, 0.0, 0.0), vec3(-1.0, 0.0, 0.0));
const FV_V = array(vec3(0.0, 1.0, 0.0), vec3(0.0, 1.0, 0.0), vec3(0.0, 0.0, -1.0), vec3(0.0, 0.0, 1.0), vec3(0.0, 1.0, 0.0), vec3(0.0, 1.0, 0.0));
const FV_N = array(vec3(-1.0, 0.0, 0.0), vec3(1.0, 0.0, 0.0), vec3(0.0, -1.0, 0.0), vec3(0.0, 1.0, 0.0), vec3(0.0, 0.0, -1.0), vec3(0.0, 0.0, 1.0));
const FV_CORNER = array(vec2(0.0, 0.0), vec2(1.0, 0.0), vec2(1.0, 1.0), vec2(0.0, 0.0), vec2(1.0, 1.0), vec2(0.0, 1.0));
// An indexed quad's four corners (its indices 0 1 2, 0 2 3 make `FV_CORNER`'s two triangles).
const FV_QUAD = array(vec2(0.0, 0.0), vec2(1.0, 0.0), vec2(1.0, 1.0), vec2(0.0, 1.0));
// Crease texels a face edge.
const FV_CREASE = 4;

struct FineV {
    @builtin(position) position: vec4<f32>,
    @location(0) vWorld: vec3<f32>,
    // Across the face 0..1, and down it from its top edge (as the figure pass's `vFace`).
    @location(1) @interpolate(perspective, centroid) vFace: vec2<f32>,
    // Palette entry, crease mask, face, figure id (1-based, in the composite's numbering).
    @location(2) @interpolate(flat) vInfo: vec4<i32>,
    @location(3) @interpolate(flat) vN: vec3<f32>,
    @location(4) @interpolate(flat) vLevel: i32,
    @location(5) @interpolate(flat) vMeadowRoot: vec3<f32>,
    @location(6) @interpolate(perspective, centroid) vCoverDepth: f32,
}

// Number of states in this grown plant's change chain.
fn fineStates(e: FineEntry) -> u32 {
    return clamp((e.grown[0].x >> 4u) & 15u, 1u, 4u);
}

fn fineCull() -> FineV {
    var out: FineV;
    out.position = vec4(2.0, -2.0, 2.0, 1.0);
    out.vWorld = vec3(0.0);
    out.vFace = vec2(0.0);
    out.vInfo = vec4(0);
    out.vN = vec3(0.0, 1.0, 0.0);
    return out;
}

fn fineMove(row: i32, p: vec3<f32>) -> vec3<f32> {
    let q = vec4(p, 1.0);
    return vec3(dot(fineBones[row], q), dot(fineBones[row + 1], q), dot(fineBones[row + 2], q));
}

fn fineTurn(row: i32, v: vec3<f32>) -> vec3<f32> {
    return vec3(dot(fineBones[row].xyz, v), dot(fineBones[row + 1].xyz, v), dot(fineBones[row + 2].xyz, v));
}

// The most a skinned face widens past its edge (`fine_skin::GROW_MAX`).
const SKIN_GROW_MAX = 1.0;

struct FineSkinned {
    centre: vec3<f32>,
    rot: mat3x3<f32>,
    grow: f32,
}

fn fineByte(w: u32, k: u32) -> u32 {
    return (w >> (8u * k)) & 255u;
}

// A skinned voxel with middle `c` (model frame) and edge `size`, by the entry's bones from `base`.
fn fineSkinned(base: i32, rec: vec4<u32>, c: vec3<f32>, size: f32) -> FineSkinned {
    var b0 = vec4(0.0);
    var b1 = vec4(0.0);
    var b2 = vec4(0.0);
    for (var k = 0u; k < 4u; k++) {
        let w = f32(fineByte(rec.y, k)) / 255.0;
        if (w > 0.0) {
            let row = 3 * (base + i32(fineByte(rec.x, k)));
            b0 += w * fineBones[row];
            b1 += w * fineBones[row + 1];
            b2 += w * fineBones[row + 2];
        }
    }
    let q = vec4(c, 1.0);
    let centre = vec3(dot(b0, q), dot(b1, q), dot(b2, q));
    var gaps = 0.0;
    for (var k = 0u; k < 4u; k++) {
        let g = fineByte(rec.z, k);
        if (fineByte(rec.y, k) > 0u && g > 0u) {
            let row = 3 * (base + i32(fineByte(rec.x, k)));
            gaps += f32(g) / 255.0 * length(fineMove(row, c) - centre);
        }
    }
    var out: FineSkinned;
    out.centre = centre;
    out.grow = 1.0 + clamp(gaps / size, 0.0, SKIN_GROW_MAX);
    let x = normalize(vec3(b0.x, b1.x, b2.x));
    let y0 = vec3(b0.y, b1.y, b2.y);
    let y = normalize(y0 - dot(y0, x) * x);
    out.rot = mat3x3(x, y, cross(x, y));
    return out;
}

// Model-frame point `local` of entry `e` (posed by bone row `row`, -1 none) in the world.
fn finePlace(e: FineEntry, row: i32, local: vec3<f32>) -> vec3<f32> {
    var l = local;
    if (row >= 0) { l = fineMove(row, l); }
    return e.pos.xyz + e.ax.xyz * l.x + e.ay.xyz * l.y + e.az.xyz * l.z;
}

// A face's first word (`fine::pack_voxel`): `x | y << 9 | z << 18 | face << 27`, the voxel in
// its level's box (`fine::COORD_BITS` a coordinate) and the face. Kept equal to `fine.rs`'s
// constants by the test `the_shader_reads_the_face_word_as_fine_rs_packs_it`.
const FINE_COORD_BITS = 9u;
const FINE_COORD_MASK = 511u;
const FINE_FACE_SHIFT = 27u;

// --- FINE-PLANTS: a grown plant's voxels arriving, leaving and thinning ----------------------
//
// A grown plant's face word (`cubarium::voxel::fine_plants`): bits 0-11 its colour tuple (a
// palette row for each of its model's states, a look: FINE-PLANTS-4), 12-14 its voxel's
// thinning layer (0 never thinned, else the foliage index + 1), 15-17 the layer of the voxel
// beyond it, 18-25 the crease, 26 a face between two voxels of different world voxels that thin
// apart (drawn while the voxel beyond is not whole), 27 a face between voxels of a change that
// do not both stay (drawn whenever its own voxel is), 28-31 which of the model's states hold
// its voxel (a bit each; all four: it stays).

fn fineMul32(a: u32, b: u32) -> vec2<u32> {
    let a0 = a & 0xFFFFu;
    let a1 = a >> 16u;
    let b0 = b & 0xFFFFu;
    let b1 = b >> 16u;
    let p00 = a0 * b0;
    let p01 = a0 * b1;
    let p10 = a1 * b0;
    let p11 = a1 * b1;
    let mid = (p00 >> 16u) + (p01 & 0xFFFFu) + (p10 & 0xFFFFu);
    return vec2<u32>((p00 & 0xFFFFu) | (mid << 16u), p11 + (p01 >> 16u) + (p10 >> 16u) + (mid >> 16u));
}

fn fineMul64(a: vec2<u32>, b: vec2<u32>) -> vec2<u32> {
    let q = fineMul32(a.x, b.x);
    return vec2<u32>(q.x, q.y + a.x * b.y + a.y * b.x);
}

fn fineShr64(a: vec2<u32>, n: u32) -> vec2<u32> {
    return vec2<u32>((a.x >> n) | (a.y << (32u - n)), a.y >> n);
}

// `model::mix64` (splitmix64's finaliser), in u32 pairs (x low, y high).
fn fineMix64(z0: vec2<u32>) -> vec2<u32> {
    var z = z0;
    z = fineMul64(z ^ fineShr64(z, 30u), vec2<u32>(0x1CE4E5B9u, 0xBF58476Du));
    z = fineMul64(z ^ fineShr64(z, 27u), vec2<u32>(0x133111EBu, 0x94D049BBu));
    return z ^ fineShr64(z, 31u);
}

// `model::keeps` of world voxel offset `off` (unturned, from the root) in foliage layer
// `layer` at fill `q` (24 bits): `idmix` is `mix64(stand id)`.
fn fineKeeps(idmix: vec2<u32>, off: vec3<i32>, layer: u32, q: u32) -> bool {
    let key = vec2<u32>(
        (bitcast<u32>(off.x) & 0xFFFFu) | ((bitcast<u32>(off.y) & 0xFFFFu) << 16u),
        (bitcast<u32>(off.z) & 0xFFFFu) | (layer << 16u),
    );
    return q != 0u && (fineMix64(idmix ^ key).y >> 8u) < q;
}

// A voxel's draw in [0, 1) (its moment's jitter): its place in its level's box, and the level.
fn fineDraw(idmix: vec2<u32>, c: vec3<f32>, size: f32) -> f32 {
    let k = vec2<u32>(u32(c.x) | (u32(c.y) << 16u), u32(c.z) | (u32(size * 256.0) << 16u));
    return f32(fineMix64(idmix ^ fineMix64(k)).y >> 8u) / 16777216.0;
}

// The size a grown plant's voxel shows (0..1), FINE-PLANTS-4: through its plant's change chain.
// `mask` says which of the model's states hold the voxel (a face word's bits 28-31); a state
// holds it where its model state does and, when the plant thins (`layer` 0: never thinned), its
// layer's fill in that state keeps it. Its size is the first state's, then each later state's
// change eases it toward that state's from wherever the changes before have it: arriving it
// grows from its middle over the grow seconds at its moment, leaving it shrinks in the reverse
// order (`PlantTracker::moment`'s rule): its place up from the root (or out from the axis), mixed
// with its draw by the jitter. A change under way when the next comes is not restarted: each
// voxel goes on from where it is. `vm` is its middle (model frame), `c` its place in its level's
// box.
fn fineGrowScale(e: FineEntry, mask: u32, layer: u32, vm: vec3<f32>, c: vec3<f32>, size: f32) -> f32 {
    let n = fineStates(e);
    let thin = layer > 0u && (e.grown[0].x & 2u) != 0u && layer <= 4u;
    // A single state is either absent or whole, also for the voxel beyond a thinning face.
    // Only a partial fill needs the hash: its 24-bit threshold is strictly below 2^24.
    if (n == 1u) {
        if (((mask >> min(e.grown[3].w, 3u)) & 1u) == 0u) { return 0.0; }
        if (!thin) { return 1.0; }
        let q = e.grown[7][layer - 1u];
        if (q == 0u) { return 0.0; }
        if (q >= (1u << 24u)) { return 1.0; }
        let off = vec3<i32>(floor(vm + vec3(0.5, 0.0, 0.5)));
        return select(0.0, 1.0, fineKeeps(fineMix64(e.grown[0].yz), off, layer - 1u, q));
    }
    var g = e.grown;
    let idmix = fineMix64(vec2<u32>(g[0].y, g[0].z));
    let off = vec3<i32>(floor(vm + vec3(0.5, 0.0, 0.5)));
    var bits = 0u;
    for (var k = 0u; k < n; k++) {
        var m = ((mask >> min(g[3u + k].w, 3u)) & 1u) != 0u;
        if (thin && m) {
            m = fineKeeps(idmix, off, layer - 1u, g[7u + k][layer - 1u]);
        }
        bits |= select(0u, 1u << k, m);
    }
    if (bits == 0u) { return 0.0; }
    if (bits == (1u << n) - 1u) { return 1.0; }
    let window = bitcast<f32>(g[1].x);
    let grow = bitcast<f32>(g[1].y);
    let jitter = bitcast<f32>(g[1].z);
    let top = max(bitcast<f32>(g[1].w), 1e-3);
    let reach = max(bitcast<f32>(g[2].x), 1e-3);
    var rank = clamp(vm.y / top, 0.0, 1.0);
    if ((g[0].w & 1u) == 1u) {
        rank = clamp(length(vm.xz) / reach, 0.0, 1.0);
    }
    let draw = fineDraw(idmix, c, size);
    var v = f32(bits & 1u);
    for (var k = 1u; k < n; k++) {
        let m = (bits >> k) & 1u;
        let place = select(1.0 - rank, rank, m == 1u);
        let at = window * ((1.0 - jitter) * place + jitter * draw);
        let since = bitcast<f32>(g[3u + k].x);
        var r = select(0.0, 1.0, since >= at);
        if (grow > 0.0) {
            r = clamp((since - at) / grow, 0.0, 1.0);
        }
        v = mix(v, f32(m), r * r * (3.0 - 2.0 * r));
    }
    return v;
}

// Shared geometry for the figure, plant visibility and sun passes. The plant
// shade reads its own palette tuples from the visible faces in rcore_plant_fine.wgsl.
struct FineCorner {
    q: vec3<f32>,
    mid: vec3<f32>,
    n: vec3<f32>,
    ab: vec2<f32>,
    face: i32,
    w: vec2<u32>,
    cull: bool,
    // FINE-PLANTS-2: a grown plant's voxel's middle in the world, unswayed (the world voxel it
    // lies in), else a point below the world.
    cell: vec3<f32>,
}

// The camera separates grown plants from every other model, so each camera
// entry point supplies a constant. Only the sun draws both kinds together.
fn fineCorner(e: FineEntry, vertexIndex: u32, grown: bool) -> FineCorner {
    let per = select(6u, 4u, pc.k.w == 1);
    let faceIndex = vertexIndex / per;
    return fineCornerOf(e, fineFaces[u32(pc.k.x) + faceIndex], faceIndex, vertexIndex, vec2(1.0), grown);
}

// `fineCorner` of entry `e`'s face word `w` (face `faceIndex` of the draw: its skin record),
// QUAD-MERGE: the corner of a quad of `ext` voxels along the face's U and V from `w`'s.
fn fineCornerOf(e: FineEntry, w: vec2<u32>, faceIndex: u32, vertexIndex: u32, ext: vec2<f32>, grown: bool) -> FineCorner {
    let face = i32((w.x >> FINE_FACE_SHIFT) & 7u);
    let c = vec3(f32(w.x & FINE_COORD_MASK), f32((w.x >> FINE_COORD_BITS) & FINE_COORD_MASK),
        f32((w.x >> (2u * FINE_COORD_BITS)) & FINE_COORD_MASK));
    let size = e.pos.w;
    var shift = vec3(0.0);
    if (e.sway.z > 0.5) {
        // Its share of the plant's tip (along the world's +x) at the voxel's middle height
        // over the root, a cell's middle counted at its index as today's weight counts it.
        let h = e.origin.y + (c.y + 0.5) * size - 0.5;
        let share = pow(clamp(h / max(e.sway.w, 1e-3), 0.0, 1.0), max(e.sway.y, 0.0));
        shift.x = fineTips[u32(e.sway.x)] * share;
    }
    let bone = i32((w.y >> 12u) & 63u);
    // Grown plants use a quarter turn and a wind tip, never bones. The
    // plant entry point passes a constant, so it can shed both pose paths.
    let rigged = !grown && e.k.x >= 0;
    let skinned = rigged && pc.k.z >= 0;
    let row = select(-1, 3 * (e.k.x + bone), rigged && !skinned);
    var n = FV_N[face];
    let base = e.origin.xyz;
    var ab = FV_CORNER[vertexIndex % 6u];
    if (pc.k.w == 1) { ab = FV_QUAD[vertexIndex % 4u]; }
    var midLocal = base + (c + FV_O[face] + 0.5 * (FV_U[face] + FV_V[face])) * size;
    var cornerLocal = base + (c + FV_O[face] + (ab.x * ext.x) * FV_U[face] + (ab.y * ext.y) * FV_V[face]) * size;
    var cull = false;
    var cell = vec3(0.0, -1.0, 0.0);
    if (grown) {
        let vm = base + (c + 0.5) * size;
        cell = finePlace(e, row, vm);
        let s = fineGrowScale(e, (w.y >> 28u) & 15u, (w.y >> 12u) & 7u, vm, c, size);
        cull = s <= 0.0;
        if (!cull && ((w.y >> 26u) & 3u) == 1u) {
            // A face between world voxels that thin apart: drawn while the one beyond is not
            // whole (taken to stay in every state, in its own layer).
            let vn = vm + FV_N[face] * size;
            cull = fineGrowScale(e, 15u, (w.y >> 15u) & 7u, vn, c + FV_N[face], size) >= 1.0;
        }
        if (s < 1.0) {
            midLocal = vm + (midLocal - vm) * s;
            cornerLocal = vm + (cornerLocal - vm) * s;
        }
    }
    if (skinned) {
        let sk = fineSkinned(e.k.x, fineSkin[u32(pc.k.z) + faceIndex], base + (c + 0.5) * size, size);
        let off = (FV_O[face] + ab.x * FV_U[face] + ab.y * FV_V[face] - 0.5) * size;
        let along = dot(off, n);
        midLocal = sk.centre + sk.rot * (n * 0.5 * size);
        cornerLocal = sk.centre + sk.rot * (n * along + sk.grow * (off - n * along));
        n = sk.rot * n;
    } else if (row >= 0) {
        n = fineTurn(row, n);
    }
    let nw = normalize(e.ax.xyz * n.x + e.ay.xyz * n.y + e.az.xyz * n.z);
    let mid = finePlace(e, row, midLocal) + shift;
    var out: FineCorner;
    out.q = finePlace(e, row, cornerLocal) + shift;
    out.mid = mid;
    out.n = nw;
    out.ab = ab;
    out.face = face;
    out.w = w;
    out.cull = cull;
    out.cell = cell;
    return out;
}

// FINE-PLANTS-2: whether world point `p` lies in solid terrain (a grown plant's voxel there is
// not drawn, as the coarse stamp drops a cell in solid terrain). Off the world's front or back:
// not.
fn fineInSolid(p: vec3<f32>) -> bool {
    let c = vec3<i32>(floor(p));
    return !offZ(c.z) && solidAt(c.x, c.y, c.z);
}

// World voxels of near-tip travel at unit wind. A near tier slides as one
// cube. Coarser silhouettes shear continuously from their planted base.
const MEADOW_TIP_TRAVEL = 0.5;
fn fineMeadowBend(tier: f32, h: f32, size: f32, wind: f32) -> f32 {
    let t = min(tier*size, 1.0);
    // A crown stands several cells tall. Lean its whole height, including
    // single-cell tufts, by at most its own height at the strongest setting.
    let slope = clamp(MEADOW_TIP_TRAVEL*wind, -1.0, 1.0);
    return select(min(h, 1.0)*slope, MEADOW_TIP_TRAVEL*t*t*wind, size < 0.25);
}

@vertex
fn rcFineVert(@builtin(instance_index) instanceIndex: u32, @builtin(vertex_index) vertexIndex: u32) -> FineV {
    return fineCameraV(instanceIndex, vertexIndex);
}

// TRI-WHY: the camera vertex as a function, so the counted frame's census draws
// (`rcFineCensusVert`) place every corner by the same code as the picture. One exit here and in
// `fineCameraFacing` (rtx3070_rules.rs, rule 1: a called function that returns a struct).
fn fineCameraV(instanceIndex: u32, vertexIndex: u32) -> FineV {
    let e = fineCameraEntry(instanceIndex);
    let fc = fineCorner(e, vertexIndex, false);
    var v = fineCull();
    if (lifeFacing(fc.n, fc.mid)) { v = fineCameraFacing(e, fc); }
    return v;
}

// The camera vertex of a corner whose face is turned to the camera.
fn fineCameraFacing(e: FineEntry, fc: FineCorner) -> FineV {
    var q = fc.q;
    var gain = 1.0;
    var sheen = 0.0;
    var meadowRoot = vec3(0.0);
    if (e.sway.z < -0.5) {
        // Height above the root travels in the unrigged voxel's bone byte.
        // Each corner measures its height from the same support as its column.
        let tag = (fc.w.y >> 12u) & 63u;
        let y = f32(select(tag, tag & 15u, e.sway.z < -1.5)) + FV_O[fc.face].y
            + fc.ab.x*FV_U[fc.face].y + fc.ab.y*FV_V[fc.face].y;
        let h = y * e.pos.w;
        if (e.sway.z < -1.5) {
            // COVER-MERGE: a still layered entry (moss, sway.y 1) blends its levels by distance
            // as the meadow does, but takes no wind and keeps its own faces' light.
            let still = e.sway.y > 0.5;
            let cell = fc.mid - fc.n*(0.5*e.pos.w);
            let spill = vec2<f32>(vec2u(tag >> 4u, tag >> 5u) & vec2u(1u));
            let source = floor(cell.xz) + spill*select(vec2(-1.0), vec2(1.0), fract(cell.xz) > vec2(0.5));
            let foot = source + 0.5;
            meadowRoot = vec3(foot.x, q.y-h, foot.y);
            // COVER-GUARD: the picture's focal length, not the one its list was made with (a
            // guarded list's camera's differs from this picture's by a few millionths).
            let focal = select(e.sway.x, bitcast<f32>(pc.origin.z), pc.origin.z != 0);
            let px = focal / max(0.0001, (life.viewProj * vec4(meadowRoot, 1.0)).w);
            let mid = smoothstep(e.sunCast.x, e.sunCast.y, px);
            let near = smoothstep(e.sunCast.z, e.sunCast.w, px);
            let farHi = e.sway.w;
            let far = select(1.0, smoothstep(farHi * 0.65, farHi, px), farHi > 0.0);
            let baseWeight = select(select(1.0 - mid, mid - near, e.pos.w < 0.5), near, e.pos.w < 0.25);
            let weight = select(baseWeight * far, 1.0 - far, e.pos.w >= 1.0);
            // Scale contiguous columns from the support. Only in their final
            // fraction of height do their caps contract, about a common tuft centre.
            let cap = smoothstep(0.0, 0.30, weight);
            var footprint = q.xz;
            if (e.pos.w == 0.5) {
                // Foreshortening makes a half-cell cap narrower than a pixel
                // before its world voxel reaches two pixels. Widen it gradually
                // inside its own support while it is still resolvable.
                let corner = (q.xz - (cell.xz - 0.25)) * 2.0;
                footprint = mix(source + corner, footprint, smoothstep(1.5, 4.5, px));
            }
            let xz = mix(foot, footprint, cap);
            // GRASS-6: the lean is a vector; each axis bends as the gust did along x.
            var wind = vec2(0.0);
            if (!still) { wind = rcMeadowWind(foot); }
            let tier = f32(tag & 15u);
            let hDraw = h * select(1.0, select(0.75, 0.5, still), e.pos.w >= 1.0);
            let bend = weight * vec2(fineMeadowBend(tier, hDraw, e.pos.w, wind.x), fineMeadowBend(tier, hDraw, e.pos.w, wind.y));
            q = vec3(xz.x + bend.x, meadowRoot.y + weight*hDraw, xz.y + bend.y);
            gain = (1.0 + 0.10*length(wind)) * select(1.0, 0.79 + 0.21*max(fc.n.y, 0.0), e.pos.w >= 0.25);
            sheen = rcMeadowSheen(wind);
        } else {
            let wind = rcMeadowWind(q.xz);
            sheen = rcMeadowSheen(wind);
            let centre = fc.mid - fc.n*(0.5*e.pos.w);
            q.x = mix(centre.x, q.x, e.sway.x) + e.sway.x*0.18*h*h*wind.x;
            q.z = mix(centre.z, q.z, e.sway.x) + e.sway.x*0.18*h*h*wind.y;
            q.y -= (1.0-e.sway.x)*h;
            gain += 0.19*length(wind);
        }
    }
    let w = fc.w;
    let ab = fc.ab;
    var out: FineV;
    out.position = lifeCamClip(q);
    // A sliver covering one MSAA sample can miss the pixel centre. At
    // that centre vWorld extrapolates, even in front of a distant bank.
    // For layered cover test the actual bent triangle at a covered point.
    // Use the same depth on the resident and ordinary entry paths.
    let z = select(out.position.z * life.ndc.w, out.position.w, life.ndc.x > 0.5);
    out.vCoverDepth = select(-1.0, z, e.sway.z < -1.5);
    out.vWorld = q;
    out.vFace = vec2(ab.x, 1.0 - ab.y);
    // SENSOR: z carries bit 3 for an animal's entry (`face.w`), whose hidden fragments the
    // sensor view keeps.
    out.vInfo = vec4(e.k.z + i32(w.y & 4095u), i32((w.y >> 18u) & 255u), fc.face | select(0, 8, e.face.w == 1u), pc.k.y + e.k.y + 1);
    out.vN = fc.n;
    if (e.sway.z < -0.5 && !(e.sway.z < -1.5 && e.sway.y > 0.5)) {
        // A meadow face is lit as the ground it grows from; x carries its sheen.
        out.vN = vec3(sheen, gain, 0.0);
        out.vInfo.y = select(-1, -2, e.sway.z < -1.5);
    }
    out.vLevel = e.k.w;
    out.vMeadowRoot = meadowRoot;
    return out;
}

// --- FINE-PLANTS-3: a grown plant in the plant pass's visibility layer -----------------------
//
// A grown plant is world geometry like a coarse plant: its faces go into the plant pass's own
// sample layer and depth (`rcore_plant_id.wgsl`, FEED_LIFE's layout), and the plant shade lights
// them (`rcore_plant_fine.wgsl`). A sample names its entry and its face of the entry's level:
// texel bits 0-2 are 6 + the face's lowest bit (a coarse cell's face is 0-5), bits 3-10 its next
// eight; the cell index plus one holds the face's bits 9-18 and the entry's 14 above them (its top
// three ride in the depth word's lowest bits, as a coarse cell's index does). FINE-PLANTS-4: the
// depth word's next four bits are the sample's place on the face's 4 x 4 crease grid. While a plant hands
// over from its coarse cells or changes level, each entry covers its share of a 4 x 4 dither on
// the layer's samples (`vSpan`), and the coarse cells the rest (`rcore_plant.wgsl`'s
// `plantHandedOver`): one layer, every sample one plant's.

// **QUAD-MERGE**: an entry whose `face.y` is 1 draws its level's quads (`fine::Level::merge_quads`):
// coplanar faces of one direction that touch, within one world voxel, whose voxels stay whole in
// every state, a side face's along one row of one height. A quad word (`fine::pack_quad`, two to
// a face slot) names its first face in the level and its span; each sample names the face it lies
// on (its place along U and V on the quad, its quad's faces kept in rows), so the shade lights
// the same face as when each face is drawn alone.

const FINE_QUAD_FIRST_BITS = 22u;

struct FinePlantV {
    @builtin(position) position: vec4<f32>,
    @location(0) vWorld: vec3<f32>,
    // Across the quad 0..its span, and down it from its top edge (`FineV::vFace` a voxel).
    @location(1) @interpolate(perspective, centroid) vFace: vec2<f32>,
    // The entry and the quad's first face of its level, then the draw's dither interval [from, to).
    @location(2) @interpolate(flat) vPick: vec2<u32>,
    @location(3) @interpolate(flat) vSpan: vec2<f32>,
    // QUAD-MERGE: its span, faces along U and V (1, 1: a face alone).
    @location(4) @interpolate(flat) vQuad: vec2<u32>,
}

@vertex
fn rcFinePlantVert(@builtin(instance_index) instanceIndex: u32, @builtin(vertex_index) vertexIndex: u32) -> FinePlantV {
    return finePlantV(instanceIndex, vertexIndex);
}

// TRI-WHY: the grown plant's vertex as a function (`rcFinePlantCensusVert` shares it).
fn finePlantV(instanceIndex: u32, vertexIndex: u32) -> FinePlantV {
    let copyRef = fineCameraRef(instanceIndex);
    let e = fineEntries[copyRef.x];
    let per = select(6u, 4u, pc.k.w == 1);
    let at = u32(pc.k.x) + vertexIndex / per;
    var w: vec2<u32>;
    var first: u32;
    var span = vec2(1u);
    if (e.face.y != 0u) {
        // `at` counts quad words.
        let pair = fineFaces[at >> 1u];
        let q = select(pair.x, pair.y, (at & 1u) == 1u);
        first = q & ((1u << FINE_QUAD_FIRST_BITS) - 1u);
        span = vec2(((q >> FINE_QUAD_FIRST_BITS) & 31u) + 1u, (q >> (FINE_QUAD_FIRST_BITS + 5u)) + 1u);
        w = fineFaces[e.face.x + first];
    } else {
        first = at - e.face.x;
        w = fineFaces[at];
    }
    let fc = fineCornerOf(e, w, vertexIndex / per, vertexIndex, vec2<f32>(span), true);
    // One exit (the RTX 3070's rule 1): a face not drawn falls outside the clip volume.
    var out: FinePlantV;
    out.position = vec4(2.0, -2.0, 2.0, 1.0);
    if (!(fc.cull || !lifeFacing(fc.n, fc.mid) || fineInSolid(fc.cell))) {
        out.position = lifeCamClip(fc.q);
        out.vWorld = fc.q;
        out.vFace = vec2(fc.ab.x * f32(span.x), (1.0 - fc.ab.y) * f32(span.y));
        out.vPick = vec2(copyRef.x, first);
        out.vSpan = bitcast<vec2<f32>>(copyRef.zw);
        out.vQuad = span;
    }
    return out;
}

fn finePlantSample(entry: u32, face: u32, depth: f32, crease: u32) -> vec2<u32> {
    let texel = (6u + (face & 1u)) | (((face >> 1u) & 255u) << 3u);
    let cell1 = ((face >> 9u) & 1023u) | (entry << 10u);
    let d = bitcast<u32>(depth);
    return vec2((cell1 << 11u) | texel, (d & ~127u) | ((crease & 15u) << 3u) | ((cell1 >> 21u) & 7u));
}

@fragment
fn rcFinePlantVis(f: FinePlantV) -> @location(0) vec2<u32> {
    if (f.vSpan.x > 0.0 || f.vSpan.y < 1.0) {
        let p = vec2<u32>(f.position.xy) & vec2(3u);
        let t = (f32(FINE_BAYER[p.y * 4u + p.x]) + 0.5) / 16.0;
        if (t < f.vSpan.x || t >= f.vSpan.y) { discard; }
    }
    // QUAD-MERGE: the face of its quad the sample lies on (column `i` along U, row `r` down from
    // the top edge), and FINE-PLANTS-4 its place on that face's 4 x 4 crease grid (as
    // `rcFineFrag` draws it), in the depth word's next four bits (an error under 2^-16 of the
    // depth). A face alone (span 1, 1) is column and row 0.
    let i = u32(clamp(i32(floor(f.vFace.x)), 0, i32(f.vQuad.x) - 1));
    let r = u32(clamp(i32(floor(f.vFace.y)), 0, i32(f.vQuad.y) - 1));
    let du = u32(clamp(i32(floor((f.vFace.x - f32(i)) * f32(FV_CREASE))), 0, FV_CREASE - 1));
    let dv = u32(clamp(i32(floor((f.vFace.y - f32(r)) * f32(FV_CREASE))), 0, FV_CREASE - 1));
    let face = f.vPick.y + (f.vQuad.y - 1u - r) * f.vQuad.x + i;
    return finePlantSample(f.vPick.x, face, lifeDepth(f.vWorld), du | (dv << 2u));
}

// --- MODELS-SHADOW: the fine sun map (`render_core/fine_sun.rs`) ------------------------------
//
// Each entry the map draws, its faces turned toward the sun, laid along the sun onto the y = 0
// plane (the walk's figure sun map's frame), its depth its height: the map keeps the highest.
// While a model fades its entries cover complementary shares of a 4 x 4 dither, so the shadow
// thins and thickens with the picture instead of switching.

struct FineSunV {
    @builtin(position) position: vec4<f32>,
    @location(0) @interpolate(flat) span: vec2<f32>,
}

@vertex
fn rcFineSunVert(@builtin(instance_index) instanceIndex: u32, @builtin(vertex_index) vertexIndex: u32) -> FineSunV {
    let e = fineEntries[instanceIndex];
    let fc = fineCorner(e, vertexIndex, (e.grown[0].x & 1u) != 0u);
    var out: FineSunV;
    out.span = e.sunCast.zw;
    if (fc.cull || dot(fc.n, vec3(fineSunU.k.x, 1.0, fineSunU.k.y)) <= 0.0) {
        out.position = vec4(2.0, -2.0, 2.0, 1.0);
        return out;
    }
    let q = fc.q + vec3(e.sunCast.x, 0.0, e.sunCast.y);
    let fx = q.x - q.y * fineSunU.k.x - fineSunU.win.x;
    let fz = q.z - q.y * fineSunU.k.y - fineSunU.win.y;
    out.position = vec4(fx * fineSunU.win.z - 1.0, 1.0 - fz * fineSunU.win.w, clamp(q.y * fineSunU.k.z, 0.0, 1.0), 1.0);
    return out;
}

const FINE_BAYER = array(0u, 8u, 2u, 10u, 12u, 4u, 14u, 6u, 3u, 11u, 1u, 9u, 15u, 7u, 13u, 5u);

@fragment
fn rcFineSunFrag(f: FineSunV) {
    if (f.span.x > 0.0 || f.span.y < 1.0) {
        let p = vec2<u32>(f.position.xy) & vec2(3u);
        let t = (f32(FINE_BAYER[p.y * 4u + p.x]) + 0.5) / 16.0;
        if (t < f.span.x || t >= f.span.y) { discard; }
    }
}

// How far out along its normal (world voxels) a fine face asks the world's light: past the
// world-voxel cells its own model still holds in the volume (a plant's) and its figure's
// sun-map footprint (an animal's), so a fine face is not shaded by its own coarse self.
const FINE_LIFT = 1.0;

fn fineDirect(p: vec3<f32>, n: vec3<f32>, c: vec3<i32>, ndl: f32) -> f32 {
    var sun = 0.0;
    if (ndl > 0.0 && u.sunK.y > 0.0) {
        // MODELS-SHADOW: the fine models' map asked just off the face (its own model shades it
        // there), the terrain a world voxel out.
        RC_FINE_SHIFT = n * (select(rxF(21), 0.0, rcExtra[24] != 0u) - FINE_LIFT);
        sun = rcSun(p + n * FINE_LIFT, c);
        RC_FINE_SHIFT = vec3(0.0);
    }
    return sun;
}

// Layered grass asks for the same sunlight on every face rooted here. The
// traced pass writes (root height, full sun fraction) once per painted column.
@group(3) @binding(17) var<storage, read> fineRoots: array<vec2f>;
@group(3) @binding(18) var<storage, read_write> fineRootOut: array<vec2f>;
const FINE_GRASS_OFFSET = vec3(0.0, 0.45, 0.0);

@compute @workgroup_size(64)
fn rcFineRootSun(@builtin(global_invocation_id) id: vec3u) {
    let col = id.x;
    if (col >= arrayLength(&fineRootOut)) { return; }
    rcSetup();
    var answer = vec2(0.0, -1.0);
    let base = rcExtra[26];
    if (base != 0u && rcExtra[24] == 0u && SHADOWS && u.sunK.y > 0.0) {
        let first = base + rcExtra[base + col];
        let end = base + rcExtra[base + col + 1u];
        // Paint is sorted from the bottom up. Prefer the highest flat
        // support. Quarter paint (high bit) is moss.
        for (var i = end; i > first; i -= 2u) {
            let height = rcExtra[i - 2u];
            if ((height >> 31u) != 0u) { continue; }
            let root = vec3(f32(col % u32(W)) + 0.5, f32(height + 1u), f32(col / u32(W)) + 0.5);
            let clip = lifeCamClip(root);
            if (all(abs(clip.xy) <= vec2(clip.w))) {
                let p = root + FINE_GRASS_OFFSET;
                let n = vec3(0.0, 1.0, 0.0);
                let c = vec3<i32>(floor(p + n * FINE_LIFT));
                answer = vec2(root.y, fineDirect(p, n, c, u.sunK.y));
            }
            break;
        }
    }
    // Overwrite misses too, including newly bare and offscreen columns.
    fineRootOut[col] = answer;
}

// `rcFigLit`: the light a face with normal n gets at world point p, asked `FINE_LIFT` out.
fn fineLit(base: vec3<f32>, p: vec3<f32>, n: vec3<f32>, ao: f32, given: f32) -> vec3<f32> {
    let c = vec3<i32>(floor(p + n * FINE_LIFT));
    let ndl = max(dot(n, u.sunK.xyz), 0.0);
    var sun = given;
    if (sun < 0.0) { sun = fineDirect(p, n, c, ndl); }
    let a = rcSky(c) * ao * canopyAt(c.x, c.z, i32(floor(p.y - n.y * 0.01)));
    return litBy(base, a, sun, ndl, glowAt(p + n * 0.5));
}

@fragment
fn rcFineFrag(f: FineV) -> FigOut {
    return rcFineShade(f);
}

fn rcFineShade(f: FineV) -> FigOut {
    fineVisibility(f);
    return fineSurface(f, -1.0);
}

@fragment
fn rcFineRootFrag(f: FineV) -> FigOut {
    fineVisibility(f);
    var given = -1.0;
    // Only the exact, unwrapped root. Even whole-lap shifts can change
    // the fine shadow map's fractional texel coordinates.
    let r = f.vMeadowRoot;
    if (f.vInfo.y == -2 && arrayLength(&fineRoots) > 1u &&
        all(r.xz >= vec2(0.0)) && all(r.xz < vec2(f32(W), f32(D))) && all(fract(r.xz) == vec2(0.5))) {
        let answer = fineRoots[u32(r.z) * u32(W) + u32(r.x)];
        if (r.y == answer.x) { given = answer.y; }
    }
    return fineSurface(f, given);
}

fn fineVisibility(f: FineV) {
    rcSetup();
    let px = vec2<i32>(f.position.xy) + pc.origin.xy;
    let occluder = textureLoad(fineOccluder, px, 0).rg;
    let depth = select(lifeDepth(f.vWorld), f.vCoverDepth, f.vCoverDepth >= 0.0);
    let hidden = lifeFigureHidden(occluder, px, depth);
    // SENSOR: an animal's fragment is kept for the sensor view, hidden or not.
    if ((f.vInfo.z & 8) != 0 && lifeSensorOn()) {
        lifeSensorRecord(px, depth, u32(f.vInfo.w), finePal[f.vInfo.x].base.rgb, f.vN, hidden);
    }
    if (hidden) { discard; }
}

fn fineSurface(f: FineV, given: f32) -> FigOut {
    var colour: vec3<f32>;
    var emit = vec4(0.0);
    if (f.vLevel > 0) {
        let colours = array(vec3(0.95, 0.12, 0.15), vec3(0.1, 0.8, 0.2), vec3(0.12, 0.35, 1.0),
            vec3(1.0, 0.75, 0.05), vec3(0.85, 0.1, 0.9), vec3(0.1, 0.9, 0.9), vec3(1.0, 0.4, 0.1), vec3(0.8));
        colour = colours[min(f.vLevel - 1, 7)];
    } else {
        let pe = finePal[f.vInfo.x];
        RC_DEPTH = lifeDepth(f.vWorld);
        let hz = rcHaze(f.vWorld.z);
        // GLOW-EDGE: an emitting face is its lit face plus its glow (`rcGlyphFace`).
        let glows = pe.base.w > 0.5 && any(pe.emit.rgb > vec3(0.0));
        if (glows) { emit = vec4(rcEmitted(hazed(pe.emit.rgb, hz), hz), 1.0); }
        {
            let n = select(normalize(f.vN), vec3(0.0, 1.0, 0.0), f.vInfo.y < 0);
            let du = clamp(i32(floor(f.vFace.x * f32(FV_CREASE))), 0, FV_CREASE - 1);
            let dv = clamp(i32(floor(f.vFace.y * f32(FV_CREASE))), 0, FV_CREASE - 1);
            var ao = 1.0;
            var base = pe.base.rgb;
            if (f.vInfo.y < 0) { base = rcMeadowSheenColour(base * f.vN.y, f.vN.x); }
            else { ao = modelCrease(u32(f.vInfo.y), du, dv, vec2(FV_CREASE, FV_CREASE)); }
            // Moving tips keep the light of their support instead of crossing a discrete
            // sky, canopy or shadow lookup boundary on the way through a wind crest.
            let lightingPoint = select(f.vWorld, f.vMeadowRoot + FINE_GRASS_OFFSET, f.vInfo.y == -2);
            colour = hazed(fineLit(base, lightingPoint, n, ao, given) + select(vec3(0.0), pe.emit.rgb, glows), hz);
        }
    }
    return lifeFigSample(u32(f.vInfo.w), colour, emit);
}

// --- TRI-WHY: the counted frame's census of what each entry shows (`render_core/fine/census.rs`)
//
// After the picture, each entry drawn again into an id target over its layer's finished depth
// (depth test less-or-equal, no depth write): a sample keeps the id of the entry whose own
// fragment made that depth, so an entry with no sample put nothing in the layer. Only a counted
// frame draws these.

struct FineCensusV {
    @builtin(position) position: vec4<f32>,
    @location(0) vWorld: vec3<f32>,
    @location(1) @interpolate(perspective, centroid) vCoverDepth: f32,
    @location(2) @interpolate(flat) vEntry: u32,
}

@vertex
fn rcFineCensusVert(@builtin(instance_index) instanceIndex: u32, @builtin(vertex_index) vertexIndex: u32) -> FineCensusV {
    let v = fineCameraV(instanceIndex, vertexIndex);
    return FineCensusV(v.position, v.vWorld, v.vCoverDepth, instanceIndex);
}

// `lifeFigureHidden` without its vine walk and its counters: behind the occluder's limit.
fn fineCensusBehind(occluder: vec2<f32>, z: f32) -> bool {
    var limit = select(occluder.x, occluder.y, occluder.y > 0.0);
    if (RC_FIGURE_WALK && occluder.y < 0.0) { limit = min(limit, -occluder.y); }
    return z > limit + life.k.y;
}

// CULL-SIZE: with the sample's view depth too (bits of an f32), from which the census's cull
// tests make the finished depth with layer A in it.
struct FineCensusOut {
    @location(0) entry: u32,
    @location(1) depth: u32,
}

@fragment
fn rcFineCensusFrag(f: FineCensusV) -> FineCensusOut {
    let px = vec2<i32>(f.position.xy) + pc.origin.xy;
    let depth = select(lifeDepth(f.vWorld), f.vCoverDepth, f.vCoverDepth >= 0.0);
    if (fineCensusBehind(textureLoad(fineOccluder, px, 0).rg, depth)) { discard; }
    return FineCensusOut(f.vEntry + 1u, bitcast<u32>(depth));
}

struct FinePlantCensusV {
    @builtin(position) position: vec4<f32>,
    @location(0) vWorld: vec3<f32>,
    @location(1) @interpolate(flat) vSpan: vec2<f32>,
    @location(2) @interpolate(flat) vEntry: u32,
}

@vertex
fn rcFinePlantCensusVert(@builtin(instance_index) instanceIndex: u32, @builtin(vertex_index) vertexIndex: u32) -> FinePlantCensusV {
    let v = finePlantV(instanceIndex, vertexIndex);
    return FinePlantCensusV(v.position, v.vWorld, v.vSpan, instanceIndex);
}

// The plant layer's sample (its dither share as `rcFinePlantVis`), tested against the core's
// surface (`pc.origin.x`: the plant layer's samples a picture pixel along each axis).
@fragment
fn rcFinePlantCensusFrag(f: FinePlantCensusV) -> @location(0) u32 {
    if (f.vSpan.x > 0.0 || f.vSpan.y < 1.0) {
        let p = vec2<u32>(f.position.xy) & vec2(3u);
        let t = (f32(FINE_BAYER[p.y * 4u + p.x]) + 0.5) / 16.0;
        if (t < f.vSpan.x || t >= f.vSpan.y) { discard; }
    }
    let px = vec2<i32>(f.position.xy) / max(pc.origin.x, 1);
    if (fineCensusBehind(textureLoad(fineOccluder, px, 0).rg, lifeDepth(f.vWorld))) { discard; }
    return f.vEntry + 1u;
}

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

// A face corner of an entry: where it lies in the world (`q`), its face's middle and
// normal, and its face word.
struct FineCorner {
    q: vec3<f32>,
    mid: vec3<f32>,
    n: vec3<f32>,
    ab: vec2<f32>,
    face: i32,
    w: vec2<u32>,
}

fn fineCorner(instanceIndex: u32, vertexIndex: u32) -> FineCorner {
    let e = fineEntries[instanceIndex];
    let per = select(6u, 4u, pc.k.w == 1);
    let faceIndex = vertexIndex / per;
    let w = fineFaces[u32(pc.k.x) + faceIndex];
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
    let skinned = pc.k.z >= 0 && e.k.x >= 0;
    let row = select(-1, 3 * (e.k.x + bone), e.k.x >= 0 && !skinned);
    var n = FV_N[face];
    let base = e.origin.xyz;
    var ab = FV_CORNER[vertexIndex % 6u];
    if (pc.k.w == 1) { ab = FV_QUAD[vertexIndex % 4u]; }
    var midLocal = base + (c + FV_O[face] + 0.5 * (FV_U[face] + FV_V[face])) * size;
    var cornerLocal = base + (c + FV_O[face] + ab.x * FV_U[face] + ab.y * FV_V[face]) * size;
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
    return out;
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
    let e = fineEntries[instanceIndex];
    let fc = fineCorner(instanceIndex, vertexIndex);
    if (!lifeFacing(fc.n, fc.mid)) { return fineCull(); }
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
            let px = e.sway.x / max(0.0001, (life.viewProj * vec4(meadowRoot, 1.0)).w);
            let mid = smoothstep(e.sunCast.x, e.sunCast.y, px);
            let near = smoothstep(e.sunCast.z, e.sunCast.w, px);
            let weight = select(select(1.0-mid, mid-near, e.pos.w < 0.5), near, e.pos.w < 0.25);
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
            let bend = weight * vec2(fineMeadowBend(tier, h, e.pos.w, wind.x), fineMeadowBend(tier, h, e.pos.w, wind.y));
            q = vec3(xz.x + bend.x, meadowRoot.y + weight*h, xz.y + bend.y);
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
    out.position = life.viewProj * vec4(q, 1.0);
    out.vWorld = q;
    out.vFace = vec2(ab.x, 1.0 - ab.y);
    out.vInfo = vec4(e.k.z + i32(w.y & 4095u), i32((w.y >> 18u) & 255u), fc.face, pc.k.y + e.k.y + 1);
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
    let fc = fineCorner(instanceIndex, vertexIndex);
    var out: FineSunV;
    out.span = e.sunCast.zw;
    if (dot(fc.n, vec3(fineSunU.k.x, 1.0, fineSunU.k.y)) <= 0.0) {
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

// `rcFigLit`: the light a face with normal n gets at world point p, asked `FINE_LIFT` out.
fn fineLit(base: vec3<f32>, p: vec3<f32>, n: vec3<f32>, ao: f32) -> vec3<f32> {
    let c = vec3<i32>(floor(p + n * FINE_LIFT));
    let ndl = max(dot(n, u.sunK.xyz), 0.0);
    var sun = 0.0;
    if (ndl > 0.0 && u.sunK.y > 0.0) {
        // MODELS-SHADOW: the fine models' map asked just off the face (its own model shades it
        // there), the terrain a world voxel out.
        RC_FINE_SHIFT = n * (select(rxF(21), 0.0, rcExtra[24] != 0u) - FINE_LIFT);
        sun = rcSun(p + n * FINE_LIFT, c);
        RC_FINE_SHIFT = vec3(0.0);
    }
    let a = rcSky(c) * ao * canopyAt(c.x, c.z, i32(floor(p.y - n.y * 0.01)));
    return litBy(base, a, sun, ndl, glowAt(p + n * 0.5));
}

struct FineOut {
    @location(0) colour: vec4<f32>,
    @location(1) fig: u32,
    @location(2) emit: vec4<f32>,
}

@fragment
fn rcFineFrag(f: FineV) -> FineOut {
    rcSetup();
    let px = vec2<i32>(f.position.xy) + pc.origin.xy;
    if (lifeFigureHidden(textureLoad(fineOccluder, px, 0).rg, px, lifeDepth(f.vWorld))) { discard; }
    let pe = finePal[f.vInfo.x];
    if (f.vLevel > 0) {
        let colours = array(vec3(0.95, 0.12, 0.15), vec3(0.1, 0.8, 0.2), vec3(0.12, 0.35, 1.0),
            vec3(1.0, 0.75, 0.05), vec3(0.85, 0.1, 0.9), vec3(0.1, 0.9, 0.9), vec3(1.0, 0.4, 0.1), vec3(0.8));
        var debug: FineOut;
        debug.fig = u32(f.vInfo.w);
        debug.colour = vec4(colours[min(f.vLevel - 1, 7)], 1.0);
        debug.emit = vec4(0.0);
        return debug;
    }
    let n = select(normalize(f.vN), vec3(0.0, 1.0, 0.0), f.vInfo.y < 0);
    let du = clamp(i32(floor(f.vFace.x * f32(FV_CREASE))), 0, FV_CREASE - 1);
    let dv = clamp(i32(floor(f.vFace.y * f32(FV_CREASE))), 0, FV_CREASE - 1);
    var ao = 1.0;
    var base = pe.base.rgb;
    if (f.vInfo.y < 0) { base = rcMeadowSheenColour(base * f.vN.y, f.vN.x); }
    else { ao = modelCrease(u32(f.vInfo.y), du, dv, vec2(FV_CREASE, FV_CREASE)); }
    RC_DEPTH = lifeDepth(f.vWorld);
    let hz = rcHaze(f.vWorld.z);
    var out: FineOut;
    out.fig = u32(f.vInfo.w);
    out.emit = vec4(0.0);
    if (pe.base.w > 0.5 && any(pe.emit.rgb > vec3(0.0))) {
        let drawn = hazed(pe.emit.rgb, hz);
        out.colour = vec4(drawn, 1.0);
        out.emit = vec4(rcEmitted(drawn, hz), 1.0);
        return out;
    }
    // Moving tips keep the light of their support instead of crossing a discrete
    // sky, canopy or shadow lookup boundary on the way through a wind crest.
    let lightingPoint = select(f.vWorld, f.vMeadowRoot + vec3(0.0, 0.45, 0.0), f.vInfo.y == -2);
    out.colour = vec4(hazed(fineLit(base, lightingPoint, n, ao), hz), 1.0);
    return out;
}

// RENDER-CORE (colony game, Wrysk 2026-10-19, roadmap §8 Q9): the world from a free camera.
// One 3D DDA ray a pixel through the voxel volume the slab walk reads (`world.wgsl`), with
// empty space skipped over a two-level brick hierarchy (`rcore_bricks.wgsl`: 4^3 and 16^3
// cells), and the face it meets shaded by today's colour and edge rules (`voxel.wgsl`'s
// `blockFront*` / `blockTop*`) on every face. Smooth and antialiased: the primary pass is
// one ray at each pixel's centre; the flag pass (`rcore_post.wgsl`) lists the pixels whose
// 3x3 neighbourhood differs (silhouettes, face and voxel boundaries, the edge bands, shadow
// edges), and the refine pass traces their other eight samples of a 3x3 grid, so a listed
// pixel is exactly the study's 3x3 supersample and the rest are its centre ray.
//
// Every face is shaded per **face texel** (S x S a face, one texel = 1/S voxel), as today:
// the texture, the grain, the AO crease, the sun march and the glow are taken at the texel's
// centre, so a texel is flat and the bands are one texel wide.
//
// Outputs for the passes that attach next (sky, water, fog, glow/bloom, weather, plants,
// animals), one texel a pixel, from the centre ray:
//   colour  rgba16float  linear light, hazed; a: the share of the pixel's samples that met
//                        something (0 sky), so the sky pass (`rcore_sky.wgsl`) can put the
//                        whole sky in for the placeholder one (the refined copy is the final
//                        colour)
//   depth   r32float     view depth along `cam.fwd` from the eye (perspective) or the ray
//                        plane (parallel), voxels; SKY_DEPTH where the ray met nothing
//   surface rgba32uint   x: the cell, x | y << 12 | z << 21 (x on the ring's first lap)
//                        y: face k (0 -z front, 1 +y top, 2 +z back, 3 -x, 4 +x, 5 -y
//                        bottom, 7 sky) | du << 3 | dv << 7 | kind << 11 (0 sky, 1
//                        terrain, 2 stamped plant or animal cell, or a plant pass cell at
//                        its resting place, 3 an animal: x is then its index in the frame's
//                        `FigureFrame::figures`) | material << 13 | bands << 15 (1 rim, 2
//                        side bevel, 4 riser, 8 contour, 16 drop)
//                        z: the depth's bits; w: the light an emitter texel sends the bloom
//                        (RC-SKY: the walk's emission attachment, its colour less the haze in
//                        front, sRGB-encoded, pack4x8unorm, in the low three bytes), else 0;
//                        its high byte 255 where the walk passed bricks holding water and the
//                        water is drawn, and (the water layer's, on either primary) where the
//                        pixel met water, whose emitter light is then the light through it
// The water layer (WATER-RASTER, `rcore_water_pass.wgsl`) then puts today's water over the
// final colour from the water's rastered surfaces, after the life passes, and writes where
// the ray met water (r32float, view depth to the water's surface: today's walk's depth there;
// SKY_DEPTH for none).
// The plant and animal passes (`rcore_plant.wgsl`, `rcore_figure.wgsl`, RC-LIFE) draw over
// the colour after the refine pass, before the sky, premultiplied (so its alpha stays the
// share that met something), and write their pixels' surface (their view depth and glow);
// the depth output stays the volume's.
//   motion  rg32float    where the surface was last frame minus where it is now, pixels
//                        (`cam.prevVP`); the history hook for a temporal pass
// The normal is the face's: k names it.

// #import voxel.wgsl

const PLANT_PASS = false;
const SKY_DEPTH = 1e30;

struct CoreCam {
    origin: vec4<f32>,   // the ray origin at pixel (0, 0), voxels; w: picture width, px
    originX: vec4<f32>,  // its step a pixel right; w: picture height, px
    originY: vec4<f32>,  // a pixel down; w: the longest ray, voxels
    dir: vec4<f32>,      // the direction at pixel (0, 0), unnormalised; w: the visible top
    dirX: vec4<f32>,     // w: samples per pixel axis in the primary pass (1: one ray)
    dirY: vec4<f32>,     // w: settled plan mode, terrain needs visibility only
    fwd: vec4<f32>,      // the view axis (unit)
    prevVP: mat4x4<f32>, // last frame's view-projection, in this frame's coordinates
    opts: vec4<u32>,     // edge rules (0 off, 1 fixed, 2 facing); stamped cells (bit 0), the
                         // plant pass draws the dry plant cells (bit 1); haze; skip off
    haze: vec4<f32>,     // RC-SKY: x the view depth the haze by distance starts at, y the rule
                         // (0 today's by world z, 1 by view distance); torus x/z are ground thresholds, y the fade exponent,
                         // w the ray cutoff (0 keeps unculled work for timing)
    opts2: vec4<u32>,    // RC-WATER: water on; its surface smooth (1) or by texel (0); RC-STREAM: falling water look (0 flat, 1 A, 2 B, 3 C); -
}

@group(1) @binding(0) var<uniform> cam: CoreCam;
@group(1) @binding(1) var brick1: texture_3d<u32>;   // 4^3 cells a texel
@group(1) @binding(2) var brick2: texture_3d<u32>;   // 16^3
// SKY-CUT: the slicer's sky fan per cell (`rcore_skycut.wgsl`, `render_core/skycut.rs`).
// A storage buffer, not an image: the passes are at the device's 21 sampled images a stage.
@group(1) @binding(9) var<storage, read> skyCut: array<f32>;
// MODELS-SHADOW (`render_core/fine_sun.rs`): one buffer of words. A header: 0 the fine sun
// map on (bit 0); 1, 2 its texels across and down; 3 the word its heights start at (two
// unorm16 a word, a texel's height over `rcExtra[20]`); 4 the hidden cells; 5..7 and 8..10
// their box's low and high corners; 12.. (f32) the sun's x and z over its y, the window's
// first x and z on the y = 0 plane, its texels a voxel along x and z, the shadow's strength,
// the height a model must pass a point by, the heights' scale, the lift a fine face asks its
// own model's shade from. From word 64, the hidden cells (texture-order indices, ascending).
@group(1) @binding(10) var<storage, read> rcExtra: array<u32>;

@group(2) @binding(0) var outColour: texture_storage_2d<rgba16float, write>;
@group(2) @binding(1) var outDepth: texture_storage_2d<r32float, write>;
@group(2) @binding(2) var outSurface: texture_storage_2d<rgba32uint, write>;
@group(2) @binding(3) var outMotion: texture_storage_2d<rg32float, write>;

struct RefineList {
    args: vec4<u32>,     // workgroups x, y, z; the count
    px: array<u32>,      // x | y << 16
}
@group(2) @binding(4) var<storage, read> refineList: RefineList;
@group(2) @binding(5) var refineOut: texture_storage_2d<rgba16float, write>;
@group(2) @binding(6) var centreColour: texture_2d<f32>;
@group(2) @binding(7) var centreSurface: texture_2d<u32>;

// What a brick holds (`rcore_bricks.wgsl`).
const BIT_SOLID = 1u;
const BIT_DRAWN = 2u;
const BIT_SUN = 4u;

const MAX_STEPS = 1024;

var<private> TOP: i32;
var<private> EDGE_MODE: u32;
var<private> STAMPED: bool;
var<private> PLANTS_PASSED: bool;
var<private> HAZE_ON: bool;
var<private> SKIP: bool;
// The view depth of the sample being shaded (the haze by distance), and the light it sends the
// bloom.
var<private> RC_DEPTH: f32;
var<private> RC_EMIT: vec3<f32>;
// LOD-EDGES: the sun the first `rcLit` reached (the shaded texel's own) where it was set
// below 0 before shading; the mesh primary's cap reads it (`mesh_shade.wgsl` `msSunBit`).
var<private> RC_SUN: f32;
// FAR-512: the sun queries this invocation's `rcLit`s made (the passes' work counters).
var<private> RC_SUNS: u32;
// FIX-R4: a sun already cast for point `RC_GIVEN_AT` leaving open cell `RC_GIVEN_CELL`
// (`rcGiveSun`): the next `rcLit` that asks that same ray takes it instead of casting it
// again, once. `RC_SUNS_TAKEN` counts the suns so taken (the passes' work counters).
var<private> RC_GIVEN: bool;
var<private> RC_GIVEN_SUN: f32;
var<private> RC_GIVEN_AT: vec3<f32>;
var<private> RC_GIVEN_CELL: vec3<i32>;
var<private> RC_SUNS_TAKEN: u32;

// FIX-R4: hand the next `rcLit` the sun `rcSun(p, cell)` gave (a caller that has cast it).
fn rcGiveSun(p: vec3<f32>, cell: vec3<i32>, sun: f32) {
    RC_GIVEN = true;
    RC_GIVEN_SUN = sun;
    RC_GIVEN_AT = p;
    RC_GIVEN_CELL = cell;
}
// WATER-FAR: cell steps `rcFirst` took (the water passes' counters read it for their mirrors).
var<private> RC_STEPS: u32;

fn rcSetup() {
    setWorld();
    TOP = clamp(i32(cam.dir.w), 1, H);
    EDGE_MODE = cam.opts.x;
    STAMPED = (cam.opts.y & 1u) != 0u;
    PLANTS_PASSED = (cam.opts.y & 2u) != 0u;
    HAZE_ON = cam.opts.z != 0u;
    SKIP = cam.opts.w == 0u;
    rcWaterSetup();
}

// --- the volume, cut at the slicer ---------------------------------------------------------

fn rcInZ(z: i32) -> bool { return !offZ(z); }

// WRAP-RENDER: on a torus the rastered layers (`mesh_raster.wgsl`, `mesh_water.wgsl`) name a
// sample's laps in x and z by their slot (`mesh_core::Laps::slot`): laps -32..32 in
// each, x fastest. The 12-bit slot splits across `v.w[8..15]` and `cell[28..31]` in `rgba16uint`.
fn rcLapsOf(slot: i32) -> vec2<i32> {
    return vec2(slot % 64 - 32, slot / 64 - 32);
}
fn rcShown(c: vec3<i32>) -> bool { return c.y >= 0 && c.y < TOP && rcInZ(c.z); }

// --- MODELS-SHADOW: hidden cells and the fine models' sun map (`rcExtra`) -----------------

fn rxF(i: u32) -> f32 { return bitcast<f32>(rcExtra[i]); }

// Whether cell `c` (any lap) is one a drawn building model stands in for: the walk and the
// sun march take it as open (the meshes leave it out, `mesher::Solid::set_hidden`).
fn rcHidden(c: vec3<i32>) -> bool {
    let n = rcExtra[4];
    if (n == 0u) { return false; }
    let x = wrapX(c.x);
    let z = wrapZ(c.z);
    let lo = vec3(bitcast<i32>(rcExtra[5]), bitcast<i32>(rcExtra[6]), bitcast<i32>(rcExtra[7]));
    let hi = vec3(bitcast<i32>(rcExtra[8]), bitcast<i32>(rcExtra[9]), bitcast<i32>(rcExtra[10]));
    if (x < lo.x || x > hi.x || c.y < lo.y || c.y > hi.y || z < lo.z || z > hi.z) { return false; }
    let key = u32((z * H + c.y) * W + x);
    // CORE-3070: no return from inside the loop (a found key breaks; the one return follows).
    var a = 0u;
    var b = n;
    var found = false;
    for (var i = 0; i < 16 && a < b; i++) {
        let m = (a + b) / 2u;
        let v = rcExtra[64u + m];
        if (v == key) { found = true; break; }
        if (v < key) { a = m + 1u; } else { b = m; }
    }
    return found;
}

// The shift (world voxels) a fine face asks its own model's shade from, past the point its
// terrain sun is asked at (`rcore_fine.wgsl` `fineLit`); zero elsewhere.
var<private> RC_FINE_SHIFT: vec3<f32>;

// A texel's height in the fine sun map, voxels.
fn rxHeight(t: vec2<i32>, mw: i32) -> f32 {
    let i = u32(t.y * mw + t.x);
    let w = rcExtra[rcExtra[3] + i / 2u];
    let v = select(w & 0xFFFFu, w >> 16u, (i & 1u) == 1u);
    return f32(v) / 65535.0 * rxF(20);
}

// How much of the sun the fine models leave world point `p`: 1 lit, 0 in a model's shadow
// (between, at a shadow's edge or while a model fades: the share of the four nearest map
// texels whose ray holds a voxel higher than `p`, weighted by nearness).
fn rcFineSun(p0: vec3<f32>) -> f32 {
    if ((rcExtra[0] & 1u) == 0u) { return 1.0; }
    let p = p0 + RC_FINE_SHIFT;
    let x0 = rxF(14);
    let z0 = rxF(15);
    var fx = p.x - p.y * rxF(12) - x0;
    fx -= f32(W) * floor(fx / f32(W));
    var fz = p.z - p.y * rxF(13) - z0;
    if (WRAP_Z) { fz -= f32(D) * floor(fz / f32(D)); }
    let mw = i32(rcExtra[1]);
    let mh = i32(rcExtra[2]);
    let t = vec2(fx * rxF(16), fz * rxF(17)) - 0.5;
    if (t.x < -1.0 || t.y < -1.0 || t.x >= f32(mw) || t.y >= f32(mh)) { return 1.0; }
    let i0 = vec2<i32>(floor(t));
    let f = t - floor(t);
    let top = p.y + rxF(19);
    var shade = 0.0;
    for (var k = 0; k < 4; k++) {
        let d = vec2(k & 1, k >> 1);
        let q = i0 + d;
        if (q.x < 0 || q.y < 0 || q.x >= mw || q.y >= mh) { continue; }
        let wt = select(1.0 - f.x, f.x, d.x == 1) * select(1.0 - f.y, f.y, d.y == 1);
        if (rxHeight(q, mw) > top) { shade += wt; }
    }
    return 1.0 - shade * rxF(18);
}

// --- SUN-MAP-READ: the world sun map (`render_core/sun_map.rs`), read before a sun ray -----
//
// Its header in `rcExtra` (`fine_sun.rs` `WORLD_HEADER`; the `sm*` accessors below are the
// one place that knows the layout): word 24 on; 25, 26 its texels across and down; 27 the
// word its depths start at (two 16-bit depths a word, the even texel low, rows of the
// width); 28..30 the unit vector toward the sun it was built for, 31..33 and 34..36 its axes
// across (U, V), 37..39 its origin (the lower corner on its sun-side plane), all f32; 40 its
// texels a voxel along U and V, 41 voxels a depth unit (f32; 65535 is no caster); 42 and 43
// the words the first bits of its codes (one a texel) and its valid bits (one a 32 x 32
// tile) start at, least bit first in row order; 44 the exclusive shown top it was built
// under; 45 the word the second bits of its codes start at (as the first). A texel's depth is
// where the line through its centre, walked from the sun-side plane by `rcSun`'s cell rules
// (`rcOpacity`), first enters a whole caster (through a face of it: the plane the line lands
// on). Its code (SUN-MAP-SHARE; `rcore_sunmap_build.wgsl`) says what is clear of every cell
// that stops any sun, over all the lines through the texel's own square (and within f32 of
// it): 0 all that is in front of that plane (everything, for a line that lands on nothing);
// 1 or 2 what is in front of it and level with or sunward of the cell the line landed from
// along the first or the second of the two other axes; 3 nothing is known clear.
const SM_AT = 24u;
const SM_MISS = 65535u;
const SM_TILE = 32u;
fn smOn() -> bool { return rcExtra[SM_AT] != 0u; }
fn smSize() -> vec2<u32> { return vec2(rcExtra[SM_AT + 1u], rcExtra[SM_AT + 2u]); }
fn smVec(i: u32) -> vec3<f32> { return vec3(rxF(SM_AT + i), rxF(SM_AT + i + 1u), rxF(SM_AT + i + 2u)); }
fn smSun() -> vec3<f32> { return smVec(4u); }
fn smU() -> vec3<f32> { return smVec(7u); }
fn smV() -> vec3<f32> { return smVec(10u); }
fn smOrigin() -> vec3<f32> { return smVec(13u); }
fn smPitch() -> f32 { return rxF(SM_AT + 16u); }
fn smUnit() -> f32 { return rxF(SM_AT + 17u); }
fn smTop() -> i32 { return i32(rcExtra[SM_AT + 20u]); }
fn smDepth(t: vec2<u32>, w: u32) -> u32 {
    let i = t.y * w + t.x;
    let word = rcExtra[rcExtra[SM_AT + 3u] + i / 2u];
    return select(word & 0xFFFFu, word >> 16u, (i & 1u) == 1u);
}
fn smCodeFirst(t: vec2<u32>, w: u32) -> u32 {
    let i = t.y * w + t.x;
    return (rcExtra[rcExtra[SM_AT + 18u] + i / 32u] >> (i % 32u)) & 1u;
}
fn smValid(t: vec2<u32>, w: u32) -> bool {
    let i = (t.y / SM_TILE) * (w / SM_TILE) + t.x / SM_TILE;
    return ((rcExtra[rcExtra[SM_AT + 19u] + i / 32u] >> (i % 32u)) & 1u) != 0u;
}
fn smCodeSecond(t: vec2<u32>, w: u32) -> u32 {
    let i = t.y * w + t.x;
    return (rcExtra[rcExtra[SM_AT + 21u] + i / 32u] >> (i % 32u)) & 1u;
}
fn smCode(t: vec2<u32>, w: u32) -> u32 { return smCodeFirst(t, w) | (smCodeSecond(t, w) << 1u); }
fn smOf(v: vec3<i32>, i: i32) -> i32 { return select(select(v.z, v.y, i == 1), v.x, i == 0); }
fn smOfF(v: vec3<f32>, i: i32) -> f32 { return select(select(v.z, v.y, i == 1), v.x, i == 0); }

// The sun asks this invocation put to the map, and those it answered (the passes' counters).
var<private> RC_SM_ASKS: u32;
var<private> RC_SM_MAPPED: u32;
// SUN-MAP-SHARE: why the map was unsure of this invocation's asks, by what the ray then
// found (the passes' counters, `SunMapReads`): 0..2 the ray lit (0 the point outside the
// window, not in its cell, its cell off the world, under another top, or the nearest
// texel's tile not valid; 1 the
// nearest texel not sure of its square; 2 the ray not in front of the plane that texel lands
// on), 3..6 the ray dark (3 the point outside, or a texel's tile not valid; 4 the caster
// the map sees past the ray's reach; 5 the cell the
// map points at not a whole caster; 6 no cell to read: the caster too near, the witness at
// a cell's edge, or no depth), 7 part light. `RC_SM_WHY` is the last ask's (the ray lit:
// bits 0..1; dark: bits 2..3).
var<private> RC_SM_WHY: u32;
var<private> RC_SM_WHYS: array<u32, 8>;
fn smWhy(fine: f32, got: f32) {
    var slot = 7u;
    if (got >= fine) { slot = RC_SM_WHY & 3u; } else if (got <= 0.0) { slot = 3u + (RC_SM_WHY >> 2u); }
    RC_SM_WHYS[slot] += 1u;
}
// The depths' rounding is half a unit; past it, this much (voxels) for f32 error.
const SM_TOL = 0.0078125;
// The dark answer's witness point lies this far (voxels) past the depth the map gives, and
const SM_BAND = 0.03125;
// at least this far inside its cell on every axis, and sunward of the asker.
const SM_IN = 0.001953125;

// The cell at the point `depth` along the asker's own ray (from `p`, `dp` deep), w 1 where a
// whole caster there is one the ray would meet: `depth` (a map depth) plus the rounding and a
// band puts the point inside the caster the map saw; it must be sunward of `p`, within the
// ray's reach (SUN_MARCH cell crossings, two voxels spare), and well inside its cell, so that
// the ray (the march's or the hardware's) cannot pass the cell by. (w -1: past the reach,
// for the counters.)
fn smWitness(p: vec3<f32>, sun: vec3<f32>, dp: f32, depth: f32, unit: f32) -> vec4<i32> {
    let tau = dp - depth - (0.5 * unit + SM_TOL + SM_BAND);
    let reach = f32(SUN_MARCH) / (abs(sun.x) + abs(sun.y) + abs(sun.z)) - 2.0;
    let at = p + tau * sun;
    let c = vec3<i32>(floor(at));
    let inside = min(at - vec3<f32>(c), vec3<f32>(c) + 1.0 - at);
    let ok = depth >= 0.0 && tau > SM_IN && tau < reach && min(inside.x, min(inside.y, inside.z)) >= SM_IN;
    return vec4(c, select(select(0, -1, depth >= 0.0 && tau >= reach), 1, ok));
}

// Whether the cell a ray leaves from stops it whole, as both suns read it first: a log, an
// interim animal, a whole trunk or crown cell. (Terrain is left to the ray: the hardware's
// does not read the cell it starts in.)
fn smOwnShade(cell: vec3<i32>) -> bool {
    var res = false;
    if (cell.y >= 0 && cell.y < TOP && !offZ(cell.z)) {
        let v = at(cell.x, cell.y, cell.z);
        let part = partOf(v);
        if (!solidV(v)) {
            if (rcOpaqueMark(v, part)) {
                res = true;
            } else if (rcCastingPlant(v, part, cell)) {
                res = rcPlantSize(cell) >= 1.0;
            }
        }
    }
    return res;
}

// What the map says of the sun at world point `p` in (or on a face of) open cell `cell`, the
// cell `rcSun`'s ray leaves from: 1 lit, 0 shadowed, -1 unsure. A sure answer is the ray's:
// - Lit, from the texel nearest `p` alone, by its code. Code 0: its line, and every line
//   through its square (`p`'s own among them), meets nothing that stops any sun in front of
//   the plane it lands on, and the ray is in front of that plane: from `cell` on, so that
//   every cell it walks is one of those, or from the next cell or the one after, the cells
//   before read here and open (a face just under a ledge's lit top). The plane is the
//   lattice plane the texel's depth lies on; where the depth lies on two (within its
//   rounding), the ray must be in front of both. Code 1 or 2 (SUN-MAP-SHARE): cells do stand
//   in front of that plane, but none level with or sunward of the cell the line landed from
//   along one other axis (the code says which), so a ray that is in front of the plane and
//   level with or sunward of that cell along that axis walks clear of them all: a ray only
//   goes sunward on every axis. That cell's place on the axis is read off the landing point,
//   so this needs the depth to lie on one lattice plane alone.
// - Shadowed: the cell the ray leaves from stops it whole (`smOwnShade`), or a cell on `p`'s
//   own ray, at a depth the map gives, is read and is a whole caster (`smWitness`): the map
//   says where to look, the world says what is there, so a texel's code is not asked. The
//   depths tried: the four texels round `p` blended (one face seen by all four), the nearest
//   alone, then each of the four half a texel deeper (four that see different casters).
// Four texels that agree are not enough (the answer this replaced): the lit points round a
// point are not convex, so four shadowed texels that see two casters can stand round a strip
// of light between the two shadows narrower than a texel, and four lit ones round the corner
// of a shadow. It is unsure where a texel's tile is not valid, where `p` is outside the
// window or not in `cell` (a figure asks from half a voxel out), where `cell` is off the
// world (under it, or past a strip's end: the ray stops there at once), where the map was built
// under another shown top, and for a shadow whose caster may lie past the ray's reach.
fn rcSunMap(p: vec3<f32>, cell: vec3<i32>) -> i32 {
    RC_SM_ASKS += 1u;
    let sun = smSun();
    let size = smSize();
    let k = smPitch();
    let rel = p - smOrigin();
    // Texel space: texel q's centre at q.
    let t = vec2(dot(rel, smU()), dot(rel, smV())) * k - 0.5;
    let i0 = floor(t);
    let inCell = all(abs(p - (vec3<f32>(cell) + 0.5)) <= vec3(0.5 + 1e-3));
    var res = -1;
    var whyLit = 0u;
    var whyDark = 0u;
    // SUN-MAP-FIX2: an ask from a cell off the world (under it, or past a strip's end) is the
    // ray's: its march stops at once there, which no texel speaks of.
    let onWorld = cell.y >= 0 && !offZ(cell.z);
    if (inCell && onWorld && smTop() == TOP && all(i0 >= vec2(0.0)) && all(i0 + 1.0 < vec2<f32>(size))) {
        let f = t - i0;
        let dp = -dot(rel, sun);
        let unit = smUnit();
        let q0 = vec2<u32>(i0);
        let qn = q0 + vec2<u32>(f >= vec2(0.5));
        let rawN = smDepth(qn, size.x);
        let code = smCode(qn, size.x);
        if (smValid(qn, size.x)) { whyLit = select(1u, 2u, code == 0u); }
        if (smValid(qn, size.x) && code != 3u) {
            if (rawN == SM_MISS) {
                res = 1;
            } else {
                // Where the nearest texel's line lands, and the lattice planes it lies on.
                let off = (vec2<f32>(qn) - t) / k;
                let h = p + off.x * smU() + off.y * smV() + (dp - f32(rawN) * unit) * sun;
                let m = round(h);
                let mi = vec3<i32>(m);
                let on = abs(h - m) <= (0.5 * unit + SM_TOL) * abs(sun) + 0.002;
                let up = sun > vec3(0.0);
                let ons = i32(on.x) + i32(on.y) + i32(on.z);
                // The other axis a code 1 or 2 names, the landing cell's place on it and the
                // sun's way along it.
                var usable = ons > 0;
                var side = 0;
                var sideAt = 0;
                var sideSun = 0.0;
                if (code != 0u) {
                    let hit = select(select(2, 1, on.y), 0, on.x);
                    side = select(select(2, 1, hit == 2), select(0, 1, hit == 0), code == 1u);
                    usable = ons == 1 && abs(smOfF(sun, hit)) > 1e-7;
                    sideAt = i32(floor(smOfF(h, side)));
                    sideSun = smOfF(sun, side);
                }
                if (usable) {
                    // `rcSun`'s own first steps.
                    let st = vec3<i32>(sign(sun));
                    let rcp = rcRcp(sun);
                    var c = cell;
                    var tMax = rcBounds(p, sun, rcp, st, cell);
                    for (var i = 0; i < 3; i++) {
                        var beside = true;
                        if (code != 0u) {
                            let ca = smOf(c, side);
                            beside = select(ca == sideAt, select(ca <= sideAt, ca >= sideAt, sideSun > 0.0), abs(sideSun) > 1e-7);
                        }
                        if (beside && all(select((c < mi), (c >= mi), up) | !on)) {
                            res = 1;
                            break;
                        }
                        if (i == 2 || rcOpacity(c) > 0.0) { break; }
                        if (tMax.x < tMax.y && tMax.x < tMax.z) {
                            c.x += st.x; tMax.x += abs(rcp.x);
                        } else if (tMax.y < tMax.z) {
                            c.y += st.y; tMax.y += abs(rcp.y);
                        } else {
                            c.z += st.z; tMax.z += abs(rcp.z);
                        }
                    }
                }
            }
        }
        if (res < 0 && smOwnShade(cell)) { res = 0; }
        if (res < 0) {
            var sure = true;
            var hits = true;
            var raws: array<f32, 4>;
            for (var j = 0u; j < 4u; j++) {
                let q = q0 + vec2(j & 1u, j >> 1u);
                if (!smValid(q, size.x)) { sure = false; }
                let raw = smDepth(q, size.x);
                if (raw == SM_MISS) { hits = false; }
                raws[j] = select(f32(raw) * unit, -1.0, raw == SM_MISS);
            }
            if (sure) {
                whyDark = 3u;
                var sawReach = false;
                var sawOpen = false;
                var tried: array<vec3<i32>, 6>;
                var n = 0;
                for (var j = 0; j < 6; j++) {
                    if (res == 0) { continue; }
                    var depth = -1.0;
                    if (j == 0) {
                        if (hits) { depth = mix(mix(raws[0], raws[1], f.x), mix(raws[2], raws[3], f.x), f.y); }
                    } else if (j == 1) {
                        depth = select(f32(rawN) * unit, -1.0, rawN == SM_MISS);
                    } else if (raws[j - 2] >= 0.0) {
                        depth = raws[j - 2] + 0.5 / k;
                    }
                    let w = smWitness(p, sun, dp, depth, unit);
                    if (w.w < 0) { sawReach = true; }
                    var fresh = w.w > 0;
                    for (var i = 0; i < n; i++) {
                        if (all(tried[i] == w.xyz)) { fresh = false; }
                    }
                    if (fresh) {
                        tried[n] = w.xyz;
                        n += 1;
                        if (rcOpacity(w.xyz) >= 1.0) { res = 0; } else { sawOpen = true; }
                    }
                }
                if (sawOpen) { whyDark = 2u; } else if (sawReach) { whyDark = 1u; }
            }
        }
    }
    if (res >= 0) { RC_SM_MAPPED += 1u; }
    RC_SM_WHY = whyLit | (whyDark << 2u);
    return res;
}

fn rcSolid(c: vec3<i32>) -> bool { return rcShown(c) && solidV(terrainAt(c.x, c.y, c.z)); }
fn rcCell(c: vec3<i32>) -> vec4<u32> {
    if (!rcShown(c)) { return vec4(0u); }
    return at(c.x, c.y, c.z);
}
// Today's haze by world z, or (RC-SKY, a study choice) by view depth: today's colour and
// amount per voxel, starting `cam.haze.x` along the view axis (the focus less half the strip).
fn rcHaze(z: f32) -> f32 {
    if (WRAP_Z || !HAZE_ON) { return 0.0; }
    if (cam.haze.y > 0.5) { return hazeAt(RC_DEPTH - cam.haze.x); }
    return hazeAt(z);
}
// Torus-only fade to the sky, exactly clear through the configured start.
// All material base haze is disabled on a torus; the atmosphere blends this once.
fn rcGroundDistance(point: vec3<f32>, eye: vec3<f32>) -> f32 {
    return length(point.xz - eye.xz);
}
// Far intersection with the ground-radius cylinder. Parallel rays use the
// centre of their origin plane as the eye, just like CoreView::parallel.
fn rcEye() -> vec3<f32> {
    return cam.origin.xyz + (0.5 * cam.origin.w) * cam.originX.xyz
        + (0.5 * cam.originX.w) * cam.originY.xyz;
}
fn rcGroundExit(o: vec3<f32>, d: vec3<f32>, eye: vec3<f32>, radius: f32) -> f32 {
    let delta = o.xz - eye.xz;
    let a = dot(d.xz, d.xz);
    let b = dot(delta, d.xz);
    let c = dot(delta, delta) - radius * radius;
    if (a <= 1e-12) { return select(0.0, SKY_DEPTH, c <= 0.0); }
    let discriminant = b * b - a * c;
    if (discriminant < 0.0) { return 0.0; }
    return max(0.0, (-b + sqrt(discriminant)) / a);
}
fn rcFullHaze(distance: f32) -> f32 {
    if (!WRAP_Z || !HAZE_ON || cam.haze.z <= 0.0 || distance <= cam.haze.x) { return 0.0; }
    if (distance >= cam.haze.z) { return 1.0; }
    let t = (distance - cam.haze.x) / (cam.haze.z - cam.haze.x);
    return pow(t, cam.haze.y);
}

fn rcSrgb(c: vec3<f32>) -> vec3<f32> {
    let x = clamp(c, vec3(0.0), vec3(1.0));
    return select(1.055 * pow(x, vec3(1.0 / 2.4)) - 0.055, x * 12.92, x <= vec3(0.0031308));
}
fn rcLinear(c: vec3<f32>) -> vec3<f32> {
    return select(pow((c + 0.055) / 1.055, vec3(2.4)), c / 12.92, c <= vec3(0.04045));
}

// What an emitter drawn `drawn` behind haze `h` sends the bloom (`emitterTrans`).
fn rcEmitted(drawn: vec3<f32>, h: f32) -> vec3<f32> {
    return min(max(drawn - clamp(h, 0.0, 1.0) * u.hazeC.rgb, vec3(0.0)), vec3(1.0));
}

// --- the walk: a DDA over cells, skipping empty 16^3 and 4^3 bricks -------------------------

struct Cursor {
    c: vec3<i32>,   // the cell (x unwrapped)
    t: f32,         // where the ray enters it
    axis: i32,      // across which axis
}

fn rcRcp(d: vec3<f32>) -> vec3<f32> {
    return select(vec3(1e30), 1.0 / d, abs(d) > vec3(1e-7));
}

// How far along the ray each axis's next cell boundary out of cell `c` is.
fn rcBounds(o: vec3<f32>, d: vec3<f32>, rcp: vec3<f32>, st: vec3<i32>, c: vec3<i32>) -> vec3<f32> {
    let b = vec3<f32>(c + select(vec3(0), vec3(1), st > vec3(0)));
    return select(vec3(1e30), (b - o) * rcp, abs(d) > vec3(1e-7));
}

// The cell after the `B`^3 brick holding `c`, where the ray leaves it. A brick at the ring's
// seam stops at the seam (and on a torus, at the z seam too). Along the other axes it is the
// cell the ray is in there, never behind `c` (SUN-MAP-FIX2): the walk of every cell from `c`
// only goes on from `c`, and `floor` alone would put back a cell a ray that starts on `c`'s far
// face (a point on a cell's edge) or outside `c` (a figure asks from half a voxel off its
// cell), or one whose step along an axis is too small to move it off a whole number in `f32`;
// along an axis the ray does not move on (`rcRcp`'s 1e-7) it keeps `c`'s, as the walk does.
fn rcSkip(o: vec3<f32>, d: vec3<f32>, rcp: vec3<f32>, st: vec3<i32>, c: vec3<i32>, B: i32) -> Cursor {
    let wx = wrapX(c.x);
    let bx = (wx / B) * B;
    var lo = vec3(c.x - (wx - bx), (c.y / B) * B, (c.z / B) * B);
    var hi = lo + vec3(min(B, W - bx), B, B);
    if (WRAP_Z) {
        let wz = wrapZ(c.z);
        let bz = (wz / B) * B;
        lo.z = c.z - (wz - bz);
        hi.z = lo.z + min(B, D - bz);
    }
    let bound = vec3<f32>(select(lo, hi, st > vec3(0)));
    let tb = select(vec3(1e30), (bound - o) * rcp, abs(d) > vec3(1e-7));
    var cur: Cursor;
    cur.axis = select(select(2, 1, tb.y < tb.z), 0, tb.x < tb.y && tb.x < tb.z);
    cur.t = min(tb.x, min(tb.y, tb.z));
    var n = clamp(vec3<i32>(floor(o + d * cur.t)), lo, hi - vec3(1));
    n = select(c, select(min(n, c), max(n, c), st > vec3(0)), abs(d) > vec3(1e-7));
    if (cur.axis == 0) { n.x = select(lo.x - 1, hi.x, st.x > 0); }
    else if (cur.axis == 1) { n.y = select(lo.y - 1, hi.y, st.y > 0); }
    else { n.z = select(lo.z - 1, hi.z, st.z > 0); }
    cur.c = n;
    return cur;
}

fn rcB1(c: vec3<i32>) -> vec3<i32> { return vec3(wrapX(c.x) >> 2u, c.y >> 2u, wrapZ(c.z) >> 2u); }
fn rcB2(c: vec3<i32>) -> vec3<i32> { return vec3(wrapX(c.x) >> 4u, c.y >> 4u, wrapZ(c.z) >> 4u); }

// The hardware plant leg uses the sun bit of the resolved hierarchy.
fn rcPlantBits(c: vec3<i32>, coarse: bool) -> u32 {
    if (coarse) { return textureLoad(brick2, rcB2(c), 0).r; }
    let b1 = rcB1(c);
    return textureLoad(brick1, b1, 0).r;
}

// A fed plant that actually wrote the fine sun map has one caster in this
// frame. Its porous voxel still contributes its normal AO and surface bytes.
fn rcPlantSize(c: vec3<i32>) -> f32 {
    var size = plantSize(c.x, c.y, c.z);
    if (rcExtra[22] != 0u) {
        let pos = vec3(u32(wrapX(c.x)), u32(c.y), u32(wrapZ(c.z)));
        let local = pos & vec3(7u);
        let base = lightPage(pos) & ~511u;
        if (base != 0u) {
            let i = base + local.x + 8u*local.y + 64u*local.z;
            let w = 4096u;
            let cell = textureLoad(plantLight, vec2(i % w, i / w), 0);
            if ((cell.r & (1u << 30u)) != 0u) {
                let slot = ((cell.r >> 18u) & 4095u) | ((cell.g >> 24u) << 12u);
                var lo = 0u;
                var hi = rcExtra[22];
                while (lo < hi) {
                    let mid = (lo + hi) / 2u;
                    let k = rcExtra[rcExtra[23] + mid];
                    if (k == slot) { size = 0.0; break; }
                    if (k < slot) { lo = mid + 1u; } else { hi = mid; }
                }
            }
        }
    }
    return size;
}

struct Hit {
    c: vec3<i32>,
    axis: i32,
    t: f32,
    v: vec4<u32>,
    found: bool,
}

// The first cell from `start` on whose bricks hold `mask` and which is terrain, or a stamped
// plant or animal cell when those are drawn.
fn rcFirst(o: vec3<f32>, d: vec3<f32>, rcp: vec3<f32>, st: vec3<i32>, start: Cursor, t1: f32, mask: u32) -> Hit {
    var cur = start;
    var tMax = rcBounds(o, d, rcp, st, cur.c);
    let tDelta = abs(rcp);
    var known = vec3(-1);
    var h: Hit;
    h.found = false;
    for (var i = 0; i < MAX_STEPS; i++) {
        let c = cur.c;
        if (cur.t > t1 || c.y < 0 || c.y >= TOP || offZ(c.z)) { break; }
        RC_STEPS += 1u;
        if (SKIP) {
            let b1 = rcB1(c);
            if (any(b1 != known)) {
                // A 16^3 brick holding water is walked in 4^3 bricks, so the water a ray
                // passes is known to a 4^3 brick (RC_SEEN, for the water passes).
                let k2 = textureLoad(brick2, rcB2(c), 0).r;
                if ((k2 & (mask | select(0u, BIT_WATER, WATER_ON))) == 0u) {
                    cur = rcSkip(o, d, rcp, st, c, 16);
                    tMax = rcBounds(o, d, rcp, st, cur.c);
                    continue;
                }
                let k1 = textureLoad(brick1, b1, 0).r;
                RC_SEEN |= k1;
                if ((k1 & mask) == 0u) {
                    cur = rcSkip(o, d, rcp, st, c, 4);
                    tMax = rcBounds(o, d, rcp, st, cur.c);
                    continue;
                }
                known = b1;
            }
        }
        let v = at(c.x, c.y, c.z);
        // MODELS-SHADOW: a hidden cell (a building model stands there) is walked past.
        let solid = solidV(v);
        if ((solid && !rcHidden(c)) || (!solid && STAMPED && drawnCell(partOf(v)) && !softMark(v) && !rcPassed(v))) {
            h.c = c;
            h.axis = cur.axis;
            h.t = cur.t;
            h.v = v;
            h.found = true;
            break;
        }
        if (tMax.x < tMax.y && tMax.x < tMax.z) {
            cur.axis = 0; cur.t = tMax.x; cur.c.x += st.x; tMax.x += tDelta.x;
        } else if (tMax.y < tMax.z) {
            cur.axis = 1; cur.t = tMax.y; cur.c.y += st.y; tMax.y += tDelta.y;
        } else {
            cur.axis = 2; cur.t = tMax.z; cur.c.z += st.z; tMax.z += tDelta.z;
        }
    }
    return h;
}

// --- the sun, over the same bricks ---------------------------------------------------------

// Shared with the sun depth builder. The march need only look up a size after a plant blocks.
fn rcOpaqueMark(v: vec4<u32>, part: i32) -> bool {
    return part == LOG || (part == ANIMAL_INTERIM && !softMark(v));
}
fn rcCastingPlant(v: vec4<u32>, part: i32, c: vec3<i32>) -> bool {
    return part == TRUNK || ((part == CROWN || part == CROWN_HEART) && !crownLets(v, c) && !cordCell(v));
}
// What share of the sun cell `c` stops, by `rcSun`'s cell rules below: 1 a whole caster
// (terrain but a hidden cell, a log, an interim animal, a whole trunk or crown cell whose hash
// blocks), between 0 and 1 a plant cell part way in or out, 0 open, as every cell at or above
// the slicer's cut and off the strip's ends is. The sun map's builder walks by it and its
// reader checks a shadow by it.
fn rcOpacity(c: vec3<i32>) -> f32 {
    var res = 0.0;
    if (c.y >= 0 && c.y < TOP && !offZ(c.z)) {
        let v = at(c.x, c.y, c.z);
        let part = partOf(v);
        if (solidV(v)) {
            res = select(1.0, 0.0, rcHidden(c));
        } else if (rcOpaqueMark(v, part)) {
            res = 1.0;
        } else if (rcCastingPlant(v, part, c)) {
            res = rcPlantSize(c);
        }
    }
    return res;
}

// `sunReaches` (world.wgsl) with empty bricks skipped and the slicer's cut open: 1 where the
// sun reaches world point `p` on the boundary of open cell `cell`, 0 where anything opaque
// is in the way, a plant cell part way in or out letting through what its size does not
// cover. Its reach is today's: SUN_MARCH cell crossings, as a length.
fn rcSun(p: vec3<f32>, cell: vec3<i32>) -> f32 {
    if (!SHADOWS) { return 1.0; }
    if (figureShades(p)) { return 0.0; }
    // MODELS-SHADOW: the fine models' share first (`rcFineSun`).
    var through = rcFineSun(p);
    if (through <= 0.0) { return 0.0; }
    let fine = through;
    // SUN-MAP-READ: the world sun map answers where it is sure; elsewhere the ray below is
    // cast along the map's own sun, so the two never disagree on the direction.
    var L = u.sunK.xyz;
    let mapped = smOn();
    if (mapped) {
        let m = rcSunMap(p, cell);
        if (m >= 0) { return f32(m) * through; }
        L = smSun();
    }
    let st = vec3<i32>(sign(L));
    let rcp = rcRcp(L);
    let tDelta = abs(rcp);
    let tCap = f32(SUN_MARCH) / (abs(L.x) + abs(L.y) + abs(L.z));
    var cur: Cursor;
    cur.c = cell;
    cur.t = 0.0;
    var tMax = rcBounds(p, L, rcp, st, cell);
    var known = vec3(-1);
    let mask = BIT_SOLID | BIT_SUN;
    for (var i = 0; i < MAX_STEPS; i++) {
        let c = cur.c;
        if (c.y >= TOP || offZ(c.z) || cur.t > tCap) { break; }
        if (c.y < 0) { through = 0.0; break; }
        if (SKIP) {
            let b1 = rcB1(c);
            if (any(b1 != known)) {
                if ((textureLoad(brick2, rcB2(c), 0).r & mask) == 0u) {
                    cur = rcSkip(p, L, rcp, st, c, 16);
                    tMax = rcBounds(p, L, rcp, st, cur.c);
                    continue;
                }
                if ((textureLoad(brick1, b1, 0).r & mask) == 0u) {
                    cur = rcSkip(p, L, rcp, st, c, 4);
                    tMax = rcBounds(p, L, rcp, st, cur.c);
                    continue;
                }
                known = b1;
            }
        }
        let v = at(c.x, c.y, c.z);
        if (solidV(v)) {
            // MODELS-SHADOW: a hidden cell lets the sun through (its model casts instead).
            if (!rcHidden(c)) { through = 0.0; break; }
        } else {
            let part = partOf(v);
            if (rcOpaqueMark(v, part)) { through = 0.0; break; }
            if (rcCastingPlant(v, part, c)) {
                through *= 1.0 - rcPlantSize(c);
                if (through <= 0.0) { through = 0.0; break; }
            }
        }
        if (tMax.x < tMax.y && tMax.x < tMax.z) {
            cur.t = tMax.x; cur.c.x += st.x; tMax.x += tDelta.x;
        } else if (tMax.y < tMax.z) {
            cur.t = tMax.y; cur.c.y += st.y; tMax.y += tDelta.y;
        } else {
            cur.t = tMax.z; cur.c.z += st.z; tMax.z += tDelta.z;
        }
    }
    if (mapped) { smWhy(fine, through); }
    return through;
}

// --- a face's texel frame --------------------------------------------------------------------

struct RcFace {
    U: vec3<i32>,   // across the face's texels (du), left to right seen from outside
    V: vec3<i32>,   // toward its dv = 0 edge: up on a side face, back (+z) on a top or bottom
    du: i32,
    dv: i32,
    k: i32,         // which face (the grain's salt and the surface output's k)
    pc: vec3<f32>,  // the texel's centre, on the face
}

fn rcAlong(local: vec3<f32>, a: vec3<i32>) -> f32 {
    let af = vec3<f32>(a);
    return dot(local, max(af, vec3(0.0))) + dot(vec3(1.0) - local, max(-af, vec3(0.0)));
}

fn rcFrame(c: vec3<i32>, n: vec3<i32>, p: vec3<f32>) -> RcFace {
    var f: RcFace;
    if (n.y != 0) {
        f.U = vec3(1, 0, 0);
        f.V = vec3(0, 0, 1);
        f.k = select(5, 1, n.y > 0);
    } else if (n.z != 0) {
        f.U = vec3(-n.z, 0, 0);
        f.V = vec3(0, 1, 0);
        f.k = select(2, 0, n.z < 0);
    } else {
        f.U = vec3(0, 0, n.x);
        f.V = vec3(0, 1, 0);
        f.k = select(4, 3, n.x < 0);
    }
    let local = clamp(p - vec3<f32>(c), vec3(0.0), vec3(1.0));
    f.du = clamp(i32(floor(rcAlong(local, f.U) * f32(S))), 0, S - 1);
    f.dv = clamp(i32(floor((1.0 - rcAlong(local, f.V)) * f32(S))), 0, S - 1);
    rcTexelCentre(&f, c, n);
    return f;
}

// Face `n` of cell `c` at texel (du, dv): the frame `rcFrame` gives a point in that texel.
fn rcFrameAt(c: vec3<i32>, n: vec3<i32>, du: i32, dv: i32) -> RcFace {
    var f = rcFrame(c, n, vec3<f32>(c) + vec3(0.5));
    f.du = du;
    f.dv = dv;
    rcTexelCentre(&f, c, n);
    return f;
}

fn rcTexelCentre(f: ptr<function, RcFace>, c: vec3<i32>, n: vec3<i32>) {
    let au = (f32((*f).du) + 0.5) / f32(S);
    let av = 1.0 - (f32((*f).dv) + 0.5) / f32(S);
    let Uf = vec3<f32>((*f).U);
    let Vf = vec3<f32>((*f).V);
    let loc = max(vec3<f32>(n), vec3(0.0))
        + max(Uf, vec3(0.0)) * au + max(-Uf, vec3(0.0)) * (1.0 - au)
        + max(Vf, vec3(0.0)) * av + max(-Vf, vec3(0.0)) * (1.0 - av);
    (*f).pc = vec3<f32>(c) + loc;
}

// The z a texel's haze is taken at: a front or back face's plane, elsewhere the texel's
// near edge (today's top rows: z + r / RISE).
fn rcHazeZ(f: RcFace, n: vec3<i32>) -> f32 {
    return select(f.pc.z - 0.5 / f32(S), f.pc.z, n.z != 0);
}

// --- light on any face: the lit tier's shadeFront / shadeTop for normal n, at the texel ----

fn rcOcc(c: vec3<i32>) -> f32 {
    if (c.y >= TOP) { return 0.0; }
    return occluderAt(c);
}

// `creaseOpen` with the slicer's cut open.
fn rcCrease(o: vec3<i32>, U: vec3<i32>, V: vec3<i32>, du: i32, dv: i32) -> f32 {
    let b = creaseWidth(S);
    let inL = du < b;
    let inR = du >= S - b;
    let inH = dv < b;
    let inLo = dv >= S - b;
    // WATER-RQ: the eight neighbours from one call (a module copies a call's body into every
    // place it is called from, and every light holds a crease).
    var k = 0.0;
    for (var i = 0; i < 8; i++) {
        var on = false;
        var t = vec3(0);
        switch (i) {
            case 0: { on = inL; t = -U; }
            case 1: { on = inR; t = U; }
            case 2: { on = inH; t = V; }
            case 3: { on = inLo; t = -V; }
            case 4: { on = inL && inLo; t = -U - V; }
            case 5: { on = inR && inLo; t = U - V; }
            case 6: { on = inL && inH; t = -U + V; }
            default: { on = inR && inH; t = U + V; }
        }
        if (on) { k = max(k, rcOcc(o + t)); }
    }
    return 1.0 - u.lightK.w * k;
}

// The sky plane at open cell `o`; open above the slicer's cut and outside the world in z.
// The staged plane was computed with everything above the cut in place: under a cut, the
// plane's own fan is cast again and the share of it that only something above the cut
// blocked is added back (`rcSkyCut`), so the cut is air to the sky light as it is to rays,
// sun and AO, and the plane is read unchanged where the cut opens nothing.
fn rcSky(o: vec3<i32>) -> f32 {
    if (o.y >= TOP || (!WRAP_Z && o.z >= D)) { return 1.0; }
    let plane = skyOpen(o.x, o.y, o.z);
    if (TOP >= H || plane >= 1.0) { return plane; }
    return min(plane + rcSkyCutAt(o) * (1.0 - u.clock.w), 1.0);
}

// `rcSkyCut(o)` as cast for the cut's level into the per-cell image (SKY-CUT); cast here
// where the image holds a negative value (the per-pixel reference) or not this cell.
// WATER-RQ: this and `rcSkyCut` keep main's form (two calls here; the zenith and two rays per
// azimuth written out there), not water-rq's one call and 17-ray loop: the 5090 (615.71.09)
// hangs on all three loop forms nested (this fan, `rcCrease`'s neighbours, `rcLights`); see
// runs/water-rq-2026-11-03/hang/. Dropping this one keeps the most of the RTX 3070's cold
// compile win of the three.
fn rcSkyCutAt(o: vec3<i32>) -> f32 {
    if (o.y < 0 || (!WRAP_Z && o.z < 0)) { return rcSkyCut(o); }
    let v = skyCut[(u32(wrapZ(o.z)) * u32(H) + u32(o.y)) * u32(W) + u32(wrapX(o.x))];
    if (v < 0.0) { return rcSkyCut(o); }
    return v;
}

// One ray of the sky plane's fan from `p`: `VoxelView::sky_visibility`'s quarter-voxel march
// (`ray_escapes`, crates/cubarium-voxel/src/world.rs) over terrain, jumping empty 16^3 and
// 4^3 bricks to the next quarter step past them (a sample in an empty brick is air). 0: it
// leaves the world; 1: terrain under the cut blocks it; 2: only terrain above the cut does.
fn rcSkyRay(p: vec3<f32>, d: vec3<f32>) -> i32 {
    let st = vec3<i32>(select(-1, 1, d.x >= 0.0), select(-1, 1, d.y >= 0.0), select(-1, 1, d.z >= 0.0));
    let rcp = rcRcp(d);
    var k = 1;
    var res = 1;
    for (var i = 0; i < MAX_STEPS; i++) {
        let q = p + d * (0.25 * f32(k));
        if (q.y >= f32(H) || (!WRAP_Z && (q.z < 0.0 || q.z >= f32(D)))) { res = 0; break; }
        let c = vec3<i32>(floor(q));
        var B = 0;
        if (SKIP) {
            if ((textureLoad(brick2, rcB2(c), 0).r & BIT_SOLID) == 0u) { B = 16; }
            else if ((textureLoad(brick1, rcB1(c), 0).r & BIT_SOLID) == 0u) { B = 4; }
        }
        if (B > 0) {
            let out = rcSkip(p, d, rcp, st, c, B);
            k = max(k + 1, i32(ceil(out.t * 4.0)));
            continue;
        }
        if (solidV(terrainAt(c.x, c.y, c.z))) { res = select(1, 2, c.y >= TOP); break; }
        k++;
    }
    return res;
}

// What the slicer's cut adds to open cell `o`'s sky plane: the weighted share of the plane's
// 17-ray fan (`RAY_FAN`: the zenith, eight azimuths at 60 and at 30 degrees, weighted by
// their sines) from the cell's floor that only terrain above the cut blocks.
// WATER-RQ: main's form (the zenith, then each azimuth's two rays written out), not one 17-ray
// loop: the 5090 (615.71.09) hangs on all three loop forms nested; see
// runs/water-rq-2026-11-03/hang/ and `rcSkyCutAt`.
fn rcSkyCut(o: vec3<i32>) -> f32 {
    let p = vec3(f32(o.x) + 0.5, f32(o.y), f32(o.z) + 0.5);
    var opened = select(0.0, 1.0, rcSkyRay(p, vec3(0.0, 1.0, 0.0)) == 2);
    for (var a = 0; a < 8; a++) {
        let phi = f32(a) * 0.7853981633974483;
        let h = vec2(cos(phi), sin(phi));
        if (rcSkyRay(p, vec3(0.5 * h.x, 0.8660254037844386, 0.5 * h.y)) == 2) { opened += 0.8660254037844386; }
        if (rcSkyRay(p, vec3(0.8660254037844386 * h.x, 0.5, 0.8660254037844386 * h.y)) == 2) { opened += 0.5; }
    }
    return opened / (1.0 + 8.0 * (0.8660254037844386 + 0.5));
}

fn rcLit(base: vec3<f32>, c: vec3<i32>, n: vec3<i32>, f: RcFace, canopy: f32) -> vec3<f32> {
    if (!LIT) { return base; }
    let o = c + n;
    let nf = vec3<f32>(n);
    let ndl = max(dot(nf, u.sunK.xyz), 0.0);
    var sun = 0.0;
    if (ndl > 0.0 && u.sunK.y > 0.0) {
        // FIX-R4: a sun handed in for this very ray (`rcGiveSun`) is taken, not cast again.
        if (RC_GIVEN && all(f.pc == RC_GIVEN_AT) && all(o == RC_GIVEN_CELL)) {
            sun = RC_GIVEN_SUN;
            RC_GIVEN = false;
            RC_SUNS_TAKEN += 1u;
        } else {
            sun = rcSun(f.pc, o);
            RC_SUNS += 1u;
        }
    }
    if (RC_SUN < 0.0) { RC_SUN = sun; }
    let local = glowAt(f.pc + nf * 0.5);
    var ao = 1.0;
    if (AO) { ao = rcCrease(o, f.U, f.V, f.du, f.dv); }
    return litBy(base, rcSky(o) * ao * canopy, sun, ndl, local);
}

// The top face's light at a side face's top edge, half a texel in: what today's rim,
// chamfer and riser lean toward (`shadeTop` at the cap's front row).
fn rcTopLight(base: vec3<f32>, c: vec3<i32>, n: vec3<i32>, pc: vec3<f32>, canopy: f32) -> vec3<f32> {
    if (!LIT) { return blockLit(base, roofShade(roofGap(c.x, c.y, c.z))); }
    let pt = vec3(pc.x, f32(c.y + 1), pc.z) - vec3<f32>(n) * (0.5 / f32(S));
    let up = vec3(0, 1, 0);
    return rcLit(base, c, up, rcFrame(c, up, pt), canopy);
}

// WATER-RQ: a face's own light (`rcLit` of `ownBase` under `ownCanopy`, `wantOwn`) and its
// top's (`rcTopLight` of `topBase` under `topCanopy`, `wantTop`), the top's first where
// `topFirst`, from one call of `rcLit`: a module copies a call's whole light (its sun, a ray
// query on the hardware, sky fan and creases) into every place it is called from, and the
// RTX 3070's compiler pays for each copy. Unwanted lights are left 0 (`!LIT`: as those two).
struct RcLights {
    own: vec3<f32>,
    top: vec3<f32>,
}
fn rcLights(ownBase: vec3<f32>, topBase: vec3<f32>, c: vec3<i32>, n: vec3<i32>, f: RcFace, ownCanopy: f32,
            topCanopy: f32, wantOwn: bool, wantTop: bool, topFirst: bool) -> RcLights {
    var out: RcLights;
    out.own = vec3(0.0);
    out.top = vec3(0.0);
    if (!LIT) {
        if (wantOwn) { out.own = ownBase; }
        if (wantTop) { out.top = blockLit(topBase, roofShade(roofGap(c.x, c.y, c.z))); }
    } else {
        let lights = select(0, 1, wantOwn) + select(0, 1, wantTop);
        for (var i = 0; i < lights; i++) {
            let isTop = wantTop && select(i == 1 || !wantOwn, i == 0, topFirst);
            var b = ownBase;
            var ln = n;
            var lf = f;
            var canopy = ownCanopy;
            if (isTop) {
                let pt = vec3(f.pc.x, f32(c.y + 1), f.pc.z) - vec3<f32>(n) * (0.5 / f32(S));
                b = topBase;
                ln = vec3(0, 1, 0);
                lf = rcFrame(c, ln, pt);
                canopy = topCanopy;
            }
            let l = rcLit(b, c, ln, lf, canopy);
            if (isTop) { out.top = l; } else { out.own = l; }
        }
    }
    return out;
}

// --- the edge rules ------------------------------------------------------------------------
//
// Today's rules (`blockFrontLit`, `blockTopLit`), one texel wide, on every face:
// - a side face (front, back, -x, +x): the rim row where the cell above is open, the side
//   bevel at a side edge whose neighbour beyond it is open, the chamfer where they meet,
//   and the riser's lean where the ground steps one cell down beyond the face;
// - a top: the contour row (only when RISE > 2, as today) and the bevel at a real drop.
// Fixed (1): every face and edge the same way, wherever the camera is. Facing (2): the
// study's weighting, a bevel or contour as far as the face beyond its edge is turned away
// from the ray, which reproduces today's picture at today's view. The bottom is plain.

fn rcEdgeW(t: vec3<i32>, d: vec3<f32>) -> f32 {
    if (EDGE_MODE != 2u) { return 1.0; }
    return 1.0 - smoothstep(0.0, 0.25, dot(vec3<f32>(t), -d));
}
fn rcHiddenW(t: vec3<i32>, d: vec3<f32>) -> f32 {
    if (EDGE_MODE != 2u) { return 1.0; }
    return 1.0 - smoothstep(-0.25, 0.0, dot(vec3<f32>(t), -d));
}

struct Shade {
    rgb: vec3<f32>,
    bands: u32,
}

fn rcSolidFace(c: vec3<i32>, n: vec3<i32>, v: vec4<u32>, f: RcFace, d: vec3<f32>) -> Shade {
    var s: Shade;
    s.bands = 0u;
    let xw = wrapX(c.x);
    let zw = wrapZ(c.z);
    let m = matOf(v);
    let up = vec3(0, 1, 0);
    let openUp = !rcSolid(c + up);
    let side = n.y == 0;
    var slot = 2 * (m - 1) + 1;
    var tdv = f.dv;
    if (side) {
        slot = select(2 * (m - 1), TEX_TURF_SIDE, m == 3 && openUp && texOn(TEX_TURF_SIDE));
    } else {
        tdv = f.dv * RISE / S;   // a top slot holds RISE rows
    }
    var body = blockBody(v, faceBase(v, m, slot, xw, c.y, zw, select(0, 1, !side), f.du, tdv));
    if (n.y > 0) { body *= rcThin(c + up).y; }   // a film over the top (RC-WATER)
    if (EDGE_MODE != 0u && m != 0 && u.roofK.z > 0.0) {
        body = body * (1.0 + faceGrain(xw, c.y, zw, f.du, f.dv + 100 * f.k) * (u.roofK.z / 0.04));
    }
    let o = c + n;
    // A side's edge rows that lean toward the top's light: the riser, the rim.
    let edged = side && !(EDGE_MODE == 0u || n.y < 0);
    let riser = edged && openUp && rcInZ(o.z) && !rcSolid(o) && rcSolid(o - up);
    let rimRow = edged && !riser && f.dv == 0 && openUp;
    var own: vec3<f32>;
    var lit = vec3(0.0);
    if (LIT) {
        // WATER-RQ: the face's light and the top's from one call (`rcLights`).
        let ls = rcLights(body, body, c, n, f, canopyAt(o.x, o.z, c.y), canopyAt(c.x, c.z, c.y), true, riser || rimRow, false);
        own = ls.own;
        lit = ls.top;
    } else {
        own = select(body, blockLit(body, roofShade(roofGap(c.x, c.y, c.z))), n.y > 0);
        if (riser || rimRow) { lit = rcTopLight(body, c, n, f.pc, canopyAt(c.x, c.z, c.y)); }
    }
    let zq = rcHazeZ(f, n);
    // One `return` (CORE-3070: see rcProbeFrom).
    if (EDGE_MODE == 0u || n.y < 0) {
        s.rgb = hazed(own, rcHaze(zq));
    } else if (side) {
        var wSide = 0.0;
        if (f.du == 0 && !rcSolid(c - f.U)) { wSide = max(wSide, rcEdgeW(-f.U, d)); }
        if (f.du == S - 1 && !rcSolid(c + f.U)) { wSide = max(wSide, rcEdgeW(f.U, d)); }
        if (wSide > 0.0) { s.bands |= 2u; }
        if (riser) {
            let t = select(0.0, f32(f.dv) / f32(S - 1), S > 1);
            let slope = mix(lit, own, u.shadeB.z * t);
            s.bands |= 4u;
            s.rgb = hazed(mix(slope, slope * u.shadeB.x, wSide), rcHaze(zq + f32(n.z) * t));
        } else if (rimRow) {
            let rim = mix(own, lit, u.shadeA.w);
            s.bands |= 1u;
            s.rgb = hazed(mix(rim, lit, wSide), rcHaze(zq));   // the rim, then the chamfer
        } else {
            s.rgb = hazed(mix(own, own * u.shadeB.x, wSide), rcHaze(zq));
        }
    } else {
        // A top face.
        let dark = select(body, own / u.shadeA.x, LIT);
        var kc = 0.0;
        var kd = 0.0;
        for (var e = 0; e < 4; e++) {
            var t = vec3(0, 0, 0);
            var inBand = false;
            if (e == 0) { t = -f.U; inBand = f.du == 0; }
            else if (e == 1) { t = f.U; inBand = f.du == S - 1; }
            else if (e == 2) { t = f.V; inBand = f.dv == 0; }
            else { t = -f.V; inBand = f.dv == S - 1; }
            if (!inBand) { continue; }
            let nb = c + t;
            if (rcSolid(nb) && !rcSolid(nb + up)) { continue; }   // the ground goes on level
            if (RISE > 2) { kc = max(kc, rcHiddenW(t, d)); }
            if (!rcSolid(nb) && !rcSolid(nb - up)) { kd = max(kd, rcEdgeW(t, d)); }
        }
        if (kc > 0.0) { s.bands |= 8u; }
        if (kd > 0.0) { s.bands |= 16u; }
        let plane = mix(own, mix(own, dark, u.shadeA.z), kc);
        s.rgb = hazed(mix(plane, mix(plane, dark, u.shadeB.y), kd), rcHaze(zq));
    }
    return s;
}

// --- stamped plants and animals: their glyph's front rows on every side, its cap on top -----
// (the study's interim, until the plant and animal passes attach)

fn drawnCell(p: i32) -> bool { return isBlockPart(p) || p == SPROUT; }

// A dry plant cell the plant pass draws (`plantHidden`'s rule, by the look's flag); under
// FEED_LIFE every plant cell, wet or dry: the plant pass draws them all, under the water.
fn rcPassed(v: vec4<u32>) -> bool { return PLANTS_PASSED && (v.g == 0u || FEED_LIFE) && plantBlockPart(partOf(v)); }

// Whether the glyph draws this texel: `rcGlyphFace`'s hole tests alone, for the walk.
fn rcGlyphOpaque(c: vec3<i32>, n: vec3<i32>, v: vec4<u32>, f: RcFace) -> bool {
    let part = partOf(v);
    if (softMark(v)) { return false; }
    if (part == SPROUT && n.y != 0) { return false; }
    let top = n.y > 0;
    var q: u32;
    var localY = f.dv;
    if (top) {
        localY = min(f.dv * RISE / S, RISE - 1);
        q = textureLoad(glyphTex, vec2(f.du, (part * 8 + glyphOf(v)) * (S + RISE) + S + localY), 0).r;
    } else if (n.y < 0) {
        q = glyphTexel(part, glyphOf(v), f.du, S - 1);
    } else {
        q = ownGlyphTexel(v, f.du, f.dv);
    }
    if (i32(q >> 2u) == 63) { return false; }
    let pigment = stylePigment(i32(q & 3u), v);
    if (i32(q >> 2u) == TONE_EMIT || emitsWhole(pigment.a)) {
        var e = styleEmitOf(v);
        var on = 1.0;
        cellEmit(wrapX(c.x), c.y, wrapZ(c.z), &e, &on);
        if (any(e > vec3(0.0)) && on >= 1.0) { return true; }
    }
    var base = pigment.rgb;
    return plantTexel(wrapX(c.x), c.y, wrapZ(c.z), v, top, f.du, localY, &base);
}

// `crownEdge` (CELL-SHRINK) at this texel: the outline columns beside a crown cell that is
// arriving or leaving, on the faces across x (front, back, top, bottom) as today's front and
// cap; the faces across z keep the glyph's own edge.
fn rcCrownEdge(c: vec3<i32>, f: RcFace) -> f32 {
    if (f.k == 3 || f.k == 4) { return 1.0; }
    return crownEdge(wrapX(c.x), c.y, wrapZ(c.z), select(f.du, S - 1 - f.du, f.k == 2));
}

fn rcGlyphFace(c: vec3<i32>, n: vec3<i32>, v: vec4<u32>, f: RcFace, rgb: ptr<function, vec3<f32>>) -> bool {
    let part = partOf(v);
    if (softMark(v)) { return false; }
    if (part == SPROUT && n.y != 0) { return false; }
    let xw = wrapX(c.x);
    let zw = wrapZ(c.z);
    let top = n.y > 0;
    var q: u32;
    var localY = f.dv;
    if (top) {
        localY = min(f.dv * RISE / S, RISE - 1);
        q = textureLoad(glyphTex, vec2(f.du, (part * 8 + glyphOf(v)) * (S + RISE) + S + localY), 0).r;
    } else if (n.y < 0) {
        q = glyphTexel(part, glyphOf(v), f.du, S - 1);
    } else {
        q = ownGlyphTexel(v, f.du, f.dv);
    }
    let tone = i32(q >> 2u);
    if (tone == 63) { return false; }
    let pigment = stylePigment(i32(q & 3u), v);
    var base = pigment.rgb;
    let hz = rcHaze(rcHazeZ(f, n));
    var eAdd = vec3(0.0);
    var keep = 1.0;
    if (tone == TONE_EMIT || emitsWhole(pigment.a)) {
        var e = styleEmitOf(v);
        var on = 1.0;
        cellEmit(xw, c.y, zw, &e, &on);
        if (any(e > vec3(0.0))) {
            if (on >= 1.0) {
                *rgb = hazed(e, hz);
                RC_EMIT = rcEmitted(*rgb, hz);
                return true;
            }
            RC_EMIT = rcEmitted(hazed(e, hz), hz);
            eAdd = e;
            keep = 1.0 - on;
        }
    }
    if (!plantTexel(xw, c.y, zw, v, top, f.du, localY, &base)) { return false; }
    let o = c + n;
    var cf = plantCanopy(v);
    var ct = cf;
    if (part == ANIMAL_INTERIM) {
        cf = canopyAt(o.x, o.z, c.y);
        ct = canopyAt(c.x, c.z, c.y);
    }
    // WATER-RQ: the face's own light and a side's top light (taken first, of the base before
    // the tone's changes) from one call (`rcLights`).
    let side = !(top || n.y < 0);
    var rim = false;
    var canopy = ct;
    let topBase = base;
    if (side) {
        let above = rcCell(c + vec3(0, 1, 0));
        let coveredUp = rcSolid(c + vec3(0, 1, 0)) || (isBlockPart(partOf(above)) && !softMark(above));
        rim = tone == 2 && !coveredUp;
        if (tone == 1) {
            base *= u.shadeB.x;
        } else if (tone == 4 || tone == 5) {
            base = mix(base, stylePigment(0, v).rgb, u.plantB.x);
            if (tone == 5) { base *= mix(1.0, u.plantA.w, rcCrownEdge(c, f)); }
        } else if (tone >= 16 && tone <= 31) {
            base *= 0.5 + f32(tone & 15) / 16.0;
        }
        canopy = cf;
    }
    let ls = rcLights(base, topBase, c, n, f, canopy, ct, !side || tone != 3, side && (rim || tone == 3), true);
    let own = ls.own;
    let tl = ls.top;
    var col = own;
    if (!side) {
        if (tone == 1) {
            col *= mix(1.0, u.plantA.w, rcCrownEdge(c, f));
        } else if (tone >= 32 && tone <= 47) {
            let gain = 0.5 + f32(tone & 15) / 16.0;
            col = mix(col, own / u.plantA.x * gain, u.shadeB.y);
        }
    } else if (tone == 3) {
        col = tl;
    } else {
        col = select(own, mix(own, tl, u.plantA.z), rim);
    }
    *rgb = hazed(col * keep + eAdd, hz);
    return true;
}

// --- the sky, by the ray's elevation (a placeholder until the sky pass attaches) -------------

fn rcSkyDir(d: vec3<f32>) -> vec3<f32> {
    let e = asin(clamp(d.y, -1.0, 1.0));
    let t = clamp(0.6 * (1.0 - e / 0.9), 0.0, 1.0) + 0.4 * clamp(-e / 0.5, 0.0, 1.0);
    let gradient = u.roofK.w > 0.5;
    var sky = select(u.skyC.rgb, mix(u.skyC.rgb, u.skyHorizon.rgb, t), gradient);
    let day = u.dayA.w;
    if (day > 0.0) {
        let b = smoothstep(0.04, 0.56, t);
        let warm = mix(mix(u.bandA.rgb, u.bandB.rgb, smoothstep(0.0, 0.5, b)), u.bandC.rgb,
                       smoothstep(0.5, 1.0, b));
        sky = mix(sky, mix(warm, daySkyAt(t), smoothstep(0.0, 1.0, day)), day);
    }
    if (gradient && u.dayK.w > 0.0) { sky += bandAt(t); }
    return sky;
}

// --- one sample: the walk to a texel (a probe), then its shade ------------------------------

const KIND_SKY = 0u;
const KIND_TERRAIN = 1u;
const KIND_STAMPED = 2u;

struct Probe {
    kind: u32,
    c: vec3<i32>,
    n: vec3<i32>,
    v: vec4<u32>,
    t: f32,          // along the unit ray; SKY_DEPTH for none
    o: vec3<f32>,
    d: vec3<f32>,
    f: RcFace,
}

fn rcNormal(axis: i32, st: vec3<i32>) -> vec3<i32> {
    if (axis == 0) { return vec3(-st.x, 0, 0); }
    if (axis == 1) { return vec3(0, -st.y, 0); }
    return vec3(0, 0, -st.z);
}

fn rcProbe(q: vec2<f32>) -> Probe {
    return rcProbeFrom(q, 0.0);
}

// A probe whose walk starts `tStart` along the ray (where nothing nearer can be met). Should
// it start inside something, it walks again from the camera. It and rcProbeAt keep one
// `return` each: the RTX 3070's driver crashes compiling a struct-returning callee that
// returns early (CORE-3070).
fn rcProbeFrom(q: vec2<f32>, tStart: f32) -> Probe {
    var pr: Probe;
    var have = false;
    if (tStart > 0.0) {
        pr = rcProbeAt(q, tStart);
        have = pr.kind == KIND_SKY || pr.t > tStart + 1e-3;
    }
    if (!have) { pr = rcProbeAt(q, 0.0); }
    return pr;
}

fn rcProbeAt(q: vec2<f32>, tStart: f32) -> Probe {
    let o = cam.origin.xyz + q.x * cam.originX.xyz + q.y * cam.originY.xyz;
    let d = normalize(cam.dir.xyz + q.x * cam.dirX.xyz + q.y * cam.dirY.xyz);
    var pr: Probe;
    pr.kind = KIND_SKY;
    pr.o = o;
    pr.d = d;
    pr.t = SKY_DEPTH;
    pr.c = vec3(0);
    RC_SEEN = select(0u, 0xFFFFFFFFu, !SKIP);
    var live = true;
    // The world is a slab in y (cut at the slicer) and z and a ring in x (on a torus a slab
    // in y alone: the ray runs on in z as it does in x, to its reach).
    var t0 = tStart;
    var t1 = cam.originY.w;
    if (WRAP_Z && cam.haze.w > 0.0) { t1 = min(t1, rcGroundExit(o, d, rcEye(), cam.haze.w)); }
    var axis = 1;
    if (abs(d.y) < 1e-7) {
        if (o.y < 0.0 || o.y > f32(TOP)) { live = false; }
    } else {
        let a = (0.0 - o.y) / d.y;
        let b = (f32(TOP) - o.y) / d.y;
        if (min(a, b) > t0) { t0 = min(a, b); axis = 1; }
        t1 = min(t1, max(a, b));
    }
    if (!WRAP_Z) {
        if (abs(d.z) < 1e-7) {
            if (o.z < 0.0 || o.z > f32(D)) { live = false; }
        } else {
            let a = (0.0 - o.z) / d.z;
            let b = (f32(D) - o.z) / d.z;
            if (min(a, b) > t0) { t0 = min(a, b); axis = 2; }
            t1 = min(t1, max(a, b));
        }
    }
    if (live && !(t0 >= t1)) {
        let st = vec3<i32>(select(-1, 1, d.x >= 0.0), select(-1, 1, d.y >= 0.0), select(-1, 1, d.z >= 0.0));
        let rcp = rcRcp(d);
        var cur: Cursor;
        cur.c = vec3<i32>(floor(o + d * (t0 + 1e-4)));
        cur.c.y = clamp(cur.c.y, 0, TOP - 1);
        if (!WRAP_Z) { cur.c.z = clamp(cur.c.z, 0, D - 1); }
        cur.t = t0;
        cur.axis = axis;
        let mask = select(BIT_SOLID, BIT_SOLID | BIT_DRAWN, STAMPED);
        for (var resume = 0; resume < 8; resume++) {
            let h = rcFirst(o, d, rcp, st, cur, t1, mask);
            if (!h.found) { break; }
            let n = rcNormal(h.axis, st);
            let f = rcFrame(h.c, n, o + d * h.t);
            if (solidV(h.v) || rcGlyphOpaque(h.c, n, h.v, f)) {
                pr.kind = select(KIND_STAMPED, KIND_TERRAIN, solidV(h.v));
                pr.c = h.c;
                pr.n = n;
                pr.v = h.v;
                pr.t = h.t;
                pr.f = f;
                break;
            }
            // A hole in the glyph: on from the next cell.
            let tm = rcBounds(o, d, rcp, st, h.c);
            cur.c = h.c;
            if (tm.x < tm.y && tm.x < tm.z) { cur.axis = 0; cur.t = tm.x; cur.c.x += st.x; }
            else if (tm.y < tm.z) { cur.axis = 1; cur.t = tm.y; cur.c.y += st.y; }
            else { cur.axis = 2; cur.t = tm.z; cur.c.z += st.z; }
        }
    }
    return pr;
}

// The texel a probe met, as the surface output stores it: a texel's shade depends on
// nothing else (but the Facing edge weights, which turn smoothly with the ray).
fn rcKey(pr: Probe) -> vec2<u32> {
    if (pr.kind == KIND_SKY) { return vec2(0u, 7u); }
    let cell = u32(wrapX(pr.c.x)) | (u32(pr.c.y) << 12u) | (u32(wrapZ(pr.c.z)) << 21u);
    return vec2(cell, u32(pr.f.k) | (u32(pr.f.du) << 3u) | (u32(pr.f.dv) << 7u) | (pr.kind << 11u));
}

fn rcShade(pr: Probe) -> Shade {
    var s: Shade;
    s.bands = 0u;
    RC_EMIT = vec3(0.0);
    RC_DEPTH = pr.t * dot(pr.d, cam.fwd.xyz);
    if (pr.kind == KIND_SKY) {
        s.rgb = rcSkyDir(pr.d);
    } else if (pr.kind == KIND_TERRAIN) {
        if (cam.dirY.w < 0.5) { s = rcSolidFace(pr.c, pr.n, pr.v, pr.f, pr.d); }
    } else {
        var rgb = vec3(0.0);
        rcGlyphFace(pr.c, pr.n, pr.v, pr.f, &rgb);
        s.rgb = rgb;
    }
    return s;
}

// --- the passes ------------------------------------------------------------------------------

fn rcSize() -> vec2<u32> { return vec2(u32(cam.origin.w), u32(cam.originX.w)); }

@compute @workgroup_size(8, 8)
fn primary(@builtin(global_invocation_id) gid: vec3<u32>) {
    rcSetup();
    let size = rcSize();
    if (gid.x >= size.x || gid.y >= size.y) { return; }
    let px = vec2<f32>(gid.xy);
    let n = max(i32(cam.dirX.w), 1);
    let pr = rcProbe(px + 0.5);
    // The water pass looks where the walk passed water (not for the n x n reference, which
    // is the terrain's).
    let wet = WATER_ON && n == 1 && (RC_SEEN & BIT_WATER) != 0u;
    let sh = rcShade(pr);
    let emitted = pack4x8unorm(vec4(rcSrgb(RC_EMIT), select(0.0, 1.0, wet)));
    var rgb = sh.rgb;
    var cover = select(1.0, 0.0, pr.kind == KIND_SKY);
    if (n > 1) {
        // The reference: n x n samples everywhere (n odd keeps the centre ray's outputs).
        var sum = vec3(0.0);
        var hits = 0.0;
        for (var j = 0; j < n; j++) {
            for (var i = 0; i < n; i++) {
                if (2 * i + 1 == n && 2 * j + 1 == n) {
                    sum += sh.rgb;
                    hits += cover;
                    continue;
                }
                let sp = rcProbe(px + (vec2(f32(i), f32(j)) + 0.5) / f32(n));
                sum += rcShade(sp).rgb;
                hits += select(1.0, 0.0, sp.kind == KIND_SKY);
            }
        }
        rgb = sum / f32(n * n);
        cover = hits / f32(n * n);
    }
    let p = gid.xy;
    textureStore(outColour, p, vec4(rgb, cover));
    var depth = SKY_DEPTH;
    var prev: vec4<f32>;
    if (pr.kind != KIND_SKY) {
        depth = pr.t * dot(pr.d, cam.fwd.xyz);
        prev = cam.prevVP * vec4(pr.o + pr.d * pr.t, 1.0);
    } else {
        prev = cam.prevVP * vec4(pr.d, 0.0);
    }
    textureStore(outDepth, p, vec4(depth, 0.0, 0.0, 0.0));
    var key = rcKey(pr);
    if (pr.kind == KIND_TERRAIN) { key.y |= (u32(matOf(pr.v)) << 13u) | (sh.bands << 15u); }
    textureStore(outSurface, p, vec4(key, bitcast<u32>(depth), emitted));
    var motion = vec2(0.0);
    if (abs(prev.w) > 1e-6) {
        let ndc = prev.xy / prev.w;
        let was = vec2((ndc.x * 0.5 + 0.5) * f32(size.x), (0.5 - ndc.y * 0.5) * f32(size.y));
        motion = was - (px + 0.5);
    }
    // VRAM: the motion image is one texel unless something asks for it (`set_motion`).
    if (all(p < textureDimensions(outMotion))) { textureStore(outMotion, p, vec4(motion, 0.0, 0.0)); }
}

// The texel key bits that name a texel (not its material and bands).
const KEY_TEXEL = 0x1FFFu;

// How far before the nearest surface its neighbours' centre rays met a refining ray starts,
// voxels: only a thing narrower than a pixel and nearer than that could be missed.
const REFINE_MARGIN = 2.0;

@compute @workgroup_size(64)
fn refine(@builtin(global_invocation_id) gid: vec3<u32>) {
    rcSetup();
    if (gid.x >= refineList.args.w) { return; }
    let packed = refineList.px[gid.x];
    let p = vec2<i32>(vec2(packed & 0xFFFFu, packed >> 16u));
    let size = vec2<i32>(rcSize());
    let px = vec2<f32>(p);
    // The texels the 3x3 neighbourhood's centre rays met and their shades: a sample on one
    // of them is not shaded again. And the nearest of them, where the walks start.
    var keys: array<vec2<u32>, 13>;
    var cols: array<vec3<f32>, 13>;
    var known = 0;
    var nearest = SKY_DEPTH;
    var sum = vec3(0.0);
    var hits = 0.0;
    // On the picture's border the neighbourhood is clamped: the neighbour past it, whose
    // centre ray could be the one that met a near surface, is not there, so the walks
    // start at the camera (a border's few pixels; the rest keep the short walk).
    let border = any(p == vec2(0)) || any(p == size - 1);
    for (var j = -1; j <= 1; j++) {
        for (var i = -1; i <= 1; i++) {
            let q = clamp(p + vec2(i, j), vec2(0), size - 1);
            let surface = textureLoad(centreSurface, q, 0);
            let key = surface.xy;
            let c = textureLoad(centreColour, q, 0).rgb;
            if (i == 0 && j == 0) { sum = c; hits = select(1.0, 0.0, (key.y & 7u) == 7u); }
            if ((key.y & 7u) != 7u) {
                keys[known] = vec2(key.x, key.y & KEY_TEXEL);
                cols[known] = c;
                known++;
                nearest = min(nearest, bitcast<f32>(surface.z));
            }
        }
    }
    for (var j = 0; j < 3; j++) {
        for (var i = 0; i < 3; i++) {
            if (i == 1 && j == 1) { continue; }
            let q = px + (vec2(f32(i), f32(j)) + 0.5) / 3.0;
            var tStart = 0.0;
            if (nearest < SKY_DEPTH && !border) {
                let d = normalize(cam.dir.xyz + q.x * cam.dirX.xyz + q.y * cam.dirY.xyz);
                tStart = max(nearest / max(dot(d, cam.fwd.xyz), 1e-3) - REFINE_MARGIN, 0.0);
            }
            let pr = rcProbeFrom(q, tStart);
            let key = rcKey(pr);
            hits += select(1.0, 0.0, pr.kind == KIND_SKY);
            var found = -1;
            if (pr.kind != KIND_SKY) {
                for (var k = 0; k < known; k++) {
                    if (all(keys[k] == key)) { found = k; }
                }
            }
            if (found >= 0) {
                sum += cols[found];
            } else {
                let c = rcShade(pr).rgb;
                sum += c;
                if (known < 13 && pr.kind != KIND_SKY) {
                    keys[known] = key;
                    cols[known] = c;
                    known++;
                }
            }
        }
    }
    textureStore(refineOut, p, vec4(sum / 9.0, hits / 9.0));
}

// MESH-BAKEOFF (Wrysk 2026-10-20): the free camera's primary visibility rasterised from the
// greedy chunk meshes (`mesh_core/mesher.rs`) instead of ray-marched (`rcore.wgsl`). Each
// sample (multisampled, 1, 4 or 8) stores which face texel it met, and `mesh_shade.wgsl`
// shades those texels with the core's own functions.
//
// The visibility texel (rgba16uint on both rings and tori, a sample):
//   x, y: the cell, x | y << 12 | z << 21 on a ring (x on the ring's first lap), or on a torus
//         (WRAP_Z, TORUS-VIS) x (10b) | y (8b) << 10 | z (10b) << 18 | (slot >> 8) << 28, low and high halves
//   z:    where on the face, 1/256 voxel: along axis (a+1)%3 | along (a+2)%3 << 8 (a: the
//         normal's axis)
//   w:    1 (met terrain; 0 is sky) | k << 1 (the core's face numbering) | 16 (a stamped
//         cell's face, MESH-GLYPHS) | (lap + 128) << 8; on a torus (WRAP_Z) bits 8..15 hold
//         the low 8 bits of the laps' 12-bit slot (`rcLapsOf`) and `cell` bits 28..31 the high 4
// Depth is reversed (1 near, 0 far) for float precision over the long perspective rays.
//
// MESH-GLYPHS: the stamped cells' quads (their face k | 8, `mesher.rs`'s GLYPH_FACE) draw
// with `fsGlyph`, compiled after `voxel.wgsl` and `rcore.wgsl` (the text from GLYPH_PASS on),
// with this file's two groups moved to group 3 so the world can be group 0: a sample is
// kept only where the core's walk would stop on that texel (`rcGlyphOpaque`; the plant
// pass's dry cells and soft marks are open), so a hole shows what lies behind it, as the
// walk's next cell.

struct RasterCam {
    vp: mat4x4<f32>,     // the core's view-projection (`CoreView::view_proj`, z 0..1)
    info: vec4<f32>,     // ring width; visible top; height; depth (voxels)
    opts: vec4<u32>,     // x: the plant pass draws the dry plant cells (bit 0)
    bend: vec4<f32>,     // HORIZON: the focus's x and z, k, the flat radius (`horizon::Bend::row`)
}
@group(0) @binding(0) var<uniform> rc: RasterCam;

// HORIZON: world point `p`'s clip position `c` (`rc.vp` of it) as the bend draws it: the point
// lowered by k max(0, d - flat)^2, d its ground distance from the focus (`horizon::Bend`; a
// view-space bend, the cell is unmoved).
fn msBent(c: vec4<f32>, p: vec3<f32>) -> vec4<f32> {
    let e = max(length(p.xz - rc.bend.xy) - rc.bend.w, 0.0);
    return c - (rc.bend.z * e * e) * rc.vp[1];
}

struct Lap {
    lap: vec4<f32>,      // x: which copy of the ring, whole laps of x; on a torus y: whole laps
                         // of z, z: the pair's slot (`mesh_core::Laps::slot`)
}
@group(1) @binding(0) var<uniform> lapU: Lap;

// The slicer is on: drop the faces of cells at or above the visible top.
override SLICED: bool = false;

struct VOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) @interpolate(perspective, sample) p: vec3<f32>,
    @location(1) @interpolate(flat) k: u32,
}

@vertex
fn vs(@location(0) pos: vec3<f32>, @location(1) k: u32) -> VOut {
    var o: VOut;
    var p = pos + vec3(lapU.lap.x * rc.info.x, 0.0, 0.0);
    if (WRAP_Z) { p.z += lapU.lap.y * rc.info.w; }
    var c = msBent(rc.vp * vec4(p, 1.0), p);
    c.z = c.w - c.z;
    o.pos = c;
    o.p = p;
    o.k = k;
    return o;
}

fn msNormal(k: u32) -> vec3<i32> {
    switch k & 7u {
        case 0u: { return vec3(0, 0, -1); }
        case 1u: { return vec3(0, 1, 0); }
        case 2u: { return vec3(0, 0, 1); }
        case 3u: { return vec3(-1, 0, 0); }
        case 4u: { return vec3(1, 0, 0); }
        default: { return vec3(0, -1, 0); }
    }
}

// The cell a sample's face belongs to (x on its lap), and the axes along the face.
struct MrSample {
    c: vec3<i32>,
    n: vec3<i32>,
    ua: i32,
    va: i32,
}

fn mrSample(i: VOut) -> MrSample {
    var s: MrSample;
    s.n = msNormal(i.k);
    let a = select(select(2, 1, s.n.y != 0), 0, s.n.x != 0);
    s.ua = (a + 1) % 3;
    s.va = (a + 2) % 3;
    let ring = i32(rc.info.x);
    let lap = i32(lapU.lap.x);
    var c = vec3<i32>(floor(i.p));
    c[a] = i32(round(i.p[a])) - select(0, 1, s.n[a] > 0);
    // A sample on a quad's outer edge stays in the quad's cells.
    var lo = vec3(lap * ring, 0, 0);
    var hi = vec3(lap * ring + ring - 1, i32(rc.info.z) - 1, i32(rc.info.w) - 1);
    if (WRAP_Z) {
        let depth = i32(rc.info.w);
        lo.z = i32(lapU.lap.y) * depth;
        hi.z = lo.z + depth - 1;
    }
    s.c = clamp(c, lo, hi);
    return s;
}

fn mrVis(i: VOut, s: MrSample, glyph: bool) -> vec4<u32> {
    let ring = i32(rc.info.x);
    let lap = i32(lapU.lap.x);
    let fu = clamp(i.p[s.ua] - f32(s.c[s.ua]), 0.0, 0.999);
    let fv = clamp(i.p[s.va] - f32(s.c[s.va]), 0.0, 0.999);
    let cx = u32(s.c.x - lap * ring);
    let cy = u32(s.c.y);
    var cell = cx | (cy << 12u) | (u32(s.c.z) << 21u);
    var lapBits = u32(lap + 128) << 8u;
    if (WRAP_Z) {
        let cz = u32(s.c.z - i32(lapU.lap.y) * i32(rc.info.w));
        let slot = u32(lapU.lap.z);
        cell = (cx & 0x3FFu) | ((cy & 0xFFu) << 10u) | ((cz & 0x3FFu) << 18u) | ((slot >> 8u) << 28u);
        lapBits = (slot & 0xFFu) << 8u;
    }
    let at = u32(fu * 256.0) | (u32(fv * 256.0) << 8u);
    return vec4(cell & 0xFFFFu, cell >> 16u, at, 1u | ((i.k & 7u) << 1u) | select(0u, 16u, glyph) | lapBits);
}

@fragment
fn fs(i: VOut) -> @location(0) vec4<u32> {
    let s = mrSample(i);
    if (SLICED && s.c.y >= i32(rc.info.y)) { discard; }
    return mrVis(i, s, false);
}

// GLYPH_PASS (the stamped cells' fragment, compiled after the core's library)

// Whether cell `c` holds a stamped cell's faces (`mesher.rs`'s class: not terrain, a part the
// core draws as a glyph). Whether the walk stops there is `fsGlyph`'s test after.
fn mrGlyphCell(c: vec3<i32>) -> bool {
    if (c.y < 0 || c.y >= H || offZ(c.z)) { return false; }
    let v = at(c.x, c.y, c.z);
    return !solidV(v) && drawnCell(partOf(v));
}

// PIC-VINES: the copy table (`mesh_core/vines.rs`): copy rows (x, y, z, weight << 2: a vine
// copy's place and fade weight in 1/256), then from `rc.opts.y` to `rc.opts.z` a hash of
// coverage rows (x, y, z, slot << 2 | sides: an unwrapped cell that side A (1), side B (2) or
// both of copy `slot`'s meshes cover; -1 never written, -2 removed). A cell may have several.
@group(3) @binding(2) var<storage, read> vineCopies: array<vec4<i32>>;

fn vineRank(px: vec2<f32>) -> u32 {
    // The existing fine pass's complementary 4x4 Bayer shares, in 1/256 units.
    let p = vec2<u32>(px) & vec2u(3u);
    let order = array(0u,8u,2u,10u,12u,4u,14u,6u,3u,11u,1u,9u,15u,7u,13u,5u);
    return order[p.y * 4u + p.x];
}
fn vineSide(px: vec2<f32>, flags: i32) -> u32 {
    let threshold = vineRank(px) * 16u + 8u;
    return select(0u, 1u, threshold < u32(flags >> 2));
}
// The ranks a copy's covering sides hold at its weight: rank n is side B's when 16 n + 8 is
// below the weight (`vines.rs`'s `side_ranks`).
fn vineRanks(weight: i32, sides: u32) -> u32 {
    let sideB = (1u << u32(clamp((weight + 7) / 16, 0, 16))) - 1u;
    return select(0u, sideB ^ 0xffffu, (sides & 1u) != 0u) | select(0u, sideB, (sides & 2u) != 0u);
}
// The hash's first row for a cell (`vines.rs`'s `cell_slot`), `bits` its size's log2.
fn vineSlot(c: vec3<i32>, bits: u32) -> u32 {
    let u = bitcast<vec3<u32>>(c);
    let h = (u.x * 73856093u) ^ (u.y * 19349663u) ^ (u.z * 83492791u);
    return (h * 0x9E3779B1u) >> (32u - bits);
}
fn vineReplaces(c: vec3<i32>, px: vec2<f32>) -> bool {
    let base = rc.opts.y;
    let size = rc.opts.z - rc.opts.y;
    let mask = size - 1u;
    var at = vineSlot(c, countTrailingZeros(size));
    var ranks = 0u;
    for (var probe = 0u; probe < size; probe++) {
        let row = vineCopies[base + at];
        if (row.w == -1) { break; }
        if (row.w >= 0 && all(row.xyz == c)) {
            ranks |= vineRanks(vineCopies[u32(row.w) >> 2u].w >> 2u, u32(row.w) & 3u);
        }
        at = (at + 1u) & mask;
    }
    return (ranks & (1u << vineRank(px))) != 0u;
}

@fragment
fn fsGlyph(i: VOut) -> @location(0) vec4<u32> {
    setWorld();
    TOP = clamp(i32(rc.info.y), 1, H);
    STAMPED = true;
    PLANTS_PASSED = (rc.opts.x & 1u) != 0u;
    var s = mrSample(i);
    if (SLICED && s.c.y >= TOP) { discard; }
    // A sample a rounding error past its quad's edge can name the cell beside it: step back
    // onto the stamped one (as `mesh_shade.wgsl`'s msDecode does for terrain).
    if (!mrGlyphCell(s.c)) {
        var e = vec3(0);
        e[s.ua] = 1;
        var f = vec3(0);
        f[s.va] = 1;
        let fu = i.p[s.ua] - f32(s.c[s.ua]);
        let fv = i.p[s.va] - f32(s.c[s.va]);
        if (fu < 0.05 && mrGlyphCell(s.c - e)) { s.c -= e; }
        else if (fu > 0.95 && mrGlyphCell(s.c + e)) { s.c += e; }
        else if (fv < 0.05 && mrGlyphCell(s.c - f)) { s.c -= f; }
        else if (fv > 0.95 && mrGlyphCell(s.c + f)) { s.c += f; }
        else { discard; }
    }
    // The walk passes a soft mark and a cell the plant pass draws (`rcFirst`), and a hole in
    // the glyph (`rcProbeAt`).
    let v = at(s.c.x, s.c.y, s.c.z);
    if (softMark(v) || rcPassed(v)) { discard; }
    if (rc.opts.z > rc.opts.y && rcVineMark(v) && vineReplaces(s.c, i.pos.xy)) { discard; }
    let face = rcFrame(s.c, s.n, i.p);
    if (!rcGlyphOpaque(s.c, s.n, v, face)) { discard; }
    return mrVis(i, s, true);
}

struct VineVertex {
    @builtin(position) pos: vec4<f32>,
    @location(0) @interpolate(perspective, sample) p: vec3<f32>,
    @location(1) @interpolate(flat) cell: vec3<i32>,
    @location(2) @interpolate(flat) data: vec4<u32>,
}
@vertex
fn vsVine(@location(0) packed: vec2<u32>, @builtin(vertex_index) vertex: u32) -> VineVertex {
    let row = vineCopies[vertex / 12u];
    let q = vec3<u32>(packed.x, packed.x >> 6u, packed.x >> 12u) & vec3u(63u);
    let k = (packed.x >> 18u) & 7u;
    let n = msNormal(k);
    let a = select(select(2, 1, n.y != 0), 0, n.x != 0);
    let cube = 1u << ((packed.x >> 21u) & 3u);
    let uv = array<vec2<u32>, 6>(vec2u(0,0), vec2u(1,0), vec2u(1,1), vec2u(0,0), vec2u(1,1), vec2u(0,1))[vertex % 6u];
    var corner = q;
    corner[a] += select(0u, cube, n[a] > 0);
    corner[(a+1)%3] += select(uv.y,uv.x,n[a] > 0) * cube;
    corner[(a+2)%3] += select(uv.x,uv.y,n[a] > 0) * cube;
    var out: VineVertex;
    out.p = vec3<f32>(row.xyz) + vec3<f32>(corner) * 0.125;
    out.pos = msBent(rc.vp * vec4(out.p,1.0), out.p);
    out.pos.z = out.pos.w - out.pos.z;
    out.cell = row.xyz + vec3<i32>(q / 8u);
    let plane = (corner[a] - select(0u,1u,n[a]>0)) & 7u;
    // VINE-VARY: the tone's four bits (`vine_fine::Tone`'s fourteen; the vis word's 2..15).
    out.data = vec4(k | (plane << 3u), packed.y, (packed.x >> 23u) & 15u, u32(row.w) << 1u | ((vertex / 6u) & 1u));
    return out;
}
@fragment
fn fsVine(i: VineVertex) -> @location(0) vec4<u32> {
    setWorld();
    if ((SLICED && i.cell.y >= i32(rc.info.y)) || vineSide(i.pos.xy,i32(i.data.w >> 1u)) != (i.data.w & 1u)) { discard; }
    let n = msNormal(i.data.x & 7u);
    let a = select(select(2, 1, n.y != 0), 0, n.x != 0);
    var sample: MrSample;
    sample.c = i.cell; sample.n = n; sample.ua = (a+1)%3; sample.va = (a+2)%3;
    let delta = vec3<i32>(vec3<u32>(i.data.y, i.data.y >> 3u, i.data.y >> 6u) & vec3u(7u));
    let pick = i.cell + ((delta ^ vec3(4)) - vec3(4));
    if (!rcVineMark(at(pick.x,pick.y,pick.z))) { discard; }
    var v: VOut;
    v.p = i.p; v.k = i.data.x & 7u;
    var vis = mrVis(v,sample,false);
    let uv = vec2<u32>(vis.z & 255u, vis.z >> 8u);
    let plane = i.data.x >> 3u;
    vis.z = select(32768u | i.data.y | (plane << 9u) | ((uv.x >> 6u) << 12u) | ((uv.y >> 7u) << 14u),
                   plane | ((uv.x >> 2u) << 3u) | ((uv.y >> 2u) << 9u), i.data.y == 0u);
    vis.w |= (2u + i.data.z) << 4u;
    return vis;
}

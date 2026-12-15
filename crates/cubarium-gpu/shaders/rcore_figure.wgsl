// RC-LIFE: the animals in the render core, today's figures (`figure.vert.wgsl`,
// `figure.frag.wgsl`, `composite.frag.wgsl`) rastered from the free camera.
//
// **Layers.** Every model voxel a cube, posed as today's tile pass poses it (the sleep and
// idle settle and breath, the rig's bones), turned by its tile's axes, at its tile's place
// round the ring on each lap the view sees (`pc.k.z`). Its visible faces go into one of two
// multisampled layers (colour, figure, depth), tile A's into the first and a cross-fade's tile
// B into the second, each z-tested within itself. A fragment behind the occluder (the core's
// depth, or the nearest plant in front of it) is dropped: terrain and plants hide an animal.
//
// **Shade.** Each face is shaded per face texel, S x S a face as the core shades terrain:
// the stamped animal glyph's tone, the AO crease of the model's open plane, and the light
// at the texel's centre (`rcSun` with the figures' own sun map, the sky plane, the canopy
// and the glow), the rim and lip tones toward the cap's light, as `figure.frag.wgsl`. A cap
// takes the glyph's cap rows down its S texel rows (as the core's stamped cells do).
//
// **Composite.** Per sample: where both tiles of one figure cover it, their colours mixed by
// tile B's weight; where one covers it, that one by its weight (the cross-fade); then the
// birth/death fade and the highlight toward white. The samples' mean goes over the core's
// colour, premultiplied (its alpha, the share that met something, rises by the cover); a
// pixel at least half covered names its figure in the surface output (kind 3, x its frame
// index, its view depth, and its emitters' glow for the bloom).

struct Pal {
    base: vec4<f32>,
    emit: vec4<f32>,
}
@group(1) @binding(3) var<storage, read> pal: array<Pal>;

@group(3) @binding(16) var figOccluder: texture_2d<f32>;
@group(3) @binding(17) var<storage, read> figCubeSun: array<f32>;
@group(3) @binding(18) var<storage, read_write> figCubeSunOut: array<f32>;
// One row per workgroup: tile, first model cell, cell count, first answer.
@group(3) @binding(19) var<storage, read> figCubeJobs: array<vec4<u32>>;
override FIG_CACHED_SUN: bool = false;

const FIG_N_FRAGS = 36u;
const FIG_N_SUNS = 37u;
const FIG_N_CUBE_SUNS = 38u;
var<private> figSuns: u32;

struct FigV {
    @builtin(position) position: vec4<f32>,
    @location(0) vWorld: vec3<f32>,
    // Across the face 0..1, and down it from its top edge (a side) or its far edge (a cap).
    @location(1) @interpolate(perspective, centroid) vFace: vec2<f32>,
    // The palette entry, glyph, its top's lip open, local face + crease masks (`figure.vert`).
    @location(2) @interpolate(flat) vInfo: vec4<i32>,
    // The face's point at vFace (0, 0) and its edges along vFace x and y, world voxels.
    @location(3) @interpolate(flat) vO: vec3<f32>,
    @location(4) @interpolate(flat) vU: vec3<f32>,
    @location(5) @interpolate(flat) vV: vec3<f32>,
    @location(6) @interpolate(flat) vN: vec3<f32>,
    // From a side's top edge half a texel in under the cap; the tile's up axis.
    @location(7) @interpolate(flat) vRimIn: vec3<f32>,
    @location(8) @interpolate(flat) vUp: vec3<f32>,
    @location(9) @interpolate(flat) vFig: u32,
    @location(10) @interpolate(flat) vCube: u32,
}

fn figCull() -> FigV {
    var out: FigV;
    out.position = vec4(2.0, -2.0, 2.0, 1.0);
    out.vWorld = vec3(0.0);
    out.vFace = vec2(0.0);
    out.vInfo = vec4(0);
    out.vO = vec3(0.0);
    out.vU = vec3(0.0);
    out.vV = vec3(0.0);
    out.vN = vec3(0.0, 1.0, 0.0);
    out.vRimIn = vec3(0.0);
    out.vUp = vec3(0.0, 1.0, 0.0);
    out.vFig = 0u;
    out.vCube = 0u;
    return out;
}

// Corner `ab` of face `face` of the cell at `c` (its y span y0..y1), posed and placed.
fn figPoint(t: Tile, row: i32, base: vec3<f32>, c: vec3<f32>, y0: f32, y1: f32, face: i32, ab: vec2<f32>) -> vec3<f32> {
    let unit = FACE_O[face] + ab.x * FACE_U[face] + ab.y * FACE_V[face];
    let local = vec3(c.x - 0.5 + unit.x, mix(y0, y1, unit.y), c.z - 0.5 + unit.z);
    let posed = bonePose(row, local);
    return base + t.ax.xyz * posed.x + t.ay.xyz * posed.y + t.az.xyz * posed.z;
}

fn figDir(t: Tile, row: i32, v: vec3<f32>) -> vec3<f32> {
    var l = v;
    if (row >= 0) { l = boneTurn(row, v); }
    return t.ax.xyz * l.x + t.ay.xyz * l.y + t.az.xyz * l.z;
}

fn figSpan(t: Tile, cell: vec4<u32>) -> vec2<f32> {
    let cls = i32(cell.y & 7u);
    let head = (cell.y & 8u) != 0u;
    // The pose, as `figure.vert.wgsl`.
    let settle = select(t.ax.w, t.az.w, head);
    let breath = select(t.ay.w, t.depth.z, head);
    let y = f32(sbyte(cell.x, 8u));
    var y0 = y;
    var y1 = y + 1.0;
    if (cls == 1 || cls == 2) {
        y0 -= settle;
        y1 -= settle + select(0.0, breath, cls == 2);
    } else if (cls == 3 || cls == 4) {
        let d = f32(cls - 2);
        y1 = max(y0, min(y1, y + d - settle));
    }
    return vec2(y0, y1);
}

fn figCellPoint(cell: vec4<u32>) -> vec3<f32> {
    return vec3(f32(sbyte(cell.x, 0u)), f32(sbyte(cell.x, 8u)), f32(sbyte(cell.x, 16u)));
}

fn figBase(t: Tile, lap: vec2<i32>) -> vec3<f32> {
    // Round the ring: the anchor on the first lap, then this draw's lap.
    let W = life.k.x;
    var base = t.pos.xyz + vec3(f32(lap.x) * W - W * floor(t.pos.x / W), 0.0, 0.0);
    // WRAP-RENDER: on a torus round z too, this draw's lap in z in `k.w`.
    if (WRAP_Z) {
        let Dz = f32(u.extent.z);
        base.z += f32(lap.y) * Dz - Dz * floor(t.pos.z / Dz);
    }
    return base;
}

@vertex
fn rcFigVert(@builtin(instance_index) instanceIndex: u32, @builtin(vertex_index) vertexIndex: u32) -> FigV {
    let vertex = i32(vertexIndex);
    let t = tiles[pc.k.x];
    let cell = vox[i32(instanceIndex)];
    let face = vertex / 6;
    let ab = CORNER[vertex % 6];
    let open = (cell.y >> 4u) & 63u;
    let glyph = i32((cell.y >> 10u) & 15u);
    let row = boneRow(t, cell.y);
    if ((open & (1u << u32(face))) == 0u) { return figCull(); }
    let n = normalize(figDir(t, row, FACE_N[face]));
    let c = figCellPoint(cell);
    let span = figSpan(t, cell);
    let y0 = span.x;
    let y1 = span.y;
    let base = figBase(t, pc.k.zw);
    let o = figPoint(t, row, base, c, y0, y1, face, vec2(0.0, 1.0));
    let pu = figPoint(t, row, base, c, y0, y1, face, vec2(1.0, 1.0)) - o;
    let pv = figPoint(t, row, base, c, y0, y1, face, vec2(0.0, 0.0)) - o;
    if (!lifeFacing(n, o + 0.5 * (pu + pv))) { return figCull(); }
    let q = figPoint(t, row, base, c, y0, y1, face, ab);
    var out: FigV;
    out.position = lifeProject(q);
    out.vWorld = q;
    out.vFace = vec2(ab.x, 1.0 - ab.y);
    out.vInfo = vec4(t.orig.z + i32(cell.x >> 24u), glyph, i32((cell.y >> 20u) & 1u),
        face | i32(((cell[2 + face / 4] >> (8u * u32(face % 4))) & 255u) << 3u) | i32((cell.z >> 24u) << 11u));
    out.vO = o;
    out.vU = pu;
    out.vV = pv;
    out.vN = n;
    out.vRimIn = figDir(t, row, -FACE_N[face] * (0.5 / f32(u.geom.x)));
    out.vUp = t.ay.xyz;
    out.vFig = u32(pc.k.y);
    out.vCube = u32(pc.atlas.z) + instanceIndex - u32(t.orig.w);
    return out;
}

// A posed cube's top-centre sample, lifted as for a cap fragment. Instances of that
// cube on other laps share this answer. The face's other light terms still vary per texel.
@compute @workgroup_size(64)
fn rcFigCubeSun(@builtin(workgroup_id) block: vec3<u32>, @builtin(num_workgroups) grid: vec3<u32>,
    @builtin(local_invocation_index) lane: u32) {
    let jobIndex = block.x + block.y * grid.x;
    if (jobIndex >= arrayLength(&figCubeJobs)) { return; }
    let job = figCubeJobs[jobIndex];
    if (lane >= job.z) { return; }
    let t = tiles[job.x];
    let cell = vox[job.y + lane];
    let row = boneRow(t, cell.y);
    let span = figSpan(t, cell);
    let p = figPoint(t, row, figBase(t, vec2(0)), figCellPoint(cell), span.x, span.y, 3, vec2(0.5));
    let n = normalize(figDir(t, row, FACE_N[3]));
    rcSetup();
    var sun = 1.0;
    if (SHADOWS && u.sunK.y > 0.0) {
        sun = rcSun(p + n * 0.01, vec3<i32>(floor(p + n * 0.5)));
        if (figCount.on != 0u) { atomicAdd(&figCount.n[FIG_N_CUBE_SUNS], 1u); }
    }
    figCubeSunOut[job.w + lane] = sun;
}

// `figure.frag.wgsl`'s `litFace` over the core's sun march and sky plane (the slicer's cut
// open): the light a face with normal n gets at world point p.
fn rcFigLit(base: vec3<f32>, p: vec3<f32>, n: vec3<f32>, ao: f32, cubeSun: f32) -> vec3<f32> {
    let c = vec3<i32>(floor(p + n * 0.5));
    let ndl = max(dot(n, u.sunK.xyz), 0.0);
    var sun = 0.0;
    if (ndl > 0.0 && u.sunK.y > 0.0) {
        sun = cubeSun;
        if (!FIG_CACHED_SUN) {
            if (SHADOWS) { figSuns += 1u; }
            sun = rcSun(p + n * 0.01, c);
        }
    }
    let a = rcSky(c) * ao * canopyAt(c.x, c.z, i32(floor(p.y - n.y * 0.01)));
    return litBy(base, a, sun, ndl, glowAt(p + n * 0.5));
}

@fragment
fn rcFigFrag(f: FigV) -> FigOut {
    return rcFigShade(f, -1.0);
}

@fragment
fn rcFigFragCount(f: FigV) -> FigOut {
    atomicAdd(&figCount.n[FIG_N_FRAGS], 1u);
    let out = rcFigShade(f, -1.0);
    if (figSuns != 0u) { atomicAdd(&figCount.n[FIG_N_SUNS], figSuns); }
    return out;
}

@fragment
fn rcFigCachedFrag(f: FigV) -> FigOut {
    return rcFigShade(f, figCubeSun[f.vCube]);
}

@fragment
fn rcFigCachedFragCount(f: FigV) -> FigOut {
    atomicAdd(&figCount.n[FIG_N_FRAGS], 1u);
    return rcFigShade(f, figCubeSun[f.vCube]);
}

// The glyph texel a fragment lies on: its pigment and its tone (63: a hole).
fn rcFigTexel(f: FigV) -> vec2<i32> {
    let face = f.vInfo.w & 7;
    let top = face == 3 || face == 2;
    let du = clamp(i32(floor(f.vFace.x * f32(S))), 0, S - 1);
    let dv = clamp(i32(floor(f.vFace.y * f32(S))), 0, S - 1);
    let glyph = f.vInfo.y;
    let stampGlyph = select(glyph, 1, glyph == 0);
    let q = glyphTexel(ANIMAL_INTERIM, stampGlyph, du, select(dv, S + min(dv * RISE / S, RISE - 1), top));
    return vec2(select(i32(q & 3u), 0, glyph == 0), i32(q >> 2u));
}

// SENSOR: a body cube is an animal's: its texel kept for the sensor view (a hole is none).
fn rcFigSensor(f: FigV, px: vec2<i32>, hidden: bool) {
    if (lifeSensorOn()) {
        let texel = rcFigTexel(f);
        if (texel.y != 63) {
            lifeSensorRecord(px, lifeDepth(f.vWorld), f.vFig + 1u, pal[f.vInfo.x + texel.x].base.rgb, f.vN, hidden);
        }
    }
}

fn rcFigShade(f: FigV, cubeSun: f32) -> FigOut {
    rcSetup();
    // LAYER-B-RECT: a layer drawn with its texel (0, 0) at screen pixel `pc.atlas.xy`.
    let px = vec2<i32>(f.position.xy) + vec2<i32>(pc.atlas.xy);
    let hidden = lifeFigureHidden(textureLoad(figOccluder, px, 0).rg, px, lifeDepth(f.vWorld));
    if (hidden) { rcFigSensor(f, px, true); discard; }
    let face = f.vInfo.w & 7;
    let top = face == 3 || face == 2;
    let du = clamp(i32(floor(f.vFace.x * f32(S))), 0, S - 1);
    let dv = clamp(i32(floor(f.vFace.y * f32(S))), 0, S - 1);
    let texel = rcFigTexel(f);
    let pigment = texel.x;
    let tone = texel.y;
    if (tone == 63) { discard; }
    rcFigSensor(f, px, false);
    let fu = (f32(du) + 0.5) / f32(S);
    let fv = (f32(dv) + 0.5) / f32(S);
    let p = f.vO + fu * f.vU + fv * f.vV;
    let n = normalize(f.vN);
    let size = vec2(S, S);
    let ao = modelCrease((u32(f.vInfo.w) >> 3u) & 255u, du, dv, size);
    // The cap's texel nearest this side's top edge, at this column (`figure.vert`'s rim).
    let rim = FACE_O[face] + fu * FACE_U[face] + FACE_V[face] - FACE_N[face] * (0.5 / f32(S));
    let capTexel = clamp(vec2<i32>(floor(vec2(rim.x, 1.0 - rim.z) * f32(S))), vec2(0), vec2(S - 1));
    let capAo = modelCrease((u32(f.vInfo.w) >> 11u) & 255u, capTexel.x, capTexel.y, size);
    let rimWorld = f.vO + fu * f.vU + f.vRimIn;
    let entry = f.vInfo.x;
    let pe = pal[entry + pigment];
    let base = pe.base.rgb;
    RC_DEPTH = lifeDepth(p);
    let hz = rcHaze(p.z);
    var colour: vec3f;
    var emit = vec4(0.0);
    // GLOW-EDGE: an emitting texel is its lit body plus its glow (`rcGlyphFace`).
    var glow = vec3(0.0);
    if ((pe.base.w > 0.5 || tone == TONE_EMIT) && any(pe.emit.rgb > vec3(0.0))) {
        glow = pe.emit.rgb;
        emit = vec4(rcEmitted(hazed(glow, hz), hz), 1.0);
    }
    colour = hazed(rcFigBody(f, base, p, n, ao, rimWorld, capAo, tone, top, cubeSun) + glow, hz);
    return lifeFigSample(f.vFig + 1u, colour, emit);
}

fn rcFigBody(f: FigV, pigment: vec3<f32>, p: vec3<f32>, n: vec3<f32>, ao: f32, rimWorld: vec3<f32>, capAo: f32, tone: i32, top: bool, cubeSun: f32) -> vec3<f32> {
    var base = pigment;
    let up = f.vUp;
    var c: vec3<f32>;
    if (top) {
        c = rcFigLit(base, p, n, ao, cubeSun);
        if (tone == 1) {
            c *= u.plantA.w;
        } else if (tone >= 32 && tone <= 47) {
            let gain = 0.5 + f32(tone & 15) / 16.0;
            c = mix(c, c / u.plantA.x * gain, u.shadeB.y);
        }
    } else if (tone == 3) {
        c = rcFigLit(base, rimWorld, up, capAo, cubeSun);
    } else {
        if (tone == 1) {
            base *= u.shadeB.x;
        } else if (tone == 4 || tone == 5) {
            base = mix(base, pal[f.vInfo.x].base.rgb, u.plantB.x);
            if (tone == 5) { base *= u.plantA.w; }
        } else if (tone >= 16 && tone <= 31) {
            base *= 0.5 + f32(tone & 15) / 16.0;
        }
        c = rcFigLit(base, p, n, ao, cubeSun);
        if (tone == 2 && f.vInfo.z != 0) {
            c = mix(c, rcFigLit(base, rimWorld, up, capAo, cubeSun), u.plantA.z);
        }
    }
    return c;
}

// --- the composite ------------------------------------------------------------------------

const FIG_SAMPLES = 4;

@group(3) @binding(20) var layerAColour: texture_multisampled_2d<f32>;
@group(3) @binding(21) var layerAFig: texture_multisampled_2d<u32>;
@group(3) @binding(22) var layerADepth: texture_depth_multisampled_2d;
@group(3) @binding(23) var layerBColour: texture_multisampled_2d<f32>;
@group(3) @binding(24) var layerBFig: texture_multisampled_2d<u32>;
@group(3) @binding(25) var layerBDepth: texture_depth_multisampled_2d;
@group(3) @binding(26) var figSurface: texture_storage_2d<rgba32uint, write>;
@group(3) @binding(27) var layerAEmit: texture_multisampled_2d<f32>;
@group(3) @binding(28) var layerBEmit: texture_multisampled_2d<f32>;

// `pc.k.x`: whether any figure drew tile B this frame; `pc.k.yz` (LAYER-B-RECT): the screen
// pixel layer B's texel (0, 0) stands for. `pc.k.w` enables A at `pc.atlas.xy`.
// Outside either layer no pixel had a fragment; do not read outside its rect.
struct FigCoverage { @location(0) colour: vec4f, @location(1) touched: f32 }
fn figComposite(fragCoord: vec4f) -> FigCoverage {
    let px = vec2<i32>(fragCoord.xy);
    let pa = px - vec2<i32>(pc.atlas.xy);
    let useA = pc.k.w != 0 && all(pa >= vec2(0)) && all(pa < vec2<i32>(textureDimensions(layerAFig)));
    let pb = px - pc.k.yz;
    let useB = pc.k.x != 0 && all(pb >= vec2(0)) && all(pb < vec2<i32>(textureDimensions(layerBFig)));
    var sum = vec4(0.0);
    var emit = vec3(0.0);
    var nearest = 2.0;
    var nearFig = 0u;
    // R8Unorm coverage: clear = terrain, half = meadow, one = other figure.
    // A mixed footprint containing an animal still takes the animal rule.
    var coverage = 0.5;
    for (var s = 0; s < FIG_SAMPLES; s++) {
        var ia = 0u;
        if (useA) { ia = textureLoad(layerAFig, pa, s).r; }
        var ib = 0u;
        if (useB) { ib = textureLoad(layerBFig, pb, s).r; }
        if (ia == 0u && ib == 0u) { continue; }
        var za = 2.0;
        var zb = 2.0;
        var ca: vec4f;
        var cb: vec4f;
        if (ia != 0u) {
            za = textureLoad(layerADepth, pa, s);
            ca = textureLoad(layerAColour, pa, s);
            ia = lifeFigId(ia, ca.a);
        }
        if (ib != 0u) {
            zb = textureLoad(layerBDepth, pb, s);
            cb = textureLoad(layerBColour, pb, s);
            ib = lifeFigId(ib, cb.a);
        }
        var col: vec3<f32>;
        var em: vec3<f32>;
        var a: f32;
        var id: u32;
        var z: f32;
        if (ia != 0u && ia == ib) {
            let wb = clamp(figs[ia - 1u].anchor.z, 0.0, 1.0);
            col = mix(ca.rgb, cb.rgb, wb);
            em = mix(textureLoad(layerAEmit, pa, s).rgb, textureLoad(layerBEmit, pb, s).rgb, wb);
            a = 1.0;
            id = ia;
            z = min(za, zb);
        } else if (ia != 0u && za <= zb) {
            let wb = clamp(figs[ia - 1u].anchor.z, 0.0, 1.0);
            col = ca.rgb * (1.0 - wb);
            em = textureLoad(layerAEmit, pa, s).rgb * (1.0 - wb);
            a = 1.0 - wb;
            id = ia;
            z = za;
        } else {
            let wb = clamp(figs[ib - 1u].anchor.z, 0.0, 1.0);
            col = cb.rgb * wb;
            em = textureLoad(layerBEmit, pb, s).rgb * wb;
            a = wb;
            id = ib;
            z = zb;
        }
        let g = figs[id - 1u];
        let fade = clamp(g.anchor.w, 0.0, 1.0);
        if (a*fade > 0.0 && g.tiles.w == 0) { coverage = 1.0; }
        col *= fade;
        em *= fade;
        a *= fade;
        col = mix(col, vec3(a), clamp(g.k.x, 0.0, 1.0));
        sum += vec4(col, a);
        emit += em;
        if (a > 0.0 && z < nearest) {
            nearest = z;
            nearFig = id;
        }
    }
    let out = sum / f32(FIG_SAMPLES);
    if (out.a <= 0.0) { discard; }
    if (out.a >= 0.5 && nearFig != 0u) {
        let frame = u32(figs[nearFig - 1u].tiles.z);
        textureStore(figSurface, px, vec4(frame, 3u << 11u, bitcast<u32>(lifeLinear(nearest)),
            pack4x8unorm(vec4(rcSrgb(emit / f32(FIG_SAMPLES)), 0.0))));
    }
    return FigCoverage(out, coverage);
}

@fragment
fn rcFigComposite(@builtin(position) pos: vec4f) -> @location(0) vec4f {
    return figComposite(pos).colour;
}

@fragment
fn rcFigCoverage(@builtin(position) pos: vec4f) -> FigCoverage {
    // figComposite discards zero coverage. Even one surviving MSAA sample colours history.
    return figComposite(pos);
}

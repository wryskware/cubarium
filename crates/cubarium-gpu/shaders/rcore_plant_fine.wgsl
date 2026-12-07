// FINE-PLANTS-3: a grown plant's samples in the plant pass (`rcore_fine.wgsl`'s
// `rcFinePlantVis` writes them into the plant layer beside the coarse cells' samples). The shade
// and its jobs read the sample's entry and face back from the fine pass's buffers (group 3,
// bindings 40-42: its faces, entries and palette) and light the face at its middle, once a
// face as a coarse texel is lit once: the fine pass's own light (`rcore_fine.wgsl`'s `fineLit`,
// asked one world voxel out), its palette colour and glow, FINE-PLANTS-4: every state of its
// change chain mixed by its weight, and the face's crease (its 4 x 4 grid of edge darkening) at
// the sample's place on it (`rcFinePlantVis` puts it in the depth word). Composed after
// `rcore_plant.wgsl`.

struct PfEntry {
    pos: vec4<f32>,
    ax: vec4<f32>,
    ay: vec4<f32>,
    az: vec4<f32>,
    origin: vec4<f32>,
    sway: vec4<f32>,
    k: vec4<i32>,
    sunCast: vec4<f32>,
    grown: array<vec4<u32>, 11>,
    face: vec4<u32>,
}

struct PfPal {
    base: vec4<f32>,
    emit: vec4<f32>,
}

@group(3) @binding(40) var<storage, read> pfFaces: array<vec2<u32>>;
@group(3) @binding(41) var<storage, read> pfEntries: array<PfEntry>;
@group(3) @binding(42) var<storage, read> pfPal: array<PfPal>;

// `figure.wgsl`'s face tables, as `rcore_fine.wgsl`'s.
const PF_O = array(vec3(0.0, 0.0, 1.0), vec3(1.0, 0.0, 0.0), vec3(0.0, 0.0, 1.0), vec3(0.0, 1.0, 0.0), vec3(0.0, 0.0, 0.0), vec3(1.0, 0.0, 1.0));
const PF_U = array(vec3(0.0, 0.0, -1.0), vec3(0.0, 0.0, 1.0), vec3(1.0, 0.0, 0.0), vec3(1.0, 0.0, 0.0), vec3(1.0, 0.0, 0.0), vec3(-1.0, 0.0, 0.0));
const PF_V = array(vec3(0.0, 1.0, 0.0), vec3(0.0, 1.0, 0.0), vec3(0.0, 0.0, -1.0), vec3(0.0, 0.0, 1.0), vec3(0.0, 1.0, 0.0), vec3(0.0, 1.0, 0.0));
const PF_N = array(vec3(-1.0, 0.0, 0.0), vec3(1.0, 0.0, 0.0), vec3(0.0, -1.0, 0.0), vec3(0.0, 1.0, 0.0), vec3(0.0, 0.0, -1.0), vec3(0.0, 0.0, 1.0));
// `rcore_fine.wgsl`'s FINE_LIFT.
const PF_LIFT = 1.0;

// Whether a sample's texel bits name a grown plant's face (6 or 7 in the face bits).
fn plantIsFine(texel: u32) -> bool {
    return (texel & 7u) >= 6u;
}

struct PfFace {
    mid: vec3<f32>,   // the face's middle in the world, swayed
    n: vec3<f32>,
    cell: vec3<f32>,  // its voxel's middle, unswayed (the world voxel it lies in)
    slot: u32,        // the plant's slot (its tips, its pick)
    entry: u32,
    tuple: i32,       // FINE-PLANTS-4: its colour tuple (a row a model state, a look)
    crease: u32,      // its crease mask (`modelCrease`)
    glow: f32,
    ok: bool,
}

// The face sample (`cell1`, `texel`) names (`rcore_fine.wgsl`'s `finePlantSample`).
fn plantFineFace(cell1: u32, texel: u32) -> PfFace {
    var out: PfFace;
    out.ok = false;
    let face = ((texel & 7u) - 6u) | (((texel >> 3u) & 255u) << 1u) | ((cell1 & 1023u) << 9u);
    let ei = cell1 >> 10u;
    // One exit (the RTX 3070's rule 1, `rtx3070_rules.rs`): a struct-returning callee
    // returns once, so a sample naming no face falls through with `ok` false.
    let e = pfEntries[min(ei, arrayLength(&pfEntries) - 1u)];
    let fi = e.face.x + face;
    let w = pfFaces[min(fi, arrayLength(&pfFaces) - 1u)];
    let k = i32((w.x >> 27u) & 7u);
    if (ei < arrayLength(&pfEntries) && fi < arrayLength(&pfFaces) && k <= 5) {
        let c = vec3(f32(w.x & 511u), f32((w.x >> 9u) & 511u), f32((w.x >> 18u) & 511u));
        let size = e.pos.w;
        let base = e.origin.xyz;
        var shift = vec3(0.0);
        if (e.sway.z > 0.5) {
            let h = e.origin.y + (c.y + 0.5) * size - 0.5;
            let share = pow(clamp(h / max(e.sway.w, 1e-3), 0.0, 1.0), max(e.sway.y, 0.0));
            shift.x = tips[u32(e.sway.x)] * share;
        }
        let ml = base + (c + PF_O[k] + 0.5 * (PF_U[k] + PF_V[k])) * size;
        let vm = base + (c + 0.5) * size;
        out.mid = e.pos.xyz + e.ax.xyz * ml.x + e.ay.xyz * ml.y + e.az.xyz * ml.z + shift;
        out.cell = e.pos.xyz + e.ax.xyz * vm.x + e.ay.xyz * vm.y + e.az.xyz * vm.z;
        let n = PF_N[k];
        out.n = normalize(e.ax.xyz * n.x + e.ay.xyz * n.y + e.az.xyz * n.z);
        out.slot = u32(e.sway.x);
        out.entry = ei;
        out.tuple = i32(w.y & 4095u);
        out.crease = (w.y >> 18u) & 255u;
        out.glow = 1.0 - f32(e.grown[0].w >> 16u) / 65535.0;
        out.ok = true;
    }
    return out;
}

// `rcore_fine.wgsl`'s `fineLit`.
fn plantFineLit(base: vec3<f32>, p: vec3<f32>, n: vec3<f32>, ao: f32) -> vec3<f32> {
    let c = vec3<i32>(floor(p + n * PF_LIFT));
    let ndl = max(dot(n, u.sunK.xyz), 0.0);
    var sun = 0.0;
    if (ndl > 0.0 && u.sunK.y > 0.0) {
        RC_FINE_SHIFT = n * (select(rxF(21), 0.0, rcExtra[24] != 0u) - PF_LIFT);
        sun = rcSun(p + n * PF_LIFT, c);
        RC_FINE_SHIFT = vec3(0.0);
    }
    let a = rcSky(c) * ao * canopyAt(c.x, c.z, i32(floor(p.y - n.y * 0.01)));
    return litBy(base, a, sun, ndl, glowAt(p + n * 0.5));
}

// A grown plant's face lit (`plantTexelShade` for a fine sample): its colour into `rgb`, the
// glow it sends the bloom in `RC_EMIT`; false where the sample names nothing. FINE-PLANTS-4: each
// state of its change chain gives its row of the face's tuple (`rcore_fine.wgsl`'s `fineShade`:
// a glowing row its glow unlit, times the candle; the rest lit), mixed by the states' weights;
// the lit rows' colours are mixed before they are lit once (the light is affine in the colour).
// The crease darkens the face at the sample's place on it (bits 3-6 of `depth`'s word).
fn plantFineShade(cell1: u32, texel: u32, depth: f32, rgb: ptr<function, vec3<f32>>) -> bool {
    RC_EMIT = vec3(0.0);
    let f = plantFineFace(cell1, texel);
    if (!f.ok) { return false; }
    RC_DEPTH = depth;
    let hz = rcHaze(f.mid.z);
    let e = pfEntries[f.entry];
    var g = e.grown;
    let n = clamp((g[0].x >> 4u) & 15u, 1u, 4u);
    let stride = i32(clamp((g[0].x >> 8u) & 15u, 1u, 4u));
    let rows = arrayLength(&pfPal);
    var lit = vec3(0.0);
    var litW = 0.0;
    var colour = vec3(0.0);
    var emit = vec3(0.0);
    var found = false;
    for (var k = 0u; k < n; k++) {
        let st = g[3u + k];
        let w = select(bitcast<f32>(st.y), 1.0, n == 1u);
        let row = bitcast<i32>(st.z) + stride * f.tuple + i32(min(st.w, 3u));
        if (w <= 0.0 || row < 0 || u32(row) >= rows) { continue; }
        found = true;
        let pe = pfPal[row];
        if (pe.base.w > 0.5 && any(pe.emit.rgb > vec3(0.0))) {
            let drawn = hazed(pe.emit.rgb * f.glow, hz);
            colour += w * drawn;
            emit += w * rcEmitted(drawn, hz);
        } else {
            lit += w * pe.base.rgb;
            litW += w;
        }
    }
    if (!found) { return false; }
    if (litW > 0.0) {
        let word = bitcast<u32>(depth);
        let du = i32((word >> 3u) & 3u);
        let dv = i32((word >> 5u) & 3u);
        let ao = modelCrease(f.crease, du, dv, vec2(4, 4));
        colour += litW * hazed(plantFineLit(lit / litW, f.mid, f.n, ao), hz);
    }
    *rgb = colour;
    RC_EMIT = emit;
    return true;
}

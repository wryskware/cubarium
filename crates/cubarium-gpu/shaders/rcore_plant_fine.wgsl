// FINE-PLANTS-3: a grown plant's samples in the plant pass (`rcore_fine.wgsl`'s
// `rcFinePlantVis` writes them into the plant layer beside the coarse cells' samples). The shade
// and its jobs read the sample's entry and face back from the fine pass's buffers (group 3,
// bindings 40-42: its faces, entries and palette) and light the face at its middle, once a
// face as a coarse texel is lit once: the fine pass's own light (`rcore_fine.wgsl`'s `fineLit`,
// asked one world voxel out), its palette colour and glow, FINE-PLANTS-4: every state of its
// change chain mixed by its weight, and the face's crease (its 4 x 4 grid of edge darkening) at
// the sample's place on it (`rcFinePlantVis` puts it in the depth word). Composed after
// `rcore_plant.wgsl`.

// FINE-PLANTS-6: the fine pass's arena (`fine.rs`'s `entry_slots`), one binding so the plant
// jobs and shade stay within the shared device's 13 storage buffers a stage: the frame's
// dimming words first (one per possible plant entry), then FineEntry records, then the models'
// faces (two to a vec4) and palette rows (two vec4s each: base, emit), at their absolute slots.
@group(3) @binding(40) var<storage, read> pfArena: array<vec4<u32>>;
const PF_ENTRY_WORDS = 20u;
const PF_MAX_ENTRIES = 16384u; // `fine.rs`'s PLANT_ENTRIES: a sample keeps 14 bits of its entry
// `FineEntry`'s vec4s: its place (pos, ax, ay, az, origin), sway, then `grown` from PF_GROWN,
// then `face`.
const PF_GROWN = 8u;
const PF_FACE = 19u;

fn pfWord(i: u32) -> vec4<u32> {
    return pfArena[min(i, arrayLength(&pfArena) - 1u)];
}
// Entry `ei`'s vec4 `k`.
fn pfEntry(ei: u32, k: u32) -> vec4<u32> {
    return pfWord(PF_MAX_ENTRIES / 4u + ei * PF_ENTRY_WORDS + k);
}
fn pfEntryF(ei: u32, k: u32) -> vec4<f32> {
    return bitcast<vec4<f32>>(pfEntry(ei, k));
}
// Face `fi` (its slot).
fn pfFace(fi: u32) -> vec2<u32> {
    let w = pfWord(fi / 2u);
    return select(w.xy, w.zw, (fi & 1u) == 1u);
}
// Palette row `r`'s base (rgb, 1 where it glows) and glow.
fn pfPalBase(r: u32) -> vec4<f32> {
    return bitcast<vec4<f32>>(pfWord(2u * r));
}
fn pfPalEmit(r: u32) -> vec3<f32> {
    return bitcast<vec4<f32>>(pfWord(2u * r + 1u)).rgb;
}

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
    let e = min(ei, PF_MAX_ENTRIES - 1u);
    let fi = pfEntry(e, PF_FACE).x + face;
    let w = pfFace(fi);
    let k = i32((w.x >> 27u) & 7u);
    if (ei < PF_MAX_ENTRIES && fi / 2u < arrayLength(&pfArena) && k <= 5) {
        let c = vec3(f32(w.x & 511u), f32((w.x >> 9u) & 511u), f32((w.x >> 18u) & 511u));
        let pos = pfEntryF(e, 0u);
        let ax = pfEntryF(e, 1u).xyz;
        let ay = pfEntryF(e, 2u).xyz;
        let az = pfEntryF(e, 3u).xyz;
        let origin = pfEntryF(e, 4u).xyz;
        let sway = pfEntryF(e, 5u);
        let size = pos.w;
        var shift = vec3(0.0);
        if (sway.z > 0.5) {
            let h = origin.y + (c.y + 0.5) * size - 0.5;
            let share = pow(clamp(h / max(sway.w, 1e-3), 0.0, 1.0), max(sway.y, 0.0));
            shift.x = tips[u32(sway.x)] * share;
        }
        let ml = origin + (c + PF_O[k] + 0.5 * (PF_U[k] + PF_V[k])) * size;
        let vm = origin + (c + 0.5) * size;
        out.mid = pos.xyz + ax * ml.x + ay * ml.y + az * ml.z + shift;
        out.cell = pos.xyz + ax * vm.x + ay * vm.y + az * vm.z;
        let n = PF_N[k];
        out.n = normalize(ax * n.x + ay * n.y + az * n.z);
        // A departing stand without tips has no pick. The surface
        // stores slot + 1, so the detached value writes zero.
        out.slot = select(0xffffffffu, u32(sway.x), sway.z > 0.5);
        out.entry = e;
        out.tuple = i32(w.y & 4095u);
        out.crease = (w.y >> 18u) & 255u;
        // The candle changes independently of the entry, which can stay in place.
        out.glow = 1.0 - f32(pfWord(e / 4u)[e % 4u]) / 65535.0;
        out.ok = true;
    }
    return out;
}

// PLANT-MV: how far along x the grown plant sample (`cell1`, `texel`) was last picture from
// where it is now (voxels): its plant's tip then less now, times its voxel's share of the sway
// (`plantFineFace`'s shift).
fn plantFineSwayBack(cell1: u32, texel: u32) -> f32 {
    let face = ((texel & 7u) - 6u) | (((texel >> 3u) & 255u) << 1u) | ((cell1 & 1023u) << 9u);
    let ei = cell1 >> 10u;
    let e = min(ei, PF_MAX_ENTRIES - 1u);
    let fi = pfEntry(e, PF_FACE).x + face;
    let w = pfFace(fi);
    let sway = pfEntryF(e, 5u);
    var back = 0.0;
    if (ei < PF_MAX_ENTRIES && fi / 2u < arrayLength(&pfArena) && sway.z > 0.5) {
        let cy = f32((w.x >> 9u) & 511u);
        let h = pfEntryF(e, 4u).y + (cy + 0.5) * pfEntryF(e, 0u).w - 0.5;
        let share = pow(clamp(h / max(sway.w, 1e-3), 0.0, 1.0), max(sway.y, 0.0));
        let slot = u32(sway.x);
        back = (plantPrevTip(slot) - tips[slot]) * share;
    }
    return back;
}

// GLOW-HAZE: the glow strength of the grown plant sample `cell1` names (`fine.rs`'s
// `grown_words` [2].z: its species' `render.fine.plant_glow_haze`, at least 1): the bloom takes
// its glow times it, the face itself drawn as before.
fn plantFineHaze(cell1: u32) -> f32 {
    let e = min(cell1 >> 10u, PF_MAX_ENTRIES - 1u);
    return max(bitcast<f32>(pfEntry(e, PF_GROWN + 2u).z), 1.0);
}

// `rcore_fine.wgsl`'s `fineLit`.
fn plantFineLit(base: vec3<f32>, p: vec3<f32>, n: vec3<f32>, ao: f32) -> vec3<f32> {
    let c = vec3<i32>(floor(p + n * PF_LIFT));
    let ndl = max(dot(n, u.sunK.xyz), 0.0);
    var sun = 0.0;
    if (ndl > 0.0 && u.sunK.y > 0.0) {
        RC_FINE_SHIFT = n * (select(rxF(21), 0.0, rcExtra[24] != 0u) - PF_LIFT);
        sun = rcSun(p + n * PF_LIFT, c);
        RC_SUNS += 1u;
        RC_FINE_SHIFT = vec3(0.0);
    }
    let a = rcSky(c) * ao * canopyAt(c.x, c.z, i32(floor(p.y - n.y * 0.01)));
    return litBy(base, a, sun, ndl, glowAt(p + n * 0.5));
}

// A grown plant's face lit (`plantTexelShade` for a fine sample): its colour into `rgb`, the
// glow it sends the bloom in `RC_EMIT`; false where the sample names nothing. FINE-PLANTS-4: each
// state of its change chain gives its row of the face's tuple, mixed by the states' weights; the
// rows' colours are mixed before they are lit once (the light is affine in the colour). The
// crease darkens the face at the sample's place on it (bits 3-6 of `depth`'s word).
// FINE-PLANTS-6: a glowing row lights as a coarse cell's emitting texel does (`rcGlyphFace` with
// GLOW-EASE's `entryEmit`): the glow `e` (each glowing state's, by its share, times the candle)
// plus the lit pigment times what the glow has not taken over (`1 - on`), where a state's glow
// share eases in over the entry's word [2].y from its change's start, layered as the colour
// shares are. FINE-GLOW: that is `[light] colour_fade_s`, over which the stand's coarse cells
// blend their glow (`life_rows.wgsl`'s `blendRows`), so the two models' glows keep pace.
fn plantFineShade(cell1: u32, texel: u32, depth: f32, rgb: ptr<function, vec3<f32>>) -> bool {
    RC_EMIT = vec3(0.0);
    let f = plantFineFace(cell1, texel);
    if (!f.ok) { return false; }
    RC_DEPTH = depth;
    let hz = rcHaze(f.mid.z);
    let g0 = pfEntry(f.entry, PF_GROWN);
    let n = clamp((g0.x >> 4u) & 15u, 1u, 4u);
    let stride = i32(clamp((g0.x >> 8u) & 15u, 1u, 4u));
    let fadeE = bitcast<f32>(pfEntry(f.entry, PF_GROWN + 2u).y);
    // The glow shares: the first state whole, each later one easing in over the ones before.
    var ew = array(1.0, 0.0, 0.0, 0.0);
    for (var k = 1u; k < n; k++) {
        let since = bitcast<f32>(pfEntry(f.entry, PF_GROWN + 3u + k).x);
        let share = select(1.0, clamp(since / fadeE, 0.0, 1.0), fadeE > 0.0);
        for (var j = 0u; j < k; j++) { ew[j] *= 1.0 - share; }
        ew[k] = share;
    }
    var lit = vec3(0.0);
    var litW = 0.0;
    var e = vec3(0.0);
    var on = 0.0;
    var found = false;
    for (var k = 0u; k < n; k++) {
        let st = pfEntry(f.entry, PF_GROWN + 3u + k);
        let w = select(bitcast<f32>(st.y), 1.0, n == 1u);
        let row = bitcast<i32>(st.z) + stride * f.tuple + i32(min(st.w, 3u));
        if (row < 0) { continue; }
        found = true;
        let base = pfPalBase(u32(row));
        let glows = base.w > 0.5 && any(pfPalEmit(u32(row)) > vec3(0.0));
        if (w > 0.0) {
            lit += w * base.rgb;
            litW += w;
        }
        if (glows) {
            e += ew[k] * pfPalEmit(u32(row));
            on += ew[k];
        }
    }
    if (!found) { return false; }
    e *= f.glow;
    on = clamp(on, 0.0, 1.0);
    var colour = e;
    if (on < 1.0 && litW > 0.0) {
        let word = bitcast<u32>(depth);
        let du = i32((word >> 3u) & 3u);
        let dv = i32((word >> 5u) & 3u);
        let ao = modelCrease(f.crease, du, dv, vec2(4, 4));
        colour += (1.0 - on) * plantFineLit(lit / litW, f.mid, f.n, ao);
    }
    *rgb = hazed(colour, hz);
    if (any(e > vec3(0.0))) { RC_EMIT = rcEmitted(hazed(e, hz), hz); }
    return true;
}

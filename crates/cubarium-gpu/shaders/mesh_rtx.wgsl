// RTX-MESH (2026-10-20): the mesh path's sun ray traced by the RTX cores against triangle
// BLASes built from the chunk meshes (`mesh_core/rtx.rs`), instead of the core's brick march.
// Appended after `rcore.wgsl` (whose `rcSun` is renamed `rcSunMarch` when this is composed)
// and `mesh_shade.wgsl`, so the shading is the core's own, line for line; only how the sun
// ray finds what stops it changes.
//
// The march's answer, kept: 0 where terrain, a log or an interim animal cell is in the way
// within SUN_MARCH cell crossings, below the slicer's cut; else the product of what the plant
// cells on the way let through. Terrain is opaque triangles (mask 1), the ring's laps TLAS
// instances. The rest, by `MR_SUN`:
// - 1: the second geometry (mask 2): the faces round each run of stop cells (`mrStopClass`:
//   logs, interim animals, trunks and crowns, as the CPU-side classes name them; RTX-APP
//   meshes them a chunk at a time, `mesher::stop_faces`), non-opaque, so the query hands each
//   face it meets back here. At a run's entry face the shader walks the run (a DDA over the
//   stop cells behind it, no faces between them: `mrRun`), multiplying what each cell the
//   march would weigh lets through (`mrStops`, `mrLets`: a crown cell its hash lets through, a
//   soft-marked animal and a cord let it pass; CELL-SHRINK's part-size cells their share); a
//   whole cell stops it, the hit is confirmed and the query ends. Exit faces are passed over.
//   Each crossing of a stop cell is counted once, and the product is order-free.
// - 2: terrain alone (timing only: plants, logs and interim animals cast no shade).
// - 3: the march over the bricks that hold sun-stopping parts (`BIT_SUN`) after the
//   terrain query, terrain-only bricks skipped.
//
// `mrProbe` is timing only (never drawn): AO and reflection rays from the surface the mesh
// path's last frame met, by the march or the hardware, for the architecture call.

override MR_SUN: u32 = 1u;     // 1 terrain + stopping cells' faces, 2 terrain alone, 3 terrain + plant march
override MR_PROBE: u32 = 0u;   // the probe's rays: 0 the march, 1 the hardware

struct MrOpts {
    info: vec4<f32>,   // x ring width; y side laps in the TLAS; z AO ray length; w reflection ray length
    rays: vec4<u32>,   // x AO rays a pixel; y reflection rays a pixel (0 or 1)
}

@group(3) @binding(0) var mrTlas: acceleration_structure;
@group(3) @binding(1) var<uniform> mr: MrOpts;

// A point shifted onto the ring's first lap, where the TLAS's middle instances lie (on a
// torus, onto the first lap in z too: the TLAS holds side laps in z there).
fn mrLap0(p: vec3<f32>) -> vec3<f32> {
    var z = p.z;
    if (WRAP_Z) { z = p.z - f32(D) * floor(p.z / f32(D)); }
    return vec3(p.x - f32(W) * floor(p.x / f32(W)), p.y, z);
}

const MR_TERRAIN = 1u;
const MR_STOPS = 2u;

// Whether a terrain face lies on the ray from `o` along `d` within (tmin, tmax).
fn mrBlocked(o: vec3<f32>, d: vec3<f32>, tmin: f32, tmax: f32) -> bool {
    if (tmax <= tmin) { return false; }
    var rq: ray_query;
    rayQueryInitialize(&rq, mrTlas, RayDesc(RAY_FLAG_FORCE_OPAQUE | RAY_FLAG_TERMINATE_ON_FIRST_HIT, MR_TERRAIN, tmin, tmax, mrLap0(o), d));
    while (rayQueryProceed(&rq)) {}
    return rayQueryGetCommittedIntersection(&rq).kind == RAY_QUERY_INTERSECTION_TRIANGLE;
}

// The nearest terrain face's t on the ray, or -1.
fn mrNearest(o: vec3<f32>, d: vec3<f32>, tmin: f32, tmax: f32) -> f32 {
    var rq: ray_query;
    rayQueryInitialize(&rq, mrTlas, RayDesc(RAY_FLAG_FORCE_OPAQUE, MR_TERRAIN, tmin, tmax, mrLap0(o), d));
    while (rayQueryProceed(&rq)) {}
    let hit = rayQueryGetCommittedIntersection(&rq);
    return select(-1.0, hit.t, hit.kind == RAY_QUERY_INTERSECTION_TRIANGLE);
}

// `rcSunMarch` over the bricks holding sun-stopping parts alone (terrain is the hardware's).
fn mrPlantSun(p: vec3<f32>, cell: vec3<i32>, L: vec3<f32>, tCap: f32) -> f32 {
    let st = vec3<i32>(sign(L));
    let rcp = rcRcp(L);
    let tDelta = abs(rcp);
    var cur: Cursor;
    cur.c = cell;
    cur.t = 0.0;
    var tMax = rcBounds(p, L, rcp, st, cell);
    var known = vec3(-1);
    var cached = vec4(0u);
    var through = 1.0;
    for (var i = 0; i < MAX_STEPS; i++) {
        let c = cur.c;
        if (c.y >= TOP || offZ(c.z) || cur.t > tCap) { break; }
        if (c.y < 0) { through = 0.0; break; }
        // Wrap before indexing both the brick and its mask, including at a
        // partial last brick. The cached brick also identifies a nonempty L2.
        let wrapped = vec3(wrapX(c.x), c.y, wrapZ(c.z));
        let b1 = wrapped >> vec3(2u);
        if (any(b1 != known)) {
            if (any((b1 >> vec3(2u)) != (known >> vec3(2u))) && (rcPlantBits(c, true) & BIT_SUN) == 0u) {
                cur = rcSkip(p, L, rcp, st, c, 16);
                tMax = rcBounds(p, L, rcp, st, cur.c);
                continue;
            }
            cached = textureLoad(brick1, b1, 0);
            known = b1;
        }
        if ((cached.r & BIT_SUN) == 0u) {
            cur = rcSkip(p, L, rcp, st, c, 4);
            tMax = rcBounds(p, L, rcp, st, cur.c);
            continue;
        }

        let local = wrapped & vec3(3);
        let k = u32(local.x + 4 * local.y + 16 * local.z);
        let bit = 1u << (k & 31u);
        if ((select(cached.g, cached.b, k >= 32u) & bit) != 0u) {
            // Alpha folds the two halves together. Even a plain trunk can
            // land here if its paired cell is a cord, log or animal.
            var plant = true;
            if ((cached.a & bit) != 0u) {
                let v = at(c.x, c.y, c.z);
                // The per-cell bit already tested both the part and the
                // wrapped crown hash. Only pose and style can let it through.
                plant = !softMark(v) && !cordCell(v);
                if (plant && (partOf(v) == LOG || partOf(v) == ANIMAL_INTERIM)) {
                    through = 0.0;
                    break;
                }
            }
            if (plant) {
                through *= 1.0 - rcPlantSize(c);
                if (through <= 0.0) { through = 0.0; break; }
            }
        }
        // Take one axis even on ties, in z, y, x order.
        let x = tMax.x < tMax.y && tMax.x < tMax.z;
        let y = !x && tMax.y < tMax.z;
        let advance = vec3(x, y, !(x || y));
        cur.t = min(tMax.x, min(tMax.y, tMax.z));
        cur.c += select(vec3(0), st, advance);
        tMax = select(tMax, tMax + tDelta, advance);
    }
    return through;
}

// Whether open cell `c` stops the sun ray, wholly or in part (`rcSunMarch`'s cases but
// terrain), and what it lets through.
fn mrStops(v: vec4<u32>, c: vec3<i32>) -> bool {
    let part = partOf(v);
    if (part == LOG || part == TRUNK) { return true; }
    if (part == ANIMAL_INTERIM) { return !softMark(v); }
    if (part == CROWN || part == CROWN_HEART) { return !crownLets(v, c) && !cordCell(v); }
    return false;
}
fn mrLets(v: vec4<u32>, c: vec3<i32>) -> f32 {
    let part = partOf(v);
    if (part == LOG || part == ANIMAL_INTERIM) { return 0.0; }
    return 1.0 - rcPlantSize(c);
}
// A stop cell of the second geometry: an open cell whose part is one `mrStops` looks at
// (`mesher::class_of`'s STOP class), whatever its hash or marks say.
fn mrStopClass(v: vec4<u32>) -> bool {
    if (solidV(v)) { return false; }
    let part = partOf(v);
    return part == LOG || part == TRUNK || part == ANIMAL_INTERIM || part == CROWN || part == CROWN_HEART;
}

// From stop cell `c0` (entered at `t0` on the ray from `o`), the share the run of stop
// cells there lets through, to the first cell that is not one.
fn mrRun(o: vec3<f32>, L: vec3<f32>, c0: vec3<i32>, t0: f32, tCap: f32) -> f32 {
    let st = vec3<i32>(sign(L));
    let rcp = rcRcp(L);
    let tDelta = abs(rcp);
    var c = c0;
    var t = t0;
    var tMax = rcBounds(o, L, rcp, st, c);
    var through = 1.0;
    for (var i = 0; i < SUN_MARCH; i++) {
        if (c.y >= TOP || c.y < 0 || offZ(c.z) || t > tCap) { break; }
        let v = at(c.x, c.y, c.z);
        if (!mrStopClass(v)) { break; }
        if (mrStops(v, c)) {
            through *= mrLets(v, c);
            if (through <= 0.0) { through = 0.0; break; }
        }
        if (tMax.x < tMax.y && tMax.x < tMax.z) {
            t = tMax.x; c.x += st.x; tMax.x += tDelta.x;
        } else if (tMax.y < tMax.z) {
            t = tMax.y; c.y += st.y; tMax.y += tDelta.y;
        } else {
            t = tMax.z; c.z += st.z; tMax.z += tDelta.z;
        }
    }
    return through;
}

// The candidate hit's t, as a call (naga 30 drops some expressions computed in place as a
// ray query function's argument; RTX-TRIAL's `rtHitT`).
fn mrCandidateT(t: f32) -> f32 { return t; }

fn mrSun(p: vec3<f32>, cell: vec3<i32>, traceStops: bool, terrainOnly: bool) -> f32 {
    if (!SHADOWS) { return 1.0; }
    let mode = rcExtra[24];
    if (mode == 3u) { return 1.0; }
    if (mode == 2u || mode == 4u) { return rcRasterSun(p, cell); }
    if (mode == 0u && figureShades(p)) { return 0.0; }
    // MODELS-SHADOW: the fine models' share (`rcFineSun`), times what the terrain lets by.
    var fine = 1.0;
    if (mode == 0u) { fine = rcFineSun(p); } else { fine = rcRasterSun(p, cell); }
    if (fine <= 0.0) { return 0.0; }
    let L = u.sunK.xyz;
    let tCap = f32(SUN_MARCH) / (abs(L.x) + abs(L.y) + abs(L.z));
    // The march stops where the ray leaves the shown volume: above the slicer's cut, or out
    // of the strip's depth (it never comes back in).
    var tEnd = tCap;
    if (L.y > 1e-6) { tEnd = min(tEnd, (f32(TOP) - p.y) / L.y - 1e-4); }
    // Keep each reader’s chosen ray. Only the terrain-plus-plants path
    // marches resolved plant texels after the terrain query.
    if (!traceStops) {
        if (mrBlocked(p, L, 1e-3, tEnd)) { return 0.0; }
        if (terrainOnly || mode == 1u) { return fine; }
        return fine * mrPlantSun(p, cell, L, tCap);
    }
    // The open cell the ray leaves from may lie in a run of stop cells (a trunk's foot on its
    // ground): that run is walked from here, as no entry face of it lies ahead.
    var through = fine;
    if (cell.y >= 0 && cell.y < TOP && rcInZ(cell.z) && mrStopClass(at(cell.x, cell.y, cell.z))) {
        through *= mrRun(p, L, cell, 0.0, tCap);
        if (through <= 0.0) { return 0.0; }
    }
    if (tEnd <= 1e-3) { return through; }
    let o = mrLap0(p);
    var rq: ray_query;
    rayQueryInitialize(&rq, mrTlas, RayDesc(RAY_FLAG_TERMINATE_ON_FIRST_HIT, MR_TERRAIN | MR_STOPS, 1e-3, tEnd, o, L));
    while (rayQueryProceed(&rq)) {
        let ci = rayQueryGetCandidateIntersection(&rq);
        if (ci.kind != RAY_QUERY_INTERSECTION_TRIANGLE) { continue; }
        let t = mrCandidateT(ci.t);
        let c = vec3<i32>(floor(o + L * (t + 1e-3)));
        // An exit face (the cell behind it is not a stop cell): nothing. An entry face: the
        // run behind it.
        if (c.y < 0 || c.y >= TOP || !rcInZ(c.z) || !mrStopClass(at(c.x, c.y, c.z))) { continue; }
        through *= mrRun(o, L, c, t, tCap);
        if (through <= 0.0) {
            rayQueryConfirmIntersection(&rq);
            rayQueryTerminate(&rq);
        }
    }
    if (rayQueryGetCommittedIntersection(&rq).kind == RAY_QUERY_INTERSECTION_TRIANGLE) { return 0.0; }
    return through;
}

// Mesh and life pipelines specialise this call. Water supplies its own per-frame call.
fn rcSun(p: vec3<f32>, cell: vec3<i32>) -> f32 {
    return mrSun(p, cell, MR_SUN == 1u, MR_SUN == 2u);
}

// --- the probe (timing only) ----------------------------------------------------------------

@group(2) @binding(12) var mrSurface: texture_2d<u32>;
@group(2) @binding(13) var mrOut: texture_storage_2d<r32float, write>;

fn mrHash(p: vec2<u32>) -> f32 {
    var h = p.x * 1973u + p.y * 9277u + 26699u;
    h = (h ^ (h >> 13u)) * 0x5bd1e995u;
    h = h ^ (h >> 15u);
    return f32(h & 0xFFFFu) / 65536.0;
}

// The march's answer to whether terrain lies within `len` of `o` along `d`, the ray leaving
// open cell `start`.
fn mrMarchHit(o: vec3<f32>, d: vec3<f32>, start: vec3<i32>, len: f32) -> bool {
    let st = vec3<i32>(select(-1, 1, d.x >= 0.0), select(-1, 1, d.y >= 0.0), select(-1, 1, d.z >= 0.0));
    var cur: Cursor;
    cur.c = start;
    cur.t = 0.0;
    cur.axis = 1;
    return rcFirst(o, d, rcRcp(d), st, cur, len, BIT_SOLID).found;
}

// `mr.rays.x` AO rays of `mr.info.z` voxels round the normal of the face texel each pixel's
// main sample met, and `mr.rays.y` reflection rays of `mr.info.w` voxels (the view ray
// mirrored in the face), by the march or the hardware (`MR_PROBE`): writes the AO rays' open
// share plus 1 a reflection ray that met terrain (both ways agree on it but for the
// triangles' grazing edges).
@compute @workgroup_size(8, 8)
fn mrProbe(@builtin(global_invocation_id) gid: vec3<u32>) {
    rcSetup();
    let size = rcSize();
    if (gid.x >= size.x || gid.y >= size.y) { return; }
    let s = textureLoad(mrSurface, gid.xy, 0);
    if ((s.y & 7u) == 7u) {
        textureStore(mrOut, gid.xy, vec4(0.0));
        return;
    }
    let c = vec3<i32>(i32(s.x & 0xFFFu), i32((s.x >> 12u) & 0x1FFu), i32(s.x >> 21u));
    let n = msNormalOf(i32(s.y & 7u));
    let f0 = rcFrame(c, n, vec3<f32>(c) + vec3(0.5) + vec3<f32>(n) * 0.5);
    var f = f0;
    f.du = i32((s.y >> 3u) & 15u);
    f.dv = i32((s.y >> 7u) & 15u);
    rcTexelCentre(&f, c, n);
    let nf = vec3<f32>(n);
    let o = f.pc + nf * 1e-3;
    let Uf = vec3<f32>(f.U);
    let Vf = vec3<f32>(f.V);
    var out = 0.0;
    let rays = mr.rays.x;
    if (rays > 0u) {
        let spin = mrHash(gid.xy) * 6.2831853;
        var open = 0.0;
        for (var r = 0u; r < rays; r++) {
            let a = spin + 6.2831853 * f32(r) / f32(rays);
            let d = normalize(nf + 0.8 * (cos(a) * Uf + sin(a) * Vf));
            var hit: bool;
            if (MR_PROBE == 0u) { hit = mrMarchHit(o, d, c + n, mr.info.z); }
            else { hit = mrBlocked(o, d, 0.0, mr.info.z); }
            open += select(1.0, 0.0, hit);
        }
        out += open / f32(rays);
    }
    if (mr.rays.y > 0u) {
        let d = reflect(msPixelRay(vec2<i32>(gid.xy)), nf);
        var hit: bool;
        if (MR_PROBE == 0u) { hit = mrMarchHit(o, d, c + n, mr.info.w); }
        else { hit = mrNearest(o, d, 0.0, mr.info.w) >= 0.0; }
        out += select(0.0, 1.0, hit);
    }
    textureStore(mrOut, gid.xy, vec4(out, 0.0, 0.0, 0.0));
}

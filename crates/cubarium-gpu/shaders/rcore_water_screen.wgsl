// WATER-V2 (2026-10-25, `design/water-v2-2026-10-25.md`): the free camera's water drawn from
// what the frame already holds, one thread a pixel over W-TILES' listed tiles (`waterScreen`,
// in place of `waterShade` and `waterExtra`; its numbers are `render_core/screen_water.rs`'s,
// in `mwc.ws`). Composed after `rcore_water_pass.wgsl`: its bindings, block, decode and dry
// picture.
//
// - The pixel's water: its nearest water sample (the raster's entry), over the share of its
//   samples that met water (the coverage; the edges antialiased as today).
// - A lit top (not falling water, not RC-STREAM B's field): a ripple normal from MWS_LAYERS
//   scrolling noise layers (`mwsRipple`, drifting with the plants' breeze, stronger in its
//   gusts); the floor seen through the surface at a ripple-shifted pixel (refraction),
//   absorbed and tinted along the path to it in today's colours (`waterSigma`, the surface
//   and deep colours); the mirror a bounded march over the frame's depth (`mwsMarch`), fading
//   to the sky passes' sky where it leaves the picture or runs out; Fresnel between them; one
//   sun query (`rcSun`: the hardware's where the mesh's is); today's rain rings, foam and glint
//   colours, the glint off the ripples facing the sun.
// - Anything else the raster met (falls, side faces, the ring's cut face, B's ribbons):
//   today's walk from the entry (`rcWaterWalk`) and terms, with B's ribbon mirror from the same
//   march rather than a traced ray.
// - The life layer goes over the water where it is in front of the surface and under it (seen
//   through it) where it is behind.
// Nothing traces the voxel world per pixel on the lit path: one sun query, the foam's and
// light's neighbour reads, and at most `ws[2].x` + 4 depth reads for the mirror.

const MWS_LAYERS = 8u;
// `mwc.ws` rows:
//   0: mirror gain (times `waterL.y`), mirror F0, refraction (voxels a voxel of path), clarity
//   1: glint gain (times `waterM.y`), glint exponent, foam, rings (times `waterM.x`, `.z`)
//   2: march steps, reach (voxels), thickness (voxels), edge fade (px)
//   3: gust (added tilt at a full gust), the sun-facing glint's exponent, -, the breeze's
//      global factor (peak x rain)
//   4: the breeze's seconds into its period, period, rise, hold (s)
//   5: fall (s), sweeps, flutter depth, flutter phase (0..1)
//   6: flutter waves, march px a step at least, refraction's most (voxels), -
//   7 + 2i: layer i's cell size x, z (voxels), its drift's offset x, z (voxels)
//   8 + 2i: layer i's cells round x, z, tilt, kind (1: the wind's streaks, tilted by the gust)

fn mwsHermite(t: f32) -> f32 {
    let s = clamp(t, 0.0, 1.0);
    return s * s * (3.0 - 2.0 * s);
}

// The breeze's strength at world x (`plants::Breeze::strength` at ring x / W, the frame's
// seconds): 0 in the calm, 1 at a dry packet's highest peak.
fn mwsBreeze(x: f32) -> f32 {
    let b4 = mwc.ws[4];
    let b5 = mwc.ws[5];
    let period = b4.y;
    if (period <= 0.0) { return 0.0; }
    let ring = fract(x / f32(W));
    var t = b4.x - b5.y * period * ring;
    t -= period * floor(t / period);
    let rise = b4.z;
    let hold = b4.w;
    let fall = b5.x;
    var env = 0.0;
    if (t < rise) {
        env = mwsHermite(t / rise);
    } else if (t < rise + hold) {
        env = 1.0;
    } else if (t < rise + hold + fall) {
        env = 1.0 - mwsHermite((t - rise - hold) / fall);
    }
    if (env <= 0.0) { return 0.0; }
    let flutter = 1.0 - b5.z + b5.z * 0.5 * (1.0 + sin(6.2831853 * (b5.w - mwc.ws[6].x * ring)));
    return env * flutter * mwc.ws[3].w;
}

fn mwsGrad(x: i32, z: i32, layer: i32) -> vec2<f32> {
    let a = f32(cellHash(x, z, layer, 117) & 0xFFFFu) * (6.2831853 / 65536.0);
    return vec2(cos(a), sin(a));
}

// Gradient noise at lattice point `g` (its lattice `n` cells round each way): the value, and
// its derivative in lattice units (x, z).
fn mwsNoise(g: vec2<f32>, n: vec2<i32>, layer: i32) -> vec3<f32> {
    let i = floor(g);
    let f = g - i;
    let s = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    let ds = 30.0 * f * f * (f * (f - 2.0) + 1.0);
    let x0 = wrapI(i32(i.x), n.x);
    let x1 = wrapI(i32(i.x) + 1, n.x);
    let z0 = wrapI(i32(i.y), n.y);
    let z1 = wrapI(i32(i.y) + 1, n.y);
    let ga = mwsGrad(x0, z0, layer);
    let gb = mwsGrad(x1, z0, layer);
    let gc = mwsGrad(x0, z1, layer);
    let gd = mwsGrad(x1, z1, layer);
    let va = dot(ga, f);
    let vb = dot(gb, f - vec2(1.0, 0.0));
    let vc = dot(gc, f - vec2(0.0, 1.0));
    let vd = dot(gd, f - vec2(1.0, 1.0));
    let k = va - vb - vc + vd;
    let v = va + s.x * (vb - va) + s.y * (vc - va) + s.x * s.y * k;
    let dv = ga + s.x * (gb - ga) + s.y * (gc - ga) + s.x * s.y * (ga - gb - gc + gd)
        + ds * (s.yx * k + vec2(vb - va, vc - va));
    return vec3(v, dv);
}

// The rippled surface's normal at world (x, z) (xyz), and the most the layers lean it (w: the
// sum of their tilts here): each layer's slope (its lattice derivative times its tilt, along
// its longer axis scaled down by how much longer it is), the round layers swelling with the
// gust, the streaks only in it.
fn mwsRipple(w: vec2<f32>) -> vec4<f32> {
    let gust = mwsBreeze(w.x);
    var slope = vec2(0.0);
    var most = 0.0;
    for (var i = 0u; i < MWS_LAYERS; i++) {
        let a = mwc.ws[7u + 2u * i];
        let b = mwc.ws[8u + 2u * i];
        let tilt = select(b.z * (1.0 + mwc.ws[3].x * gust), b.z * gust, b.w > 0.5);
        if (tilt == 0.0) { continue; }
        let g = vec2((w.x - a.z) / a.x, (w.y - a.w) / a.y);
        let nz = mwsNoise(g, vec2<i32>(b.xy), i32(i % 4u));
        slope += tilt * nz.yz * (min(a.x, a.y) / a.xy);
        most += abs(tilt);
    }
    return vec4(normalize(vec3(-slope.x, 1.0, -slope.y)), most);
}

// Where world point `q` lands on the picture (pixels) and its clip w (<= 0: behind the eye).
fn mwsScreen(q: vec3<f32>) -> vec3<f32> {
    let c = mwc.vp * vec4(q, 1.0);
    if (c.w <= 1e-6) { return vec3(0.0, 0.0, -1.0); }
    let ndc = c.xy / c.w;
    let size = vec2<f32>(rcSize());
    return vec3((ndc.x * 0.5 + 0.5) * size.x, (0.5 - ndc.y * 0.5) * size.y, c.w);
}

// The core's view depth of world point `q` (its depth image's rule).
fn mwsDepth(q: vec3<f32>) -> f32 { return dot(q - cam.origin.xyz, cam.fwd.xyz); }

// The frame's depth at pixel `q` (the surface after the life passes; SKY_DEPTH for the sky).
fn mwsSceneDepth(q: vec2<i32>) -> f32 {
    let s = mwSurfaceAt(q);
    return select(bitcast<f32>(s.z), SKY_DEPTH, (s.y & 7u) == 7u);
}

// What the frame shows at pixel `q`: the life layer over the dry picture.
fn mwsShown(q: vec2<i32>) -> vec3<f32> {
    let l = mwLifeAt(q);
    return l.rgb + (1.0 - l.a) * mwFinalAt(q).rgb;
}

// The mirror's march from `o` along unit `r` over the frame's depth: rgb what it met, w how
// much of it to take over the sky (0: it met nothing; less near the picture's edge or the
// march's end, so nothing pops as the camera moves).
fn mwsMarch(o: vec3<f32>, r: vec3<f32>) -> vec4<f32> {
    let size = vec2<f32>(rcSize());
    let isize = vec2<i32>(rcSize());
    var len = mwc.ws[2].y;
    if (len <= 0.0) { return vec4(0.0); }
    // Kept in front of the eye.
    let w0 = (mwc.vp * vec4(o, 1.0)).w;
    let w1 = (mwc.vp * vec4(o + r * len, 1.0)).w;
    if (w1 < 1e-3 && w1 < w0) { len = len * max(w0 - 1e-3, 0.0) / (w0 - w1); }
    if (len <= 1e-3) { return vec4(0.0); }
    let e = o + r * len;
    let s0 = mwsScreen(o);
    let s1 = mwsScreen(e);
    if (s0.z <= 0.0 || s1.z <= 0.0) { return vec4(0.0); }
    let z0 = mwsDepth(o);
    let z1 = mwsDepth(e);
    let px = length(s1.xy - s0.xy);
    let n = clamp(i32(ceil(px / mwc.ws[6].y)), 1, i32(mwc.ws[2].x));
    let thick = mwc.ws[2].z + abs(z1 - z0) / f32(n);
    var lo = 0.0;
    var hi = -1.0;
    for (var i = 1; i <= n; i++) {
        let k = f32(i) / f32(n);
        let q = mix(s0.xy, s1.xy, k);
        if (any(q < vec2(0.0)) || any(q >= size)) { break; }
        // The segment's share at the picture's share k (perspective-correct).
        let s = (k / s1.z) / ((1.0 - k) / s0.z + k / s1.z);
        let zr = mix(z0, z1, s);
        let zs = mwsSceneDepth(vec2<i32>(q));
        if (zr > zs) {
            if (zr - zs < thick) { hi = k; }
            break;
        }
        lo = k;
    }
    if (hi < 0.0) { return vec4(0.0); }
    for (var j = 0; j < 4; j++) {
        let k = 0.5 * (lo + hi);
        let s = (k / s1.z) / ((1.0 - k) / s0.z + k / s1.z);
        let zs = mwsSceneDepth(vec2<i32>(mix(s0.xy, s1.xy, k)));
        if (mix(z0, z1, s) > zs) { hi = k; } else { lo = k; }
    }
    let q = mix(s0.xy, s1.xy, hi);
    let qi = clamp(vec2<i32>(q), vec2(0), isize - 1);
    let edge = min(min(q.x, q.y), min(size.x - q.x, size.y - q.y));
    let fade = clamp(edge / mwc.ws[2].w, 0.0, 1.0) * (1.0 - smoothstep(0.75, 1.0, hi));
    return vec4(mwsShown(qi), fade);
}

// The mirror along unit `r` from `o`: what the march met over the sky passes' sky where the
// mirrored ray runs out (today's sky rule for a mirror that met nothing).
fn mwsMirror(o: vec3<f32>, r: vec3<f32>) -> vec3<f32> {
    let sky = mwMirrorSkyAlong(o, r);
    let m = mwsMarch(o, r);
    return mix(sky, m.rgb, m.w);
}

@compute @workgroup_size(16, 8)
fn waterScreen(@builtin(workgroup_id) wid: vec3<u32>, @builtin(local_invocation_id) lid: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    if (li == 0u) {
        let i = wid.y * MW_TILE_ROW + wid.x;
        wgTileAt = select(0xFFFFFFFFu, mwTiles.tile[min(i, arrayLength(&mwTiles.tile) - 1u)], i < atomicLoad(&mwTiles.count));
    }
    let t = workgroupUniformLoad(&wgTileAt);
    if (t == 0xFFFFFFFFu) { return; }
    mwsShade(vec2((t & 0xFFFFu) * 16u + lid.x, (t >> 16u) * 8u + lid.y));
}

fn mwsShade(gid: vec2<u32>) {
    rcSetup();
    let size = rcSize();
    if (gid.x >= size.x || gid.y >= size.y) { return; }
    let p = vec2<i32>(gid);
    let isize = vec2<i32>(size);
    let dry = mwFinalAt(p);
    let life = mwLifeAt(p);
    let surf = mwSurfaceAt(p);
    let centreDry = mwCentreAt(p);
    let n = min(i32(textureNumSamples(waterVis)), MW_MAX);
    // The nearest water sample, and how many met water.
    var nw = 0;
    var best = 0;
    var h: MwHit;
    var r: MwRay;
    r.t = SKY_DEPTH;
    for (var s = 0; s < n; s++) {
        let v = textureLoad(waterVis, p, s);
        if ((v.w & 1u) == 0u) { continue; }
        nw++;
        let hs = mwDecode(v);
        let rs = mwRay(p, s, n, hs.p, hs.n);
        if (rs.t < r.t) {
            r = rs;
            h = hs;
            best = s;
        }
    }
    if (nw == 0) {
        mwDry(p, dry, life, centreDry, surf);
        return;
    }
    let d = r.d;
    let fk = max(dot(d, cam.fwd.xyz), 1e-4);
    let te = max(r.t, 0.0);
    let pe = r.o + d * te;
    var zs = te * fk;
    if (cam.dirY.w > 0.5) {
        // The model uses the surface depth and the dry organism hues. Skip reflection,
        // refraction and lighting. As in the lit path, a thin film stays damp ground.
        let cell = terrainAt(h.c.x, h.c.y, h.c.z);
        let film = h.n.y > 0 && !solidV(cell) && cell.g != 0u && !fallingAt(h.c.x, h.c.y, h.c.z)
            && !(rcStreamLook() == SL_SMOOTH && mwField(h.c.x, h.c.y, h.c.z, cell));
        let visible = !film || rcThin(h.c).x > 0.0;
        let covered = life + (1.0 - life.a) * dry;
        textureStore(outFinal, p, covered);
        textureStore(outCentre, p, centreDry);
        textureStore(outWater, p, vec4(select(SKY_DEPTH, zs, visible), 0.0, 0.0, 0.0));
        textureStore(outWetSurface, p, vec4(surf.xyz, surf.w | select(0u, 0xFF000000u, visible)));
        return;
    }
    // The floor behind, along the ray: the mesh's terrain at the sample, else the frame's depth.
    var tFloor = cam.originY.w;
    if (mwc.k.x > 0.5) {
        let tv = textureLoad(visTex, p, best);
        if ((tv.w & 1u) != 0u) {
            let th = msDecode(tv);
            tFloor = mwRay(p, best, n, th.p, th.n).t;
        }
    } else if ((surf.y & 7u) != 7u) {
        tFloor = rcTOf(bitcast<f32>(surf.z), d);
    }
    // The life layer here: in front of the surface (over the water) or under it.
    var lifeZ = SKY_DEPTH;
    if (life.a > 0.0) { lifeZ = mwLifeDepth(p, isize); }
    let lifeFront = life.a > 0.0 && lifeZ <= zs + 1e-3;
    let c = h.c;
    let v = terrainAt(c.x, c.y, c.z);
    let lit = h.n.y > 0 && !solidV(v) && v.g != 0u && !fallingAt(c.x, c.y, c.z)
        && !(rcStreamLook() == SL_SMOOTH && mwField(c.x, c.y, c.z, v));
    var water: vec3<f32>;
    var trans = vec3(1.0);
    if (lit) {
        let fill = fillPxQ(i32(v.g));
        let open = select(c + vec3(0, 1, 0), c, fill < S);
        RC_DEPTH = zs;
        let hz = rcHaze(f32(c.z) + 0.5);
        let film = rcThin(c).x;
        // Below the surface ramp the already shaded floor is damp ground. Keep its dry
        // depth/coverage too; an invisible film must not become a weather/particle surface.
        if (film <= 0.0) {
            mwDry(p, dry, life, centreDry, surf);
            return;
        }
        let ripple = mwsRipple(pe.xz);
        let nrm = ripple.xyz;
        // The light at the surface (today's terms' rule), one sun query.
        let sunOn = select(0.0, 1.0, u.sunK.y > 0.0);
        var sun = 0.0;
        // SUN-MAP-READ: the map reads the surface as level (its lines meet no water).
        if (sunOn > 0.0) {
            RC_SUN_N = vec3(0.0, 1.0, 0.0);
            sun = rcSun(pe, open);
        }
        let glow = glowAt(pe + vec3(0.0, 0.5, 0.0));
        let sky = rcSky(open);   // WATER-RQ: once (it is the rings' test too)
        let ratio = ladderLight(sky * canopyAt(c.x, c.z, c.y), sun, glow) / max(ladderRef(sunOn), vec3(1e-4));
        // Through the surface: what the frame drew behind it, at the pixel the ripple shifts
        // the floor to (where that pixel's floor is water's and behind the surface).
        let path0 = max(tFloor - te, 0.0);
        var floorPath = path0;
        var lifePath = clamp((lifeZ - zs) / fk, 0.0, 1e6);
        var q = p;
        var lifeIn = select(vec4(0.0), life, !lifeFront);
        let shift = film * min(path0 * mwc.ws[0].z, mwc.ws[6].z);
        if (shift > 1e-3) {
            let sq = mwsScreen(pe + vec3(nrm.x, 0.0, nrm.z) * shift);
            let qi = vec2<i32>(floor(sq.xy));
            if (sq.z > 0.0 && all(qi >= vec2(0)) && all(qi < isize) && any(qi != p)) {
                let sQ = mwSurfaceAt(qi);
                let zq = bitcast<f32>(sQ.z);
                if ((textureLoad(waterVis, qi, 0).w & 1u) != 0u && (sQ.y & 7u) != 7u && zq > zs + 1e-3) {
                    q = qi;
                    lifeIn = mwLifeAt(qi);
                    lifePath = min((zq - zs) / fk, 1e6);
                    if (((sQ.y >> 11u) & 3u) < 2u) { floorPath = lifePath; }
                }
            }
        }
        // Absorbed and tinted along the path (today's per-voxel absorption, over `clarity`).
        let sigma = waterSigma() / mwc.ws[0].w;
        // Both transmission and surface terms reach the lake together. At zero depth
        // this is exactly the unshifted damp floor, including life under the surface.
        let tf = mix(vec3(1.0), exp(-sigma * floorPath), film);
        let tl = mix(vec3(1.0), exp(-sigma * lifePath), film);
        let behind = lifeIn.rgb * tl + (1.0 - lifeIn.a) * mwFinalAt(q).rgb * tf;
        trans = lifeIn.a * tl + (1.0 - lifeIn.a) * tf;
        let path = mix(floorPath, lifePath, lifeIn.a);
        let cin = mix(u.waterSurfaceC.rgb, u.waterDeepC.rgb, 1.0 - exp(-u.waterL.x * 0.5 * path));
        let scatter = (1.0 - trans) * (1.0 - hz) * cin;
        let hazeW = dot(1.0 - trans, vec3(hz / 3.0));
        var col = behind + scatter * ratio + hazeW * u.hazeC.rgb;
        // The mirror, Fresnel off the ripples (today's gain and floor of 0.05 up).
        if (REFLECTIONS && film > 0.0) {
            let cosi = clamp(-dot(d, nrm), 0.0, 1.0);
            let f0 = mwc.ws[0].y;
            let fr = film * clamp(u.waterL.y * mwc.ws[0].x * (f0 + (1.0 - f0) * pow(1.0 - cosi, 5.0)), 0.0, 1.0);
            if (fr > 0.0) {
                var rr = reflect(d, nrm);
                rr.y = max(rr.y, 0.05);
                col = (1.0 - fr) * col + fr * mwsMirror(pe + vec3(0.0, 0.02, 0.0), normalize(rr));
            }
        }
        // Today's details: rain rings, foam, the glint (here off the ripples facing the sun).
        let surfC = u.waterSurfaceC.rgb * u.dayL.x;
        if (film > 0.0 && u.waterM.z > 0.0 && u.rainK.w > 0.0 && sky > 0.0) {
            let ring = film * clamp(u.waterM.z * mwc.ws[1].w * max(rcRainRing(pe.xz, 0), rcRainRing(pe.xz, 1)), 0.0, 1.0);
            col = mix(col, max(col, hazed(mix(surfC, vec3(u.dayL.x), u.waterM.w), hz)), ring);
        }
        if (film > 0.0 && u.waterM.x > 0.0) {
            let foam = film * clamp(u.waterM.x * mwc.ws[1].z * foamAt(c, pe, fill), 0.0, 1.0);
            col = mix(col, max(col, hazed(surfC, hz)), foam);
        }
        if (film > 0.0 && u.waterM.y > 0.0 && sun > 0.0) {
            // The mirror's glint, and (the sun mostly on the camera's side, as today's glints
            // allow for) the ripples leaning furthest toward the sun.
            var glint = pow(max(dot(reflect(d, nrm), u.sunK.xyz), 0.0), mwc.ws[1].y);
            let toward = u.sunK.xz;
            if (mwc.ws[3].y > 0.0 && dot(toward, toward) > 1e-6 && ripple.w > 0.0) {
                // How far the normal leans the sun's way (today's rule: its z shares the sun's
                // sign), over the most the layers lean it.
                let lean = dot(nrm.xz / max(nrm.y, 1e-3), normalize(toward)) / ripple.w;
                glint = max(glint, pow(clamp(lean, 0.0, 1.0), mwc.ws[3].y));
            }
            glint = film * clamp(u.waterM.y * mwc.ws[1].x * glint * sun * u.dayL.y, 0.0, 1.0);
            col = mix(col, hazed(mix(u.sunLean.rgb, vec3(1.0), u.waterM.w), hz), glint);
        }
        water = col;
    } else {
        // Today's walk from the entry and its terms; B's ribbon mirror from the march.
        RC_SEEN = BIT_WATER;
        let w = rcWaterWalk(r.o, d, max(r.t - 0.02, 0.0), tFloor + 0.05);
        if (w.t < 0.0) {
            mwDry(p, dry, life, centreDry, surf);
            return;
        }
        var tr = rcWaterTerms(r.o, d, w);
        if (tr.f > 0.0) { tr.refl = mwsMirror(tr.mo, rcMirrorRay(tr, d)); }
        var behind = dry.rgb;
        if (!lifeFront) { behind = life.rgb + (1.0 - life.a) * dry.rgb; }
        water = rcWaterCompose(w, tr, behind);
        trans = w.trans;
        zs = w.t * fk;
    }
    let cov = f32(nw) / f32(n);
    var base = dry.rgb;
    if (!lifeFront) { base = life.rgb + (1.0 - life.a) * dry.rgb; }
    var shown = mix(base, water, cov);
    if (lifeFront) { shown = life.rgb + (1.0 - life.a) * shown; }
    let alpha = life.a + (1.0 - life.a) * (dry.a + (1.0 - dry.a) * cov);
    textureStore(outFinal, p, vec4(shown, alpha));
    textureStore(outCentre, p, select(centreDry, vec4(water, 1.0), 2 * nw >= n));
    textureStore(outWater, p, vec4(zs, 0.0, 0.0, 0.0));
    textureStore(outWetSurface, p, mwWetSurface(surf, zs, mix(vec3(1.0), trans, cov)));
}

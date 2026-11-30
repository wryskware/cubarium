// GPU-WATER-D (from GPU-WATER-SPIKE): **the virtual pipes**, one hydraulic substep (`cubarium_rules::water::pipes`,
// sleep dropped). The CPU rule is already four column passes separated by barriers — scan,
// faces, limiter, apply — with no value depending on order, so each pass is one dispatch.
//
// What differs from the CPU, all by design:
// - **The step count is planned on the GPU** (`plan`): the CPU's Courant bound reads the first
//   scan's deepest column and the last call's fastest face; here both are atomic maxima and
//   `plan` writes the indirect arguments of steps 1..recorded (0 workgroups past the count), so
//   the CPU never reads anything back between substeps.
// - **Volumes are integers.** The limiter (each column, over its own outflows) floors each face's
//   limited volume to units and trims the total to the column's water over retention, so a
//   take never comes up short. The upstream column writes the one integer both sides read.
// - Heads, depths and discharges are f32, heads built relative (common.wgsl).

@group(1) @binding(0) var<storage, read_write> indirect: array<u32>;

var<workgroup> wg_max: atomic<u32>;

fn on_c(c: u32) -> bool {
    return (stk_get(c).x >> 16u) == 1u;
}

// ------------------------------------------------------------------ scan

// The column's supported stack: from the sky-open floor `b` up, the full cells, then the
// first cell that is not full. Returns the depth, cells, of an active column (else 0).
fn scan_col(c: u32) -> f32 {
    let b = sky_of(c);
    var on = 0u;
    var top = b;
    var frac = 0u;
    var depth = 0.0;
    if b < P.height {
        if has_wet(c, b) {
            var y = b;
            loop {
                if y >= P.height {
                    break;
                }
                if free[y * P.plane + c] < ONE {
                    break;
                }
                y = y + 1u;
            }
            top = y;
            if y < P.height {
                frac = free[y * P.plane + c];
            }
        }
        let deep = top > b || frac > 0u;
        let w = west(c);
        let s = south(c);
        let qc = q[c];
        var live = deep || qc.x != 0.0 || q[w].x != 0.0 || qc.y != 0.0;
        if !live && s != NONE {
            live = q[s].y != 0.0;
        }
        if live {
            on = 1u;
            depth = f32(top - b) + f32(frac) * INV_ONE;
        }
    }
    stk_set(c, vec2<u32>(top | (on << 16u), frac));
    return depth;
}

@compute @workgroup_size(64)
fn scan_first(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    if li == 0u {
        atomicStore(&wg_max, 0u);
    }
    workgroupBarrier();
    if gid.x < P.plane {
        let d = scan_col(gid.x);
        if d > 0.0 {
            atomicMax(&wg_max, bitcast<u32>(d));
        }
    }
    workgroupBarrier();
    if li == 0u {
        let m = atomicLoad(&wg_max);
        if m > 0u {
            atomicMax(&glob[G_DEEPEST], m);
        }
    }
}

@compute @workgroup_size(64)
fn scan(@builtin(global_invocation_id) gid: vec3<u32>) {
    if gid.x < P.plane {
        _ = scan_col(gid.x);
    }
}

// ------------------------------------------------------------------ plan

@compute @workgroup_size(1)
fn plan() {
    let deepest = bitcast<f32>(atomicLoad(&glob[G_DEEPEST]));
    atomicStore(&glob[G_DEEPEST], 0u);
    // The last call's fastest face; this call's faces raise it again from zero.
    let speed = bitcast<f32>(atomicLoad(&glob[G_SPEED]));
    atomicStore(&glob[G_SPEED], 0u);
    let fastest = max(speed, sqrt(GRAVITY * deepest * P.voxel_m));
    let want = P.dt * fastest / (P.cfl * P.voxel_m);
    var steps = 1u;
    if want > 1.0 {
        steps = clamp(u32(ceil(min(want, 65536.0))), 1u, max(P.max_steps, 1u));
    }
    if steps > P.recorded {
        atomicAdd(&glob[G_OVERFLOW], 1u);
    }
    atomicStore(&glob[G_STEPS], steps);
    atomicStore(&glob[G_SUB], bitcast<u32>(P.dt / f32(steps)));
    atomicAdd(&glob[G_STEPS_TOTAL], min(steps, P.recorded));
    // Slots 1..recorded: every column for step k (0 past the count).
    for (var k = 1u; k < P.recorded; k = k + 1u) {
        var g = 0u;
        if k < steps {
            g = P.groups;
        }
        indirect[k * 3u] = g;
        indirect[k * 3u + 1u] = 1u;
        indirect[k * 3u + 2u] = 1u;
    }
}

// ------------------------------------------------------------------ faces

struct Side {
    bed: u32,
    row: u32,
    frac: u32,
    mat: u32,
}

// SHADER-3070: one return (`surface_of`'s note).
fn side_of(c: u32) -> Side {
    let b = sky_of(c);
    let st = stk_get(c);
    var s = Side(b, b, 0u, mat_of(c));
    if (st.x >> 16u) == 1u {
        s = Side(b, st.x & 0xffffu, st.y, s.mat);
    }
    return s;
}

// (ra + fa) - (rb + fb), cells, exact before the one rounding to f32.
fn head_diff(ra: u32, fa: u32, rb: u32, fb: u32) -> f32 {
    let dr = i32(ra) - i32(rb);
    let df = i32(fa) - i32(fb);
    if dr >= -1 && dr <= 1 {
        return f32(dr * i32(ONE) + df) * INV_ONE;
    }
    return f32(dr) + f32(df) * INV_ONE;
}

fn retain_of(m: u32) -> f32 {
    if m == 1u {
        return P.retain_soil;
    }
    return P.retain_rock;
}

fn manning_of(m: u32) -> f32 {
    if m == 1u {
        return P.manning_soil;
    }
    return P.manning_rock;
}

// `cubarium_rules::water::pipes::face`: the new discharge from `a` to `b`, m^2/s, and the
// flow depth it was computed over, m.
fn face(q_old: f32, q_line: f32, a: Side, b: Side, dt: f32) -> vec2<f32> {
    let zf = max(a.bed, b.bed);
    // Each surface clamped up to the sill.
    var ar = a.row;
    var af = a.frac;
    if a.row < zf {
        ar = zf;
        af = 0u;
    }
    var br = b.row;
    var bf = b.frac;
    if b.row < zf {
        br = zf;
        bf = 0u;
    }
    let d = head_diff(ar, af, br, bf);
    var hr = ar;
    var hfr = af;
    if d < 0.0 {
        hr = br;
        hfr = bf;
    }
    let hf = f32(hr - zf) + f32(hfr) * INV_ONE;
    let a_up = d >= 0.0;
    var mat = b.mat;
    var sill_up = true;
    if a.bed > b.bed {
        mat = a.mat;
        sill_up = a_up;
    } else if b.bed > a.bed {
        mat = b.mat;
        sill_up = !a_up;
    } else if a_up {
        mat = a.mat;
    }
    var hc = hf;
    if sill_up {
        hc = hf - retain_of(mat);
    }
    if !(hc > max(P.hold, 0.0)) {
        return vec2<f32>(0.0, 0.0);
    }
    let h = hc * P.voxel_m;
    var s = 0.0;
    if abs(d) > P.deadband {
        s = d;
    }
    let qt = P.theta * q_old + (1.0 - P.theta) * q_line;
    let n = manning_of(mat);
    let h73 = h * h * pow(h, 1.0 / 3.0);
    var damp = P.damping;
    if P.damping_depth > 0.0 {
        damp = P.damping * min(h / P.damping_depth, 1.0);
    }
    var qn = (qt + GRAVITY * h * dt * s) / (1.0 + GRAVITY * dt * n * n * abs(qt) / h73 + damp * dt);
    if s == 0.0 && (abs(qn) <= P.q_stop || abs(qn) * dt / (P.voxel_m * P.voxel_m) <= P.deadband) {
        qn = 0.0;
    }
    if P.froude_max > 0.0 {
        let cap = P.froude_max * h * sqrt(GRAVITY * h);
        qn = clamp(qn, -cap, cap);
    }
    // Only water standing above the sill crosses it: the unclamped surface upstream.
    var above = 0.0;
    if qn > 0.0 {
        above = f32(i32(a.row) - i32(zf)) + f32(a.frac) * INV_ONE;
    } else {
        above = f32(i32(b.row) - i32(zf)) + f32(b.frac) * INV_ONE;
    }
    if !(above > 0.0) {
        return vec2<f32>(0.0, h);
    }
    let most = above * P.voxel_m * P.voxel_m / dt;
    return vec2<f32>(clamp(qn, -most, most), h);
}

fn line(own: f32, before: f32, after: f32) -> f32 {
    var b = own;
    if before != 0.0 {
        b = before;
    }
    var a = own;
    if after != 0.0 {
        a = after;
    }
    return 0.5 * (b + a);
}

fn speed_of(qv: f32, h: f32) -> f32 {
    if h > 0.0 {
        return abs(qv) / h + sqrt(GRAVITY * h);
    }
    return 0.0;
}

fn faces_col(c: u32, dt: f32) -> f32 {
    let e = east(c);
    let w = west(c);
    let sc = side_of(c);
    let oc = on_c(c);
    let qc = q[c];
    var fastest = 0.0;
    var qx = 0.0;
    if P.width > 1u && (oc || on_c(e)) && sc.bed < P.height && sky_of(e) < P.height {
        let r = face(qc.x, line(qc.x, q[w].x, q[e].x), sc, side_of(e), dt);
        qx = r.x;
        fastest = max(fastest, speed_of(r.x, r.y));
    }
    var qz = 0.0;
    let n = north(c);
    if n != NONE {
        if (oc || on_c(n)) && sc.bed < P.height && sky_of(n) < P.height {
            let s = south(c);
            var before = qc.y;
            if s != NONE {
                before = q[s].y;
            }
            var after = qc.y;
            if north(n) != NONE {
                after = q[n].y;
            }
            let r = face(qc.y, line(qc.y, before, after), sc, side_of(n), dt);
            qz = r.x;
            fastest = max(fastest, speed_of(r.x, r.y));
        }
    }
    nq_set(c, vec2<f32>(qx, qz));
    return fastest;
}

@compute @workgroup_size(64)
fn faces(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    if li == 0u {
        atomicStore(&wg_max, 0u);
    }
    workgroupBarrier();
    let c = gid.x;
    if c < P.plane {
        let f = faces_col(c, bitcast<f32>(atomicLoad(&glob[G_SUB])));
        if f > 0.0 {
            atomicMax(&wg_max, bitcast<u32>(f));
        }
    }
    workgroupBarrier();
    if li == 0u {
        let m = atomicLoad(&wg_max);
        if m > 0u {
            atomicMax(&glob[G_SPEED], m);
        }
    }
}

// ------------------------------------------------------------------ limiter

@compute @workgroup_size(64)
fn limit(@builtin(global_invocation_id) gid: vec3<u32>) {
    let c = gid.x;
    if c >= P.plane {
        return;
    }
    let dt = bitcast<f32>(atomicLoad(&glob[G_SUB]));
    let w = west(c);
    let n = north(c);
    let s = south(c);
    let k = dt / (P.voxel_m * P.voxel_m);
    let nc = nq_get(c);
    var qe = 0.0;
    if nc.x > 0.0 {
        qe = nc.x;
    }
    var qw = 0.0;
    let nw = nq_get(w).x;
    if nw < 0.0 {
        qw = -nw;
    }
    var qn = 0.0;
    if n != NONE && nc.y > 0.0 {
        qn = nc.y;
    }
    var qs = 0.0;
    if s != NONE {
        let ns = nq_get(s).y;
        if ns < 0.0 {
            qs = -ns;
        }
    }
    let out = qe + qw + qn + qs;
    var l = 1.0;
    var ve = ZERO64;
    var vn = ZERO64;
    var vw = ZERO64;
    var vs = ZERO64;
    if out > 0.0 {
        let st = stk_get(c);
        let b = sky_of(c);
        let m = mat_of(c);
        var depth_u = ZERO64;
        var depth = 0.0;
        if (st.x >> 16u) == 1u {
            let top = st.x & 0xffffu;
            depth_u = add64_u32(rows64(top - b), st.y);
            depth = f32(top - b) + f32(st.y) * INV_ONE;
        }
        var retain_u = P.retain_units_rock;
        if m == 1u {
            retain_u = P.retain_units_soil;
        }
        let avail = max(depth - retain_of(m), 0.0);
        let avail_u = sub_floor64(depth_u, w64(retain_u));
        let vol = out * k;
        if vol > avail {
            l = avail / vol;
        }
        ve = units_of(qe * l * k);
        vn = units_of(qn * l * k);
        vw = units_of(qw * l * k);
        vs = units_of(qs * l * k);
        // Exactly no more than the column holds over its retention.
        let tot = add64(add64(ve, vn), add64(vw, vs));
        var excess = sub_floor64(tot, avail_u);
        if !is_zero64(excess) {
            // Each face gives min(its volume, the excess): `sub_floor64` both ways (int64.wgsl).
            var v0 = ve;
            ve = sub_floor64(v0, excess);
            excess = sub_floor64(excess, v0);
            v0 = vn;
            vn = sub_floor64(v0, excess);
            excess = sub_floor64(excess, v0);
            v0 = vw;
            vw = sub_floor64(v0, excess);
            excess = sub_floor64(excess, v0);
            vs = sub_floor64(vs, excess);
        }
    }
    lam_set(c, l);
    outv_set(c, 0u, ve);
    outv_set(c, 1u, vn);
    outv_set(c, 2u, vw);
    outv_set(c, 3u, vs);
}

// ------------------------------------------------------------------ apply

// Add `amount` units from row `row` upward, filling each cell to full; what does not fit
// under the ceiling is returned.
fn add_col(c: u32, row: u32, amount: W64) -> W64 {
    var left = amount;
    var y = row;
    loop {
        if is_zero64(left) || y >= P.height {
            break;
        }
        let f = free[y * P.plane + c];
        if f < ONE {
            let room = ONE - f;
            var t = room;
            if lt64(left, w64(room)) {
                t = left.x;
            }
            put(c, y, f, f + t);
            left = sub_floor64(left, w64(room));
        }
        y = y + 1u;
    }
    return left;
}

// Take `amount` units from row `row` downward to `bed`.
fn take_col(c: u32, row: u32, bed: u32, amount: W64) {
    var left = amount;
    var y = min(row, P.height - 1u);
    loop {
        let f = free[y * P.plane + c];
        if f > 0u {
            var t = f;
            if lt64(left, w64(f)) {
                t = left.x;
            }
            put(c, y, f, f - t);
            left = sub_floor64(left, w64(f));
        }
        if is_zero64(left) || y <= bed {
            break;
        }
        y = y - 1u;
    }
    if !is_zero64(left) {
        glob_add64(G_SHORT_LO, G_SHORT_HI, left);
    }
}

struct Inflow {
    surf: W64,
    n: u32,
    rows: array<u32, 4>,
    vols: array<W64, 4>,
}

// Water `v` arriving from column `src`: onto the surface if the column's own surface stands at or
// over the face's sill, else over the lip at the sill row.
fn arrive(inf: ptr<function, Inflow>, v: W64, c_sky: u32, tc: u32, src: u32) {
    let zf = max(c_sky, sky_of(src));
    if tc >= zf {
        (*inf).surf = add64((*inf).surf, v);
    } else {
        let j = (*inf).n;
        (*inf).rows[j] = zf;
        (*inf).vols[j] = v;
        (*inf).n = j + 1u;
    }
}

@compute @workgroup_size(64)
fn apply(@builtin(global_invocation_id) gid: vec3<u32>) {
    let c = gid.x;
    if c >= P.plane {
        return;
    }
    let e = east(c);
    let w = west(c);
    let n = north(c);
    let s = south(c);
    let nc = nq_get(c);
    let lc = lam_get(c);
    let st = stk_get(c);
    let b = sky_of(c);
    var tc = b;
    if (st.x >> 16u) == 1u {
        tc = st.x & 0xffffu;
    }
    var inflow = Inflow(ZERO64, 0u, array<u32, 4>(0u, 0u, 0u, 0u), array<W64, 4>(ZERO64, ZERO64, ZERO64, ZERO64));
    var out = ZERO64;
    let previous_q = q[c];
    var qnew = previous_q;
    // The +x face, owned.
    var lim = 0.0;
    if nc.x > 0.0 {
        lim = nc.x * lc;
        out = add64(out, outv_get(c, 0u));
    } else if nc.x < 0.0 {
        lim = nc.x * lam_get(e);
        arrive(&inflow, outv_get(e, 2u), b, tc, e);
    }
    qnew.x = lim;
    // The +z face, owned (a torus's last row owns the seam face).
    if n != NONE {
        var limz = 0.0;
        if nc.y > 0.0 {
            limz = nc.y * lc;
            out = add64(out, outv_get(c, 1u));
        } else if nc.y < 0.0 {
            limz = nc.y * lam_get(n);
            arrive(&inflow, outv_get(n, 3u), b, tc, n);
        }
        qnew.y = limz;
    }
    // The -x face, the western neighbour's.
    let nw = nq_get(w).x;
    if nw > 0.0 {
        arrive(&inflow, outv_get(w, 0u), b, tc, w);
    } else if nw < 0.0 {
        out = add64(out, outv_get(c, 2u));
    }
    // The -z face, the southern neighbour's.
    if s != NONE {
        let ns = nq_get(s).y;
        if ns > 0.0 {
            arrive(&inflow, outv_get(s, 1u), b, tc, s);
        } else if ns < 0.0 {
            out = add64(out, outv_get(c, 3u));
        }
    }
    if P.io_q_dirty != 0u && any(bitcast<vec2<u32>>(qnew) != bitcast<vec2<u32>>(previous_q)) {
        io[P.io_q_dirty + c] = 2u;
    }
    q[c] = qnew;
    if is_zero64(out) && is_zero64(inflow.surf) && inflow.n == 0u {
        return;
    }
    var left = ZERO64;
    if gt64(inflow.surf, out) {
        left = add64(left, add_col(c, tc, sub64(inflow.surf, out)));
    } else if gt64(out, inflow.surf) {
        take_col(c, tc, b, sub64(out, inflow.surf));
    }
    for (var j = 0u; j < inflow.n; j = j + 1u) {
        left = add64(left, add_col(c, inflow.rows[j], inflow.vols[j]));
    }
    unplace(c, left);
}

// GPU-WATER-SPIKE: **the virtual pipes**, one hydraulic substep (`cubarium_rules::water::pipes`,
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
var<workgroup> wg_count: atomic<u32>;
var<workgroup> wg_base: u32;

fn on_c(c: u32) -> bool {
    return (stk[c].x >> 16u) == 1u;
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
    stk[c] = vec2<u32>(top | (on << 16u), frac);
    return depth;
}

@compute @workgroup_size(64)
fn scan_first(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    if li == 0u {
        atomicStore(&wg_max, 0u);
    }
    if gid.x == 0u {
        atomicStore(&glob[G_LIST_LEN], 0u);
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
    if gid.x == 0u {
        atomicStore(&glob[G_LIST_LEN], 0u);
    }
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
    // Slots 1..recorded: every column for step k (0 past the count). Slots recorded + k: the
    // list passes of step k, which `args` fills once step k's gather has run (0 until then, so
    // a step that never runs leaves its list passes empty).
    for (var k = 0u; k < P.recorded; k = k + 1u) {
        var g = 0u;
        if k < steps {
            g = P.groups;
        }
        if k > 0u {
            indirect[k * 3u] = g;
            indirect[k * 3u + 1u] = 1u;
            indirect[k * 3u + 2u] = 1u;
        }
        let l = (P.recorded + k) * 3u;
        indirect[l] = 0u;
        indirect[l + 1u] = 1u;
        indirect[l + 2u] = 1u;
    }
    atomicStore(&glob[G_CURSOR], 0u);
}

// List mode, after each step's gather: the workgroups the step's faces, limiter and apply
// run over the list. Dispatched directly for every recorded step (it writes the buffer the
// steps are dispatched from, so it cannot be dispatched from it); the k-th call is step k, and
// a step past the plan's count leaves its list passes at zero workgroups.
@compute @workgroup_size(1)
fn args() {
    let k = atomicAdd(&glob[G_CURSOR], 1u);
    if k >= atomicLoad(&glob[G_STEPS]) {
        return;
    }
    let n = atomicLoad(&glob[G_LIST_LEN]);
    indirect[(P.recorded + k) * 3u] = (n + WG - 1u) / WG;
}

// ------------------------------------------------------------------ gather (list mode)

// Every column that is on or has an on neighbour: the columns whose faces, limiter or apply
// can do anything this step. The rest get a zero discharge on their two faces, as the dense
// faces pass would write.
@compute @workgroup_size(64)
fn gather(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    if li == 0u {
        atomicStore(&wg_count, 0u);
    }
    workgroupBarrier();
    let c = gid.x;
    var take = false;
    if c < P.plane {
        take = on_c(c) || on_c(east(c)) || on_c(west(c));
        let n = north(c);
        let s = south(c);
        if !take && n != NONE {
            take = on_c(n);
        }
        if !take && s != NONE {
            take = on_c(s);
        }
        if !take {
            nq[c] = vec2<f32>(0.0, 0.0);
        }
    }
    var slot = 0u;
    if take {
        slot = atomicAdd(&wg_count, 1u);
    }
    workgroupBarrier();
    if li == 0u {
        let n = atomicLoad(&wg_count);
        wg_base = atomicAdd(&glob[G_LIST_LEN], n);
        atomicAdd(&glob[G_LISTED], n);
    }
    workgroupBarrier();
    if take {
        list[wg_base + slot] = c;
    }
}

// ------------------------------------------------------------------ faces

struct Side {
    bed: u32,
    row: u32,
    frac: u32,
    mat: u32,
}

fn side_of(c: u32) -> Side {
    let b = sky_of(c);
    let st = stk[c];
    if (st.x >> 16u) == 1u {
        return Side(b, st.x & 0xffffu, st.y, mat_of(c));
    }
    return Side(b, b, 0u, mat_of(c));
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
    nq[c] = vec2<f32>(qx, qz);
    return fastest;
}

@compute @workgroup_size(64)
fn faces(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    if li == 0u {
        atomicStore(&wg_max, 0u);
    }
    workgroupBarrier();
    let c = column_of(gid.x);
    if c != NONE {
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
    let c = column_of(gid.x);
    if c == NONE {
        return;
    }
    let dt = bitcast<f32>(atomicLoad(&glob[G_SUB]));
    let w = west(c);
    let n = north(c);
    let s = south(c);
    let k = dt / (P.voxel_m * P.voxel_m);
    let nc = nq[c];
    var qe = 0.0;
    if nc.x > 0.0 {
        qe = nc.x;
    }
    var qw = 0.0;
    let nw = nq[w].x;
    if nw < 0.0 {
        qw = -nw;
    }
    var qn = 0.0;
    if n != NONE && nc.y > 0.0 {
        qn = nc.y;
    }
    var qs = 0.0;
    if s != NONE {
        let ns = nq[s].y;
        if ns < 0.0 {
            qs = -ns;
        }
    }
    let out = qe + qw + qn + qs;
    var l = 1.0;
    var ve = 0lu;
    var vn = 0lu;
    var vw = 0lu;
    var vs = 0lu;
    if out > 0.0 {
        let st = stk[c];
        let b = sky_of(c);
        let m = mat_of(c);
        var depth_u = 0lu;
        var depth = 0.0;
        if (st.x >> 16u) == 1u {
            let top = st.x & 0xffffu;
            depth_u = u64(top - b) * u64(ONE) + u64(st.y);
            depth = f32(top - b) + f32(st.y) * INV_ONE;
        }
        var retain_u = P.retain_units_rock;
        if m == 1u {
            retain_u = P.retain_units_soil;
        }
        let avail = max(depth - retain_of(m), 0.0);
        var avail_u = 0lu;
        if depth_u > u64(retain_u) {
            avail_u = depth_u - u64(retain_u);
        }
        let vol = out * k;
        if vol > avail {
            l = avail / vol;
        }
        ve = units_of(qe * l * k);
        vn = units_of(qn * l * k);
        vw = units_of(qw * l * k);
        vs = units_of(qs * l * k);
        // Exactly no more than the column holds over its retention.
        let tot = ve + vn + vw + vs;
        if tot > avail_u {
            var excess = tot - avail_u;
            var t = min(ve, excess);
            ve = ve - t;
            excess = excess - t;
            t = min(vn, excess);
            vn = vn - t;
            excess = excess - t;
            t = min(vw, excess);
            vw = vw - t;
            excess = excess - t;
            t = min(vs, excess);
            vs = vs - t;
        }
    }
    lam[c] = l;
    let o = c * 4u;
    outv[o] = set_u64(ve);
    outv[o + 1u] = set_u64(vn);
    outv[o + 2u] = set_u64(vw);
    outv[o + 3u] = set_u64(vs);
}

// ------------------------------------------------------------------ apply

// Add `amount` units from row `row` upward, filling each cell to full; what does not fit
// under the ceiling is returned.
fn add_col(c: u32, row: u32, amount: u64) -> u64 {
    var left = amount;
    var y = row;
    loop {
        if left == 0lu || y >= P.height {
            break;
        }
        let f = free[y * P.plane + c];
        if f < ONE {
            let room = ONE - f;
            var t = room;
            if left < u64(room) {
                t = u32(left);
            }
            put(c, y, f, f + t);
            left = left - u64(t);
        }
        y = y + 1u;
    }
    return left;
}

// Take `amount` units from row `row` downward to `bed`.
fn take_col(c: u32, row: u32, bed: u32, amount: u64) {
    var left = amount;
    var y = min(row, P.height - 1u);
    loop {
        let f = free[y * P.plane + c];
        if f > 0u {
            var t = f;
            if left < u64(f) {
                t = u32(left);
            }
            put(c, y, f, f - t);
            left = left - u64(t);
        }
        if left == 0lu || y <= bed {
            break;
        }
        y = y - 1u;
    }
    if left > 0lu {
        add_u64(G_SHORT_LO, G_SHORT_HI, left);
    }
}

struct Inflow {
    surf: u64,
    n: u32,
    rows: array<u32, 4>,
    vols: array<u64, 4>,
}

// Water `v` arriving from column `src`: onto the surface if the column's own surface stands at or
// over the face's sill, else over the lip at the sill row.
fn arrive(acc: ptr<function, Inflow>, v: u64, c_sky: u32, tc: u32, src: u32) {
    let zf = max(c_sky, sky_of(src));
    if tc >= zf {
        (*acc).surf = (*acc).surf + v;
    } else {
        let j = (*acc).n;
        (*acc).rows[j] = zf;
        (*acc).vols[j] = v;
        (*acc).n = j + 1u;
    }
}

@compute @workgroup_size(64)
fn apply(@builtin(global_invocation_id) gid: vec3<u32>) {
    let c = column_of(gid.x);
    if c == NONE {
        return;
    }
    let e = east(c);
    let w = west(c);
    let n = north(c);
    let s = south(c);
    let nc = nq[c];
    let lc = lam[c];
    let st = stk[c];
    let b = sky_of(c);
    var tc = b;
    if (st.x >> 16u) == 1u {
        tc = st.x & 0xffffu;
    }
    var acc = Inflow(0lu, 0u, array<u32, 4>(0u, 0u, 0u, 0u), array<u64, 4>(0lu, 0lu, 0lu, 0lu));
    var out = 0lu;
    var qnew = q[c];
    // The +x face, owned.
    var lim = 0.0;
    if nc.x > 0.0 {
        lim = nc.x * lc;
        out = out + get_u64(outv[c * 4u]);
    } else if nc.x < 0.0 {
        lim = nc.x * lam[e];
        arrive(&acc, get_u64(outv[e * 4u + 2u]), b, tc, e);
    }
    qnew.x = lim;
    // The +z face, owned (a torus's last row owns the seam face).
    if n != NONE {
        var limz = 0.0;
        if nc.y > 0.0 {
            limz = nc.y * lc;
            out = out + get_u64(outv[c * 4u + 1u]);
        } else if nc.y < 0.0 {
            limz = nc.y * lam[n];
            arrive(&acc, get_u64(outv[n * 4u + 3u]), b, tc, n);
        }
        qnew.y = limz;
    }
    // The -x face, the western neighbour's.
    let nw = nq[w].x;
    if nw > 0.0 {
        arrive(&acc, get_u64(outv[w * 4u]), b, tc, w);
    } else if nw < 0.0 {
        out = out + get_u64(outv[c * 4u + 2u]);
    }
    // The -z face, the southern neighbour's.
    if s != NONE {
        let ns = nq[s].y;
        if ns > 0.0 {
            arrive(&acc, get_u64(outv[s * 4u + 1u]), b, tc, s);
        } else if ns < 0.0 {
            out = out + get_u64(outv[c * 4u + 3u]);
        }
    }
    q[c] = qnew;
    if out == 0lu && acc.surf == 0lu && acc.n == 0u {
        return;
    }
    var left = 0lu;
    if acc.surf > out {
        left = left + add_col(c, tc, acc.surf - out);
    } else if out > acc.surf {
        take_col(c, tc, b, out - acc.surf);
    }
    for (var j = 0u; j < acc.n; j = j + 1u) {
        left = left + add_col(c, acc.rows[j], acc.vols[j]);
    }
    if left > 0lu {
        add_u64(G_UNPLACED_LO, G_UNPLACED_HI, left);
    }
}

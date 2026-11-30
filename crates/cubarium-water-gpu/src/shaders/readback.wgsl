// GPU-WATER-D (from GPU-WATER-SPIKE): the tick's one readback. Every cell a kernel wrote this tick (the changed
// rows) goes into one list of (cell index, fill units), and the changed rows clear for the
// next tick. One atomic per workgroup places each workgroup's run of entries; past `cap` an
// entry is counted but not written (the host then reads the whole state once).

var<workgroup> wg_n: atomic<u32>;
var<workgroup> wg_at: u32;

@compute @workgroup_size(64)
fn compact(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    if li == 0u {
        atomicStore(&wg_n, 0u);
    }
    workgroupBarrier();
    let c = gid.x;
    var count = 0u;
    if c < P.plane {
        for (var w = 0u; w < P.words; w = w + 1u) {
            count = count + countOneBits(masks[c * P.words + w]);
        }
    }
    var off = 0u;
    if count > 0u {
        off = atomicAdd(&wg_n, count);
    }
    workgroupBarrier();
    if li == 0u {
        wg_at = atomicAdd(&glob[G_DELTAS], atomicLoad(&wg_n));
    }
    workgroupBarrier();
    if count > 0u {
        var j = wg_at + off;
        for (var w = 0u; w < P.words; w = w + 1u) {
            let wi = c * P.words + w;
            var m = masks[wi];
            masks[wi] = 0u;
            loop {
                if m == 0u {
                    break;
                }
                let bt = firstTrailingBit(m);
                m = m & (m - 1u);
                let i = (w * 32u + bt) * P.plane + c;
                if j < P.cap {
                    io[2u * j] = i;
                    io[2u * j + 1u] = free[i];
                }
                j = j + 1u;
            }
        }
    }
}

// ------------------------------------------------------------------ the audit (GPU-WATER-FIX)

// With `Options::audit` the tick sums the device's water after each phase (`audit_zero`, then
// `audit_sum`, then that phase's book): each book adds the change since the last to its phase's
// total in `glob`, so the readback says which phase made or lost water. Phases: 0 the CPU's
// writes, 1 rain, 2 evaporation, 3 infiltration, 4 fall, 5 the spring, 6 the pipes, 7 the local
// rule. Diagnostic only: it costs a pass over every cell a phase.

var<workgroup> wg_audit: array<W64, 64>;

@compute @workgroup_size(1)
fn audit_zero() {
    glob_store64(G_AUDIT_T_LO, G_AUDIT_T_HI, ZERO64);
}

@compute @workgroup_size(64)
fn audit_sum(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let c = gid.x;
    var t = ZERO64;
    if c < P.plane {
        for (var y = 0u; y < P.height; y = y + 1u) {
            t = add64_u32(t, free[y * P.plane + c]);
        }
    }
    wg_audit[li] = t;
    workgroupBarrier();
    if li == 0u {
        var s = ZERO64;
        for (var k = 0u; k < 64u; k = k + 1u) {
            s = add64(s, wg_audit[k]);
        }
        glob_add64(G_AUDIT_T_LO, G_AUDIT_T_HI, s);
    }
}

fn audit_book(k: u32) {
    let t = glob_load64(G_AUDIT_T_LO, G_AUDIT_T_HI);
    let prev = glob_load64(G_AUDIT_PREV_LO, G_AUDIT_PREV_HI);
    let o = G_AUDIT_PHASES + 2u * k;
    glob_store64(o, o + 1u, add64(glob_load64(o, o + 1u), sub64(t, prev)));
    glob_store64(G_AUDIT_PREV_LO, G_AUDIT_PREV_HI, t);
}

@compute @workgroup_size(1)
fn audit_start() {
    let t = glob_load64(G_AUDIT_T_LO, G_AUDIT_T_HI);
    glob_store64(G_AUDIT_START_LO, G_AUDIT_START_HI, t);
    glob_store64(G_AUDIT_PREV_LO, G_AUDIT_PREV_HI, t);
}

@compute @workgroup_size(1)
fn audit_writes() {
    audit_book(0u);
}

@compute @workgroup_size(1)
fn audit_rain() {
    audit_book(1u);
}

@compute @workgroup_size(1)
fn audit_evap() {
    audit_book(2u);
}

@compute @workgroup_size(1)
fn audit_infil() {
    audit_book(3u);
}

@compute @workgroup_size(1)
fn audit_fall() {
    audit_book(4u);
}

@compute @workgroup_size(1)
fn audit_spring() {
    audit_book(5u);
}

@compute @workgroup_size(1)
fn audit_pipes() {
    audit_book(6u);
}

@compute @workgroup_size(1)
fn audit_local() {
    audit_book(7u);
}

// A different group-1 buffer from the pipe plan's indirect arguments. Only this
// entry point binds the checkpoint. Each changed face reaches both rotating buffers.
@group(1) @binding(0) var<storage, read_write> checkpoint_q: array<vec2<f32>>;

@compute @workgroup_size(64)
fn publish_q(@builtin(global_invocation_id) gid: vec3<u32>) {
    let c = gid.x;
    if c < P.plane {
        let dirty = io[P.io_q_dirty + c];
        if dirty > 0u {
            checkpoint_q[c] = q[c];
            io[P.io_q_dirty + c] = dirty - 1u;
        }
    }
}

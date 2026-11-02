// GPU-WATER-D (from GPU-WATER-SPIKE): **fall**, one thread a column (`cubarium_rules::water::column::fall`
// through `host::fall_free`, sleep dropped).
//
// Every wet cell of the column's snapshot (its wet rows at the start of the call, lowest
// first) hands what it can to the void cell below. The rule is sequential up a column — a
// cell's room below depends on what the cell below has just handed on — and independent
// across columns, so one thread walks one column bottom-up, exactly as the CPU does. Each
// mask word is read just before it is visited: a visit changes only its own word and the
// one below it (already visited), so this is the call's snapshot, as on the CPU.

@compute @workgroup_size(64)
fn fall(@builtin(global_invocation_id) gid: vec3<u32>) {
    let c = gid.x;
    if c >= P.plane {
        return;
    }
    let base = c * P.words;
    for (var w = 0u; w < P.words; w = w + 1u) {
        var snap = wet[base + w];
        loop {
            if snap == 0u {
                break;
            }
            let b = firstTrailingBit(snap);
            snap = snap & (snap - 1u);
            let y = w * 32u + b;
            // The bottom row has nowhere to fall to.
            if y == 0u {
                continue;
            }
            let i = y * P.plane + c;
            let f = free[i];
            if f == 0u {
                continue;
            }
            let yb = y - 1u;
            if is_solid(c, yb) {
                continue;
            }
            let fb = free[i - P.plane];
            let m = min(f, ONE - min(fb, ONE));
            if m == 0u {
                continue;
            }
            put(c, yb, fb, fb + m);
            put(c, y, f, f - m);
        }
    }
}

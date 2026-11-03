// GPU-WATER-RAIN: u64 min, max and division written out with compares, shifts and
// subtractions, never the builtin `min` / `max` / `/` on u64 (`GLSL.std.450 UMin` / `UMax`,
// `OpUDiv` on 64-bit integers in the SPIR-V).
//
// Why: on the 5090 (NVIDIA 615.71) the rain's share `min(left / n, u64(ONE))` came out as a
// whole cell where it should have been `left / n` units (W5 under a downpour: 30,064 units a
// sky cell), so every sky cell filled to its room while the CPU booked only the reservation:
// tick 0's device rain was 225,667,854,985,711 units, every sky cell's room to the unit,
// against a reservation of 7,881,299,347. The reservation and the sky cells were right on the
// host, the naga SPIR-V is right, and the audit's u64 adds, subtractions, compares, loads and
// stores read true on the device; the share's builtin u64 `min` against a constant and `/`
// are what is left. `tests/gpu_int64.rs` holds these helpers and the builtins against the
// CPU on the device and names any builtin that differs. Every u64 min, max and division in
// the water's kernels goes through here.

fn min64(a: u64, b: u64) -> u64 {
    if a < b {
        return a;
    }
    return b;
}

fn max64(a: u64, b: u64) -> u64 {
    if a > b {
        return a;
    }
    return b;
}

// `a / b`, floored (0 for `b == 0`). Both under 2^32: the u32 division; otherwise binary long
// division, one bit a step (the remainder stays under `2b`, so `b` under 2^63 never wraps it).
fn div64(a: u64, b: u64) -> u64 {
    if b == 0lu || a < b {
        return 0lu;
    }
    if (a >> 32u) == 0lu {
        return u64(u32(a) / u32(b));
    }
    var q = 0lu;
    var r = 0lu;
    for (var k = 64u; k > 0u; k = k - 1u) {
        let i = k - 1u;
        r = (r << 1u) | ((a >> i) & 1lu);
        if r >= b {
            r = r - b;
            q = q | (1lu << i);
        }
    }
    return q;
}

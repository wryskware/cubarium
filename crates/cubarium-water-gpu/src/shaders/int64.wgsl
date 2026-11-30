// WATER-U32 (2026-11-03, Wrysk "yeah do 1"): the water's 64-bit maths by hand on u32 halves.
// No kernel uses a native `u64` (or `i64`): every 64-bit quantity is a `W64`, a `vec2<u32>` of
// (lo, hi) halves, and every add, subtraction, compare, min, max, division, shift, product and
// conversion is written out here on u32s with the carry and borrow explicit. So the water asks
// a device for no `SHADER_INT64`, and no driver's 64-bit lowering is in the path at all.
// `tests/u64_free.rs` walks every kernel and fails on any 64-bit scalar; `tests/it/gpu_int64.rs`
// holds these helpers against Rust's u64 on the device.
//
// Why: consumer GPUs have no 64-bit integer ALU, so every driver emulates u64 on u32 pairs, and
// two of them got it wrong within two days:
//
// GPU-WATER-RAIN: on the 5090 (NVIDIA 615.71) the rain's share `min(left / n, u64(ONE))` came
// out as a whole cell where it should have been `left / n` units (W5 under a downpour: 30,064
// units a sky cell), so every sky cell filled to its room while the CPU booked only the
// reservation (tick 0's device rain 225,667,854,985,711 units against a reservation of
// 7,881,299,347). The builtin u64 `min` against a constant and `/` were what was left.
//
// WARDIAN-FLOOD: on the RTX 3070 (NVIDIA 615.78.08) a u64 subtraction floored at zero came out
// wrong in every form a compiler can read as one saturating subtraction (`a - min(a, b)`,
// `a - select(a, b, b < a)`, `if b >= a { 0 } else { a - b }`): the high half garbage, or the
// low half copied into it, or 0. The rain's `left - min64(taken, left)` kept the reservation's
// low half and gained a high one, so every sky cell filled to its room (+52,000 cells a tick on
// wardian's World 2).
//
// The values are the u64 ones exactly: this is a representation, not a rule change.

// A 64-bit unsigned value as (lo, hi) u32 halves.
alias W64 = vec2<u32>;

const ZERO64: W64 = W64(0u, 0u);

// u32 -> W64.
fn w64(v: u32) -> W64 {
    return W64(v, 0u);
}

// W64 -> u32, saturating at 2^32 - 1.
fn sat_u32(a: W64) -> u32 {
    return select(a.x, 0xffffffffu, a.y != 0u);
}

fn is_zero64(a: W64) -> bool {
    return (a.x | a.y) == 0u;
}

fn eq64(a: W64, b: W64) -> bool {
    return a.x == b.x && a.y == b.y;
}

fn lt64(a: W64, b: W64) -> bool {
    return a.y < b.y || (a.y == b.y && a.x < b.x);
}

fn le64(a: W64, b: W64) -> bool {
    return a.y < b.y || (a.y == b.y && a.x <= b.x);
}

fn gt64(a: W64, b: W64) -> bool {
    return lt64(b, a);
}

fn ge64(a: W64, b: W64) -> bool {
    return le64(b, a);
}

fn min64(a: W64, b: W64) -> W64 {
    if lt64(a, b) {
        return a;
    }
    return b;
}

fn max64(a: W64, b: W64) -> W64 {
    if gt64(a, b) {
        return a;
    }
    return b;
}

// `a + b`, wrapping at 2^64; the carry out of the low half written out.
fn add64(a: W64, b: W64) -> W64 {
    let lo = a.x + b.x;
    let carry = select(0u, 1u, lo < a.x);
    return W64(lo, a.y + b.y + carry);
}

fn add64_u32(a: W64, b: u32) -> W64 {
    let lo = a.x + b;
    return W64(lo, a.y + select(0u, 1u, lo < a.x));
}

// `a - b`, wrapping at 2^64 (as a u64 subtraction: the borrow out of the low half).
fn sub64(a: W64, b: W64) -> W64 {
    let borrow = select(0u, 1u, b.x > a.x);
    return W64(a.x - b.x, a.y - b.y - borrow);
}

// `a - b` floored at 0 (`a.saturating_sub(b)`).
fn sub_floor64(a: W64, b: W64) -> W64 {
    if b.y > a.y || (b.y == a.y && b.x >= a.x) {
        return ZERO64;
    }
    return sub64(a, b);
}

// `a << s`, `s` in 0..64 (0 for 64 and over).
fn shl64(a: W64, s: u32) -> W64 {
    if s == 0u {
        return a;
    }
    if s >= 64u {
        return ZERO64;
    }
    if s >= 32u {
        return W64(0u, a.x << (s - 32u));
    }
    return W64(a.x << s, (a.y << s) | (a.x >> (32u - s)));
}

// `a >> s`, `s` in 0..64 (0 for 64 and over).
fn shr64(a: W64, s: u32) -> W64 {
    if s == 0u {
        return a;
    }
    if s >= 64u {
        return ZERO64;
    }
    if s >= 32u {
        return W64(a.y >> (s - 32u), 0u);
    }
    return W64((a.x >> s) | (a.y << (32u - s)), a.y >> s);
}

// The whole product `a * b` of two u32s, over 16-bit halves.
fn mul32(a: u32, b: u32) -> W64 {
    let a0 = a & 0xffffu;
    let a1 = a >> 16u;
    let b0 = b & 0xffffu;
    let b1 = b >> 16u;
    let p00 = a0 * b0;
    let p01 = a0 * b1;
    let p10 = a1 * b0;
    let p11 = a1 * b1;
    let mid = p01 + p10;
    let mid_carry = select(0u, 0x10000u, mid < p01);
    let lo = p00 + (mid << 16u);
    let lo_carry = select(0u, 1u, lo < p00);
    return W64(lo, p11 + (mid >> 16u) + mid_carry + lo_carry);
}

// `a * b`, wrapping at 2^64.
fn mul64_u32(a: W64, b: u32) -> W64 {
    let m = mul32(a.x, b);
    return W64(m.x, m.y + a.y * b);
}

// `row * ONE` (2^30), the head of a row's floor.
fn rows64(row: u32) -> W64 {
    return W64(row << 30u, row >> 2u);
}

// `a / d`, floored (0 for `d == 0`): the high half by the u32 division, then the low half's
// bits one a step into the remainder (under `d`; the bit shifted out of it is kept, so a `d`
// past 2^31 never wraps it).
fn div64_u32(a: W64, d: u32) -> W64 {
    if d == 0u {
        return ZERO64;
    }
    if a.y == 0u {
        return W64(a.x / d, 0u);
    }
    let qh = a.y / d;
    var r = a.y % d;
    var ql = 0u;
    for (var k = 32u; k > 0u; k = k - 1u) {
        let i = k - 1u;
        let top = r >> 31u;
        r = (r << 1u) | ((a.x >> i) & 1u);
        if top != 0u || r >= d {
            r = r - d;
            ql = ql | (1u << i);
        }
    }
    return W64(ql, qh);
}

// `a / b`, floored (0 for `b == 0`). A `b` under 2^32 goes through `div64_u32`; otherwise the
// quotient is under 2^32 and comes one bit a step (the remainder's top bit kept as for u32).
fn div64(a: W64, b: W64) -> W64 {
    if b.y == 0u {
        return div64_u32(a, b.x);
    }
    if lt64(a, b) {
        return ZERO64;
    }
    var r = ZERO64;
    var q = 0u;
    for (var k = 64u; k > 0u; k = k - 1u) {
        let i = k - 1u;
        let top = r.y >> 31u;
        r = shl64(r, 1u);
        r.x = r.x | (shr64(a, i).x & 1u);
        if top != 0u || ge64(r, b) {
            r = sub64(r, b);
            if i < 32u {
                q = q | (1u << i);
            }
        }
    }
    return W64(q, 0u);
}

// The nearest f32 to `a`, rounded once: the top 32 bits with every bit under them folded into
// the lowest (a sticky bit), so the u32 -> f32 conversion rounds as one from 64 bits would.
fn f32_of64(a: W64) -> f32 {
    if a.y == 0u {
        return f32(a.x);
    }
    let s = 32u - countLeadingZeros(a.y);
    if s == 32u {
        return f32(a.y | select(0u, 1u, a.x != 0u)) * 4294967296.0;
    }
    let top = (a.y << (32u - s)) | (a.x >> s);
    let sticky = select(0u, 1u, (a.x << (32u - s)) != 0u);
    // 2^s exactly, from its exponent bits (`exp2` is only within a few ulp).
    return f32(top | sticky) * bitcast<f32>((127u + s) << 23u);
}

// `a - b` as a signed f32 (`f32(i64(a) - i64(b))` for differences under 2^63).
fn diff_f32(a: W64, b: W64) -> f32 {
    if ge64(a, b) {
        return f32_of64(sub64(a, b));
    }
    return -f32_of64(sub64(b, a));
}

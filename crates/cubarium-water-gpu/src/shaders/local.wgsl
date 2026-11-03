// GPU-WATER-D: **the local exchange** (`cubarium_rules::water`, the rule `host::Serial` drives;
// sleep dropped), one substep, after the pipes. It owns every face that is not between two
// sky-open cells (caves, cave mouths, overhangs) and every downward offer.
//
// The CPU's phases, each a dispatch here:
// - **A, heads** (`lr_heads`): the full rows, the confined rows (full runs under a roof), and a
//   slot for each confined cell's driving head, which starts as its head. A wet cell's head is
//   not stored: it is the surface of the first row at or above it that is not full, found from
//   the full mask (`head`), so the rule needs no per-cell buffer the size of the world.
// - **Head through submerged water** (`lr_drive`, `HEAD_PASSES` times): Jacobi, two buffers.
//   The CPU stops early once no drive rises; a pass after that changes nothing, so running all
//   of them is the same answer.
// - **B, the proposals**, as three walks of the same deterministic `lr_edges`:
//   `lr_mark` marks every row a proposal leaves or enters; `lr_slots` gives each marked cell a
//   slot (one atomic a column, by popcount after it); `lr_propose` sums every cell's incoming
//   proposals into its slot, exactly in units and in 16-unit granules (rounded up);
// - **C** (`lr_move`): each proposal moves `e` if what was proposed into its destination fits
//   its room. Else the proposals share the room exactly (`accept`): each takes a run `[at,
//   at + e)` of the proposed total (`at` from an atomic cursor) and moves
//   `floor((at + e) * room / p) - floor(at * room / p)`, so the moves into the cell sum to its
//   room to the unit and the cell ends full, as the CPU's `q * accept` fills it (GPU-WATER-FIX:
//   a per-move floor left it a few units short, never full, so never confined). Added to the
//   destination's slot and taken from the giver's (both atomic);
// - **D** (`lr_commit`): each slot's net change is applied.
//
// **Exact.** Every move is one integer added to one cell and taken from another, so the water
// is conserved exactly; a destination never receives more than its room, and a giver never
// gives more than it may (each row's emissions are clamped to its own `give`, in the same order
// every walk). Each proposal is its f32 share rounded up to a unit (so a cell short of full by
// a few units still fills: rounded down, `room * k` under one unit moved nothing).
//
// Slots: `ccap` confined cells and `tcap` touched cells a substep. A column whose cells do not
// fit gets none: its confined cells drive with their own head, and its proposals (in or out)
// move nothing this substep. Counted in `G_COVER` / `G_TOVER`; sized so they stay zero.
//
// `acc`'s layout (`GpuWater::new` sizes it): the touched rows (`mw()` words), then `tcap`
// touched slots of `T_STRIDE` words, then the two drive buffers of `ccap` 64-bit (lo, hi) heads each.

fn full_at(c: u32, y: u32) -> bool {
    return ((masks[mw() + c * P.words + y / 32u] >> (y % 32u)) & 1u) != 0u;
}

fn confined_word(c: u32, k: u32) -> u32 {
    return masks[2u * mw() + c * P.words + k];
}

fn confined_at(c: u32, y: u32) -> bool {
    return ((confined_word(c, y / 32u) >> (y % 32u)) & 1u) != 0u;
}

fn cbase_of(c: u32) -> u32 {
    return colu[c * 12u + 2u];
}

fn tbase_of(c: u32) -> u32 {
    return colu[c * 12u + 3u];
}

// Bits of `m` below bit `b`.
fn below_bits(m: u32, b: u32) -> u32 {
    if b == 0u {
        return 0u;
    }
    return countOneBits(m & (0xffffffffu >> (32u - b)));
}

// The first row at or above `y` that is not a wet full row (`height` past the top).
fn first_not_full(c: u32, y: u32) -> u32 {
    var k = y / 32u;
    var m = ~(wet[c * P.words + k] & masks[mw() + c * P.words + k]) & (0xffffffffu << (y % 32u));
    loop {
        if m != 0u {
            return min(k * 32u + firstTrailingBit(m), P.height);
        }
        k = k + 1u;
        if k >= P.words {
            return P.height;
        }
        m = ~(wet[c * P.words + k] & masks[mw() + c * P.words + k]);
    }
    return P.height;
}

// A wet cell's head (`column_heads`): the surface of the first row at or above it that is not
// full — that cell's own level when it is wet, the top of the full stack when it is not.
fn head(c: u32, y: u32) -> W64 {
    let s = first_not_full(c, y);
    if s < P.height && has_wet(c, s) {
        return add64_u32(rows64(s), free[s * P.plane + c]);
    }
    return rows64(s);
}

fn cslot(c: u32, y: u32) -> u32 {
    let base = cbase_of(c);
    if base == NONE {
        return NONE;
    }
    var n = 0u;
    let k = y / 32u;
    for (var w = 0u; w < k; w = w + 1u) {
        n = n + countOneBits(confined_word(c, w));
    }
    return base + n + below_bits(confined_word(c, k), y % 32u);
}

// A touched slot: proposed granules, net change (i32 bits), proposed units, the move cursor.
const T_STRIDE: u32 = 4u;

// GPU-WATER-FIX: the drive buffers start after the touched slots. They began a further `mw()`
// words on, which put the second buffer wholly past the end of `acc` on a large world (World
// 5): its writes were dropped and its reads came back 0, so every confined cell's drive
// collapsed to its unconfined neighbours' heads.
fn drive_buf(which: u32, slot: u32) -> u32 {
    return mw() + T_STRIDE * P.tcap + which * 2u * P.ccap + 2u * slot;
}

fn drive_get(which: u32, slot: u32) -> W64 {
    let o = drive_buf(which, slot);
    return W64(atomicLoad(&acc[o]), atomicLoad(&acc[o + 1u]));
}

fn drive_put(which: u32, slot: u32, v: W64) {
    let o = drive_buf(which, slot);
    atomicStore(&acc[o], v.x);
    atomicStore(&acc[o + 1u], v.y);
}

// A wet cell's driving head in buffer `which`: its slot's value when it is confined, else its
// head.
fn drive_in(c: u32, y: u32, which: u32) -> W64 {
    if confined_at(c, y) {
        let s = cslot(c, y);
        if s != NONE {
            return drive_get(which, s);
        }
    }
    return head(c, y);
}

// After the passes (an even count, so buffer 0 holds the last).
fn drive(c: u32, y: u32) -> W64 {
    return drive_in(c, y, 0u);
}

// ------------------------------------------------------------------ A: heads

@compute @workgroup_size(1)
fn lr_begin() {
    let cn = atomicExchange(&glob[G_CCOUNT], 0u);
    let tn = atomicExchange(&glob[G_TCOUNT], 0u);
    _ = cn;
    _ = tn;
}

@compute @workgroup_size(64)
fn lr_heads(@builtin(global_invocation_id) gid: vec3<u32>) {
    let c = gid.x;
    if c >= P.plane {
        return;
    }
    let base = c * P.words;
    var any_wet = false;
    for (var k = 0u; k < P.words; k = k + 1u) {
        let wm = wet[base + k];
        var fm = 0u;
        var m = wm;
        loop {
            if m == 0u {
                break;
            }
            let b = firstTrailingBit(m);
            m = m & (m - 1u);
            if free[(k * 32u + b) * P.plane + c] >= ONE {
                fm = fm | (1u << b);
            }
        }
        masks[mw() + base + k] = fm;
        any_wet = any_wet || wm != 0u;
    }
    // Confined (`confined_words`): a full row whose run of full rows ends under a solid row or
    // the world's top. Top down: a full row is confined when the row over it is solid or past
    // the top, or is a full row that is.
    var count = 0u;
    var next_row = NONE;
    var next_conf = false;
    var k = P.words;
    loop {
        if k == 0u {
            break;
        }
        k = k - 1u;
        var f = masks[mw() + base + k];
        var out = 0u;
        loop {
            if f == 0u {
                break;
            }
            let b = firstLeadingBit(f);
            f = f & ~(1u << b);
            let y = k * 32u + b;
            var cf = false;
            if y + 1u >= P.height || is_solid(c, y + 1u) {
                cf = true;
            } else if y + 1u == next_row {
                cf = next_conf;
            }
            if cf {
                out = out | (1u << b);
            }
            next_row = y;
            next_conf = cf;
        }
        masks[2u * mw() + base + k] = out;
        count = count + countOneBits(out);
    }
    var cb = NONE;
    if count > 0u {
        let at = atomicAdd(&glob[G_CCOUNT], count);
        atomicMax(&glob[G_CMAX], at + count);
        if at + count <= P.ccap {
            cb = at;
        } else {
            atomicAdd(&glob[G_COVER], 1u);
        }
    }
    colu[c * 12u + 2u] = cb;
    if cb == NONE {
        return;
    }
    var s = cb;
    for (var w = 0u; w < P.words; w = w + 1u) {
        var m = masks[2u * mw() + base + w];
        loop {
            if m == 0u {
                break;
            }
            let b = firstTrailingBit(m);
            m = m & (m - 1u);
            drive_put(0u, s, head(c, w * 32u + b));
            s = s + 1u;
        }
    }
}

// One pass of head through submerged water (`column_drive_pass`), buffer `src` into `1 - src`.
fn drive_pass(c: u32, src: u32) {
    if cbase_of(c) == NONE {
        return;
    }
    var s = cbase_of(c);
    for (var w = 0u; w < P.words; w = w + 1u) {
        var m = confined_word(c, w);
        loop {
            if m == 0u {
                break;
            }
            let b = firstTrailingBit(m);
            m = m & (m - 1u);
            let y = w * 32u + b;
            var h = drive_get(src, s);
            for (var f = 0u; f < 4u; f = f + 1u) {
                let n = neighbour(c, f);
                if n == NONE || !has_wet(n, y) {
                    continue;
                }
                h = max64(h, drive_in(n, y, src));
            }
            drive_put(1u - src, s, h);
            s = s + 1u;
        }
    }
}

@compute @workgroup_size(64)
fn lr_drive_a(@builtin(global_invocation_id) gid: vec3<u32>) {
    if gid.x < P.plane {
        drive_pass(gid.x, 0u);
    }
}

@compute @workgroup_size(64)
fn lr_drive_b(@builtin(global_invocation_id) gid: vec3<u32>) {
    if gid.x < P.plane {
        drive_pass(gid.x, 1u);
    }
}

// ------------------------------------------------------------------ B: the offers

struct Offers {
    q: array<W64, 4>,
    placed: array<W64, 4>,
    down: u32,
    give: u32,
}

// What a cell standing on a floor keeps against horizontal flow (`Params::retain`), units.
fn keep_of(c: u32, y: u32) -> u32 {
    if y > 0u && !is_solid(c, y - 1u) {
        return 0u;
    }
    if y > 0u && is_soil(c, y - 1u) {
        return P.retain_units_soil;
    }
    return P.retain_units_rock;
}

fn cap_flux(q: f32) -> f32 {
    if P.transfer_cap > 0.0 {
        return min(q, P.transfer_cap);
    }
    return q;
}

fn drop_cells(here: W64, there: W64) -> f32 {
    return diff_f32(here, there) * INV_ONE;
}

// The first row at or above `y` in column `n` that is not full (full rows are wet).
fn first_room(n: u32, y: u32) -> u32 {
    var k = y / 32u;
    var m = ~masks[mw() + n * P.words + k] & (0xffffffffu << (y % 32u));
    loop {
        if m != 0u {
            return min(k * 32u + firstTrailingBit(m), P.height);
        }
        k = k + 1u;
        if k >= P.words {
            return P.height;
        }
        m = ~masks[mw() + n * P.words + k];
    }
    return P.height;
}

// **Displacement** up a neighbour's void run (`walk`): `q` into the lowest cells with room at or
// above row `y` of column `n`, bottom first, past its full rows. The total placed.
fn walk_total(n: u32, y: u32, q: W64) -> W64 {
    if is_solid(n, y) {
        return ZERO64;
    }
    var at = first_room(n, y);
    var left = q;
    var placed = ZERO64;
    loop {
        if is_zero64(left) || at >= P.height || is_solid(n, at) {
            break;
        }
        let room = ONE - min(free[at * P.plane + n], ONE);
        if room > 0u {
            let t = min64(left, w64(room));
            placed = add64(placed, t);
            left = sub_floor64(left, w64(room));
        }
        at = at + 1u;
    }
    return placed;
}

fn row_offers(c: u32, y: u32) -> Offers {
    var o = Offers(array<W64, 4>(ZERO64, ZERO64, ZERO64, ZERO64), array<W64, 4>(ZERO64, ZERO64, ZERO64, ZERO64), 0u, 0u);
    let i = y * P.plane + c;
    let have = free[i];
    let here = drive(c, y);
    o.give = have;
    let keep = keep_of(c, y);
    if have >= P.min_spread_units && have > keep {
        o.give = have - keep;
        for (var f = 0u; f < 4u; f = f + 1u) {
            let n = neighbour(c, f);
            if n == NONE || is_solid(n, y) {
                continue;
            }
            // Both cells open to the sky: the face is the pipes'.
            if y >= sky_of(c) && y >= sky_of(n) {
                continue;
            }
            var there = rows64(y);
            if has_wet(n, y) {
                there = head(n, y);
            }
            let d = drop_cells(here, there);
            if !(d > P.deadband) {
                continue;
            }
            let qu = units_of(cap_flux(FLOW * d));
            o.q[f] = qu;
            o.placed[f] = walk_total(n, y, qu);
        }
    }
    // Straight down into the cell's own room below.
    if y > 0u && !is_solid(c, y - 1u) {
        let room = ONE - min(free[i - P.plane], ONE);
        var there = rows64(y - 1u);
        if has_wet(c, y - 1u) {
            there = head(c, y - 1u);
        }
        if gt64(here, there) && room > 0u {
            let qd = min64(units_of(cap_flux(FLOW * drop_cells(here, there))), w64(room));
            o.down = qd.x;
        }
    }
    return o;
}

fn downward_room(c: u32, y: u32) -> bool {
    if y == 0u || is_solid(c, y - 1u) {
        return false;
    }
    let room = ONE - min(free[(y - 1u) * P.plane + c], ONE);
    if room == 0u {
        return false;
    }
    var there = rows64(y - 1u);
    if has_wet(c, y - 1u) {
        there = head(c, y - 1u);
    }
    return gt64(drive(c, y), there);
}

// Whether rows lo..=hi of column c have a face the local rule owns (`has_local_face`).
fn has_local_face(c: u32, lo: u32, hi: u32) -> bool {
    for (var f = 0u; f < 4u; f = f + 1u) {
        let n = neighbour(c, f);
        if n == NONE {
            continue;
        }
        let end = min(hi + 1u, max(sky_of(c), sky_of(n)));
        if end <= lo {
            continue;
        }
        for (var k = lo / 32u; k <= (end - 1u) / 32u; k = k + 1u) {
            let a = select(0u, lo - k * 32u, lo > k * 32u);
            let b = min(end - k * 32u, 32u);
            var mask = 0xffffffffu << a;
            if b < 32u {
                mask = mask & (0xffffffffu >> (32u - b));
            }
            if (~geo[n * P.words + k] & mask) != 0u {
                return true;
            }
        }
    }
    return false;
}

const MODE_MARK: u32 = 0u;
const MODE_PROPOSE: u32 = 1u;
const MODE_MOVE: u32 = 2u;

fn touch(c: u32, y: u32) {
    atomicOr(&acc[c * P.words + y / 32u], 1u << (y % 32u));
}

fn tslot(c: u32, y: u32) -> u32 {
    let base = tbase_of(c);
    if base == NONE {
        return NONE;
    }
    var n = 0u;
    let k = y / 32u;
    for (var w = 0u; w < k; w = w + 1u) {
        n = n + countOneBits(atomicLoad(&acc[c * P.words + w]));
    }
    return base + n + below_bits(atomicLoad(&acc[c * P.words + k]), y % 32u);
}

fn slot_at(s: u32) -> u32 {
    return mw() + T_STRIDE * s;
}

// A proposed total past this many granules may have wrapped the exact units' u32 sum (16 per
// granule): the room is then shared by granules.
const P_EXACT_GRANULES: u32 = 1u << 28u;

fn emit(c: u32, y: u32, n: u32, r: u32, e: u32, mode: u32) {
    if e == 0u {
        return;
    }
    if mode == MODE_MARK {
        touch(c, y);
        touch(n, r);
        return;
    }
    let sf = tslot(c, y);
    let st = tslot(n, r);
    if sf == NONE || st == NONE {
        return;
    }
    let v = (e + (1u << P_SHIFT) - 1u) >> P_SHIFT;
    if mode == MODE_PROPOSE {
        let old = atomicAdd(&acc[slot_at(st)], v);
        if old + v < old {
            atomicAdd(&glob[G_PWRAP], 1u);
        }
        atomicAdd(&acc[slot_at(st) + 2u], e);
        return;
    }
    let g = atomicLoad(&acc[slot_at(st)]);
    let room = ONE - min(free[r * P.plane + n], ONE);
    var m = e;
    if g < P_EXACT_GRANULES {
        let p = atomicLoad(&acc[slot_at(st) + 2u]);
        if p > room {
            // This move's share of the room, `(at + e) * room / p - at * room / p`.
            let at = atomicAdd(&acc[slot_at(st) + 3u], e);
            let upto = div64_u32(mul64_u32(add64_u32(w64(at), e), room), p);
            m = sub64(upto, div64_u32(mul32(at, room), p)).x;
        }
    } else {
        // Over 2^32 units proposed into one cell (never seen): shared by granules, each move
        // still at most its own proposal, the sum at most the room.
        let at = atomicAdd(&acc[slot_at(st) + 3u], v);
        let upto = div64_u32(mul64_u32(add64_u32(w64(at), v), room), g);
        let share = sub64(upto, div64_u32(mul32(at, room), g));
        m = min64(share, w64(e)).x;
    }
    if m == 0u {
        return;
    }
    atomicAdd(&acc[slot_at(st) + 1u], m);
    atomicSub(&acc[slot_at(sf) + 1u], m);
    glob_add64(G_LR_MOVED_LO, G_LR_MOVED_HI, w64(m));
    atomicAdd(&glob[G_LR_EDGES], 1u);
}

// Emit what row (c, y)'s walk into column n places, each part scaled by k, clamped to `budget`.
fn walk_emit(c: u32, y: u32, n: u32, q: W64, k: f32, budget: ptr<function, u32>, mode: u32) {
    if is_solid(n, y) {
        return;
    }
    var at = first_room(n, y);
    var left = q;
    loop {
        if is_zero64(left) || at >= P.height || is_solid(n, at) {
            break;
        }
        let room = ONE - min(free[at * P.plane + n], ONE);
        if room > 0u {
            let t = min64(left, w64(room)).x;
            left = sub_floor64(left, w64(room));
            let e = min(min(u32(ceil(f32(t) * k)), t), *budget);
            *budget = *budget - e;
            emit(c, y, n, at, e, mode);
        }
        at = at + 1u;
    }
}

// **Phase B**, one column (`column_edges`): every proposal its wet cells make this substep after
// the stacks' caps, delivered to `emit` in the same order every call.
fn lr_edges(c: u32, mode: u32) {
    var y = 0u;
    loop {
        // The next wet row at or above y.
        var s0 = NONE;
        var k = y / 32u;
        if y < P.height {
            var m = wet[c * P.words + k] & (0xffffffffu << (y % 32u));
            loop {
                if m != 0u {
                    s0 = k * 32u + firstTrailingBit(m);
                    break;
                }
                k = k + 1u;
                if k >= P.words {
                    break;
                }
                m = wet[c * P.words + k];
            }
        }
        if s0 == NONE || s0 >= P.height {
            return;
        }
        // One stack: from s0 up its full rows to the first that is not full, if it is wet (a
        // stack shares one head, and only a partial cell or the run's top ends it).
        let s = first_not_full(c, s0);
        var s1 = s - 1u;
        if s < P.height && has_wet(c, s) {
            s1 = s;
        }
        y = s1 + 1u;
        // Only the stack's bottom row can have room under it: every row over it sits on a full one.
        if !downward_room(c, s0) && !has_local_face(c, s0, s1) {
            continue;
        }
        // The stack's totals per face, and whether its bottom cell offers down.
        var placed = array<W64, 4>(ZERO64, ZERO64, ZERO64, ZERO64);
        var best = array<W64, 4>(ZERO64, ZERO64, ZERO64, ZERO64);
        var down = false;
        for (var r = s0; r <= s1; r = r + 1u) {
            let o = row_offers(c, r);
            for (var f = 0u; f < 4u; f = f + 1u) {
                let pl = o.placed[f];
                if !is_zero64(pl) {
                    placed[f] = add64(placed[f], pl);
                    best[f] = max64(best[f], pl);
                }
            }
            if r == s0 && o.down > 0u {
                down = true;
            }
        }
        var cap = array<f32, 4>(1.0, 1.0, 1.0, 1.0);
        var faces = select(0u, 1u, down);
        for (var f = 0u; f < 4u; f = f + 1u) {
            if !is_zero64(placed[f]) {
                faces = faces + 1u;
                if gt64(placed[f], best[f]) {
                    cap[f] = f32_of64(best[f]) / f32_of64(placed[f]);
                }
            }
        }
        let share = 1.0 / f32(max(faces, 1u));
        // The rows again, now emitting.
        for (var r = s0; r <= s1; r = r + 1u) {
            let o = row_offers(c, r);
            let have = f32(o.give);
            var total = 0.0;
            for (var f = 0u; f < 4u; f = f + 1u) {
                if !is_zero64(o.placed[f]) {
                    total = total + f32_of64(o.placed[f]) * cap[f];
                }
            }
            total = total + f32(o.down);
            if !(total > 0.0) {
                continue;
            }
            total = total * share;
            var scale = share;
            if total > have {
                scale = share * (have / total);
            }
            var budget = o.give;
            for (var f = 0u; f < 4u; f = f + 1u) {
                if !is_zero64(o.placed[f]) {
                    walk_emit(c, r, neighbour(c, f), o.q[f], scale * cap[f], &budget, mode);
                }
            }
            if o.down > 0u {
                let e = min(min(u32(ceil(f32(o.down) * scale)), o.down), budget);
                budget = budget - e;
                emit(c, r, c, r - 1u, e, mode);
            }
        }
    }
}

@compute @workgroup_size(64)
fn lr_mark(@builtin(global_invocation_id) gid: vec3<u32>) {
    if gid.x < P.plane {
        lr_edges(gid.x, MODE_MARK);
    }
}

@compute @workgroup_size(64)
fn lr_slots(@builtin(global_invocation_id) gid: vec3<u32>) {
    let c = gid.x;
    if c >= P.plane {
        return;
    }
    var count = 0u;
    for (var k = 0u; k < P.words; k = k + 1u) {
        count = count + countOneBits(atomicLoad(&acc[c * P.words + k]));
    }
    var tb = NONE;
    if count > 0u {
        let at = atomicAdd(&glob[G_TCOUNT], count);
        atomicMax(&glob[G_TMAX], at + count);
        if at + count <= P.tcap {
            tb = at;
            for (var s = at; s < at + count; s = s + 1u) {
                for (var j = 0u; j < T_STRIDE; j = j + 1u) {
                    atomicStore(&acc[slot_at(s) + j], 0u);
                }
            }
        } else {
            atomicAdd(&glob[G_TOVER], 1u);
        }
    }
    colu[c * 12u + 3u] = tb;
}

@compute @workgroup_size(64)
fn lr_propose(@builtin(global_invocation_id) gid: vec3<u32>) {
    if gid.x < P.plane {
        lr_edges(gid.x, MODE_PROPOSE);
    }
}

@compute @workgroup_size(64)
fn lr_move(@builtin(global_invocation_id) gid: vec3<u32>) {
    if gid.x < P.plane {
        lr_edges(gid.x, MODE_MOVE);
    }
}

// **D**: each touched cell's net change, and the touched rows cleared for the next substep.
@compute @workgroup_size(64)
fn lr_commit(@builtin(global_invocation_id) gid: vec3<u32>) {
    let c = gid.x;
    if c >= P.plane {
        return;
    }
    var s = tbase_of(c);
    for (var k = 0u; k < P.words; k = k + 1u) {
        var m = atomicLoad(&acc[c * P.words + k]);
        if m == 0u {
            continue;
        }
        atomicStore(&acc[c * P.words + k], 0u);
        if s == NONE {
            continue;
        }
        loop {
            if m == 0u {
                break;
            }
            let b = firstTrailingBit(m);
            m = m & (m - 1u);
            let y = k * 32u + b;
            let net = bitcast<i32>(atomicLoad(&acc[slot_at(s) + 1u]));
            s = s + 1u;
            if net == 0 {
                continue;
            }
            let i = y * P.plane + c;
            let f = free[i];
            var now = i32(f) + net;
            if now < 0 {
                glob_add64(G_SHORT_LO, G_SHORT_HI, w64(u32(-now)));
                now = 0;
            }
            if now > i32(ONE) {
                unplace(c, w64(u32(now) - ONE));
                now = i32(ONE);
            }
            put(c, y, f, u32(now));
        }
    }
}

// GPU-WATER-D: the CPU's writes, the sky (rain and evaporation), infiltration and the
// spring's share — the parts of the tick around fall, the pipes and the local rule.
//
// - `apply_writes`: what the CPU wrote since the last readback (the slow phases, terrain
//   edits, spills, the console), column by column, first thing each tick.
// - Rain (`cubarium_voxel::water::deliver_sky`): the CPU reserves the tick's rain from its
//   stores; here it is spread evenly over the sky cells in up to four rounds, each round's
//   share the rest over the sky cell count, and what no cell took goes back (the CPU refunds
//   it at the readback). The open budget's rain is a fixed amount a sky cell.
// - Evaporation (`water::evaporate`): a fixed draw off every sky-open surface.
// - Infiltration (`water::infiltrate`): each soil run's top row's room was uploaded at the
//   tick's start; the wet cell on it offers its water at the run's flux a substep.
// - The spring's share (`water::spring_substep` / `emerge_pool`): each source's want for this
//   substep, spread over the spring's pool, nearest first, each share entering at its
//   column's surface.

// ------------------------------------------------------------------ the CPU's writes

// One thread a column: io[P.io_writes + 3j ..] = (column, first pair, pairs) for the j-th of
// `P.n_writes` columns, the pairs (row, fill units) after the `3 * n_writes` words of groups.
@compute @workgroup_size(64)
fn apply_writes(@builtin(global_invocation_id) gid: vec3<u32>) {
    let j = gid.x;
    if j >= P.n_writes {
        return;
    }
    let g = P.io_writes + 3u * j;
    let c = io[g];
    let first = io[g + 1u];
    let n = io[g + 2u];
    let pairs = P.io_writes + 3u * P.n_writes;
    for (var k = 0u; k < n; k = k + 1u) {
        let o = pairs + 2u * (first + k);
        let y = io[o];
        if y >= P.height || c >= P.plane {
            continue;
        }
        let i = y * P.plane + c;
        let u = min(io[o + 1u], ONE);
        let was = free[i];
        if was != u {
            put(c, y, was, u);
        }
    }
}

// ------------------------------------------------------------------ rain

// The cell of column `c` rain lands on (`water::sky_cell_at`): the highest wet cell of the
// sky-open run while it has room, the one over it when it is brim full, the run's floor when
// the run is dry; NONE with no sky-open run or a column packed to the ceiling.
fn sky_cell_row(c: u32) -> u32 {
    let floor = sky_of(c);
    if floor >= P.height {
        return NONE;
    }
    let top = top_wet_from(c, floor);
    if top == NONE {
        return floor;
    }
    if free[top * P.plane + c] >= ONE {
        if top + 1u < P.height {
            return top + 1u;
        }
        return NONE;
    }
    return top;
}

@compute @workgroup_size(64)
fn rain_count(@builtin(global_invocation_id) gid: vec3<u32>) {
    let c = gid.x;
    if c >= P.plane {
        return;
    }
    let r = sky_cell_row(c);
    sky_row_set(c, r);
    if r != NONE {
        atomicAdd(&glob[G_RAIN_N], 1u);
    }
}

// Before each round: book the last round's take, and plan this one's share (0 ends the rain:
// nothing left, no sky cell, or a round that placed nothing). Run once more after the last
// round to book it.
@compute @workgroup_size(1)
fn rain_plan() {
    let round = atomicAdd(&glob[G_RAIN_ROUND], 1u);
    let taken = load_u64(G_RAIN_TAKEN_LO, G_RAIN_TAKEN_HI);
    store_u64(G_RAIN_TAKEN_LO, G_RAIN_TAKEN_HI, 0lu);
    var left = load_u64(G_RAIN_LEFT_LO, G_RAIN_LEFT_HI);
    left = sub_floor64(left, taken);
    store_u64(G_RAIN_LEFT_LO, G_RAIN_LEFT_HI, left);
    add_u64(G_RAIN_GOT_LO, G_RAIN_GOT_HI, taken);
    let n = u64(atomicLoad(&glob[G_RAIN_N]));
    var share = 0lu;
    if n > 0lu && (round == 0u || (taken > 0lu && atomicLoad(&glob[G_RAIN_SHARE]) > 0u)) {
        share = min64(div64(left, n), u64(ONE));
    }
    atomicStore(&glob[G_RAIN_SHARE], u32(share));
}

@compute @workgroup_size(64)
fn rain_add(@builtin(global_invocation_id) gid: vec3<u32>) {
    let c = gid.x;
    let share = atomicLoad(&glob[G_RAIN_SHARE]);
    if c >= P.plane || share == 0u {
        return;
    }
    let r = sky_row_get(c);
    if r == NONE {
        return;
    }
    let i = r * P.plane + c;
    let f = free[i];
    let t = min(share, ONE - min(f, ONE));
    if t > 0u {
        put(c, r, f, f + t);
        add_u64(G_RAIN_TAKEN_LO, G_RAIN_TAKEN_HI, u64(t));
    }
}

// The open budget: `rain_open` units onto every sky cell, up to its room.
@compute @workgroup_size(64)
fn rain_add_open(@builtin(global_invocation_id) gid: vec3<u32>) {
    let c = gid.x;
    if c >= P.plane {
        return;
    }
    let r = sky_row_get(c);
    if r == NONE {
        return;
    }
    let i = r * P.plane + c;
    let f = free[i];
    let t = min(P.rain_open, ONE - min(f, ONE));
    if t > 0u {
        put(c, r, f, f + t);
        add_u64(G_RAIN_GOT_LO, G_RAIN_GOT_HI, u64(t));
    }
}

// ------------------------------------------------------------------ evaporation

@compute @workgroup_size(64)
fn evaporate(@builtin(global_invocation_id) gid: vec3<u32>) {
    let c = gid.x;
    if c >= P.plane {
        return;
    }
    let floor = sky_of(c);
    if floor >= P.height {
        return;
    }
    let top = top_wet_from(c, floor);
    if top == NONE {
        return;
    }
    let i = top * P.plane + c;
    let f = free[i];
    let t = min(P.evap, f);
    if t > 0u {
        put(c, top, f, f - t);
        add_u64(G_EVAP_LO, G_EVAP_HI, u64(t));
    }
}

// ------------------------------------------------------------------ infiltration

// Entry `e`: io[P.io_infil + 2e ..] = (row, flux units a substep); its room this tick at
// io[P.io_room + e] (spent here), what entered at io[P.io_got + e].
@compute @workgroup_size(64)
fn infiltrate(@builtin(global_invocation_id) gid: vec3<u32>) {
    let c = gid.x;
    if c >= P.plane {
        return;
    }
    let a = io[P.io_infil_off + c];
    let b = io[P.io_infil_off + c + 1u];
    for (var e = a; e < b; e = e + 1u) {
        let y = io[P.io_infil + 2u * e];
        if y == 0u || y >= P.height || !has_wet(c, y) {
            continue;
        }
        let i = y * P.plane + c;
        let f = free[i];
        let want = min(min(f, io[P.io_infil + 2u * e + 1u]), io[P.io_room + e]);
        if want == 0u {
            continue;
        }
        put(c, y, f, f - want);
        io[P.io_room + e] = io[P.io_room + e] - want;
        io[P.io_got + e] = io[P.io_got + e] + want;
        add_u64(G_INFIL_LO, G_INFIL_HI, u64(want));
    }
}

// ------------------------------------------------------------------ the spring

// A column's supported stack (`cubarium_rules::water::pipes::stack`): its surface row and
// surface (u64 head, `row * ONE + fill`); `x = NONE` with no sky-open run.
struct Stack {
    row: u32,
    eta: u64,
}

fn surface_of(c: u32) -> Stack {
    let b = sky_of(c);
    if b >= P.height {
        return Stack(NONE, 0lu);
    }
    if !has_wet(c, b) {
        return Stack(b, u64(b) * u64(ONE));
    }
    var y = b;
    loop {
        if y >= P.height || free[y * P.plane + c] < ONE {
            break;
        }
        y = y + 1u;
    }
    if y >= P.height {
        return Stack(P.height, u64(P.height) * u64(ONE));
    }
    return Stack(y, u64(y) * u64(ONE) + u64(free[y * P.plane + c]));
}

// Water pushed out at (c, row) and in the cells over it, to a solid roof (`water::emerge`).
fn emerge(c: u32, row: u32, want: u64) -> u64 {
    var left = want;
    var y = row;
    loop {
        if left == 0lu || y >= P.height || is_solid(c, y) {
            break;
        }
        let f = free[y * P.plane + c];
        let room = u64(ONE - min(f, ONE));
        let t = u32(min64(left, room));
        if t > 0u {
            put(c, y, f, f + t);
            left = sub_floor64(left, room);
        }
        y = y + 1u;
    }
    return want - left;
}

// One thread: every source of this substep in turn (`spring_substep`'s order: the aquifer's
// seep, the stream, the raised lakes' feeds).
@compute @workgroup_size(1)
fn spring() {
    let s = atomicAdd(&glob[G_SUBIDX], 1u);
    if s >= P.substeps {
        return;
    }
    let cap = clamp(P.pool_cap, 1u, 16u);
    for (var k = 0u; k < P.n_sources; k = k + 1u) {
        let o = P.io_spring + (s * P.n_sources + k) * 8u;
        let x = io[o];
        let row = io[o + 1u];
        let z = io[o + 2u];
        let want = u64(io[o + 3u]) | (u64(io[o + 4u]) << 32u);
        var got = 0lu;
        if want > 0lu && x < P.width && z < P.depth && row < P.height {
            let col = z * P.width + x;
            let st = surface_of(col);
            let sky = sky_of(col);
            if st.row == NONE || row < sky || st.eta <= u64(sky) * u64(ONE) {
                got = emerge(col, row, want);
            } else {
                var pool: array<u32, 16>;
                var top: array<u32, 16>;
                var eta: array<u64, 16>;
                pool[0] = col;
                top[0] = st.row;
                eta[0] = st.eta;
                var n = 1u;
                var j = 0u;
                loop {
                    if j >= n || n >= cap {
                        break;
                    }
                    let pc = pool[j];
                    for (var f = 0u; f < 4u; f = f + 1u) {
                        let nb = neighbour(pc, f);
                        if nb == NONE || n >= cap {
                            continue;
                        }
                        var seen = false;
                        for (var m = 0u; m < n; m = m + 1u) {
                            if pool[m] == nb {
                                seen = true;
                            }
                        }
                        if seen {
                            continue;
                        }
                        let ns = surface_of(nb);
                        if ns.row == NONE {
                            continue;
                        }
                        let sill = u64(max(sky_of(pc), sky_of(nb))) * u64(ONE);
                        if eta[j] > sill && ns.eta > sill {
                            pool[n] = nb;
                            top[n] = ns.row;
                            eta[n] = ns.eta;
                            n = n + 1u;
                        }
                    }
                    j = j + 1u;
                }
                let share = div64(want, u64(n));
                for (var m = 0u; m < n; m = m + 1u) {
                    got = got + emerge(pool[m], min(top[m], P.height - 1u), share);
                }
            }
        }
        io[o + 5u] = u32(got & 0xfffffffflu);
        io[o + 6u] = u32(got >> 32u);
    }
}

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
    let taken = glob_load64(G_RAIN_TAKEN_LO, G_RAIN_TAKEN_HI);
    glob_store64(G_RAIN_TAKEN_LO, G_RAIN_TAKEN_HI, ZERO64);
    var left = glob_load64(G_RAIN_LEFT_LO, G_RAIN_LEFT_HI);
    left = sub_floor64(left, taken);
    glob_store64(G_RAIN_LEFT_LO, G_RAIN_LEFT_HI, left);
    glob_add64(G_RAIN_GOT_LO, G_RAIN_GOT_HI, taken);
    let n = atomicLoad(&glob[G_RAIN_N]);
    var share = 0u;
    if n > 0u && (round == 0u || (!is_zero64(taken) && atomicLoad(&glob[G_RAIN_SHARE]) > 0u)) {
        share = min64(div64_u32(left, n), w64(ONE)).x;
    }
    atomicStore(&glob[G_RAIN_SHARE], share);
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
        glob_add64(G_RAIN_TAKEN_LO, G_RAIN_TAKEN_HI, w64(t));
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
        glob_add64(G_RAIN_GOT_LO, G_RAIN_GOT_HI, w64(t));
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
        glob_add64(G_EVAP_LO, G_EVAP_HI, w64(t));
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
        glob_add64(G_INFIL_LO, G_INFIL_HI, w64(want));
    }
}

// ------------------------------------------------------------------ the spring

// A column's supported stack (`cubarium_rules::water::pipes::stack`): its surface row and
// surface (a `W64` head, `row * ONE + fill`); `x = NONE` with no sky-open run.
struct Stack {
    row: u32,
    eta: W64,
}

// SHADER-3070: one return (the RTX 3070's rule for struct-returning functions,
// `cubarium-gpu/src/wgpu_backend/rtx3070_rules.rs`).
fn surface_of(c: u32) -> Stack {
    let b = sky_of(c);
    var s = Stack(NONE, ZERO64);
    if b < P.height {
        if !has_wet(c, b) {
            s = Stack(b, rows64(b));
        } else {
            var y = b;
            loop {
                if y >= P.height || free[y * P.plane + c] < ONE {
                    break;
                }
                y = y + 1u;
            }
            if y >= P.height {
                s = Stack(P.height, rows64(P.height));
            } else {
                s = Stack(y, add64_u32(rows64(y), free[y * P.plane + c]));
            }
        }
    }
    return s;
}

// Water pushed out at (c, row) and in the cells over it, to a solid roof (`water::emerge`).
fn emerge(c: u32, row: u32, want: W64) -> W64 {
    var left = want;
    var y = row;
    loop {
        if is_zero64(left) || y >= P.height || is_solid(c, y) {
            break;
        }
        let f = free[y * P.plane + c];
        let room = w64(ONE - min(f, ONE));
        let t = min64(left, room).x;
        if t > 0u {
            put(c, y, f, f + t);
            left = sub_floor64(left, room);
        }
        y = y + 1u;
    }
    return sub64(want, left);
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
        let want = W64(io[o + 3u], io[o + 4u]);
        var got = ZERO64;
        if !is_zero64(want) && x < P.width && z < P.depth && row < P.height {
            let col = z * P.width + x;
            let st = surface_of(col);
            let sky = sky_of(col);
            if st.row == NONE || row < sky || le64(st.eta, rows64(sky)) {
                got = emerge(col, row, want);
            } else {
                var pool: array<u32, 16>;
                var top: array<u32, 16>;
                var eta: array<W64, 16>;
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
                        let sill = rows64(max(sky_of(pc), sky_of(nb)));
                        if gt64(eta[j], sill) && gt64(ns.eta, sill) {
                            pool[n] = nb;
                            top[n] = ns.row;
                            eta[n] = ns.eta;
                            n = n + 1u;
                        }
                    }
                    j = j + 1u;
                }
                let share = div64_u32(want, n);
                for (var m = 0u; m < n; m = m + 1u) {
                    got = add64(got, emerge(pool[m], min(top[m], P.height - 1u), share));
                }
            }
        }
        io[o + 5u] = got.x;
        io[o + 6u] = got.y;
    }
}

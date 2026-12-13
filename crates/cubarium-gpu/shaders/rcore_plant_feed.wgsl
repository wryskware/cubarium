// RF-LIFE: the plant pass's cells under FEED_LIFE (render-feed plan §2.4), composed after
// `rcore_plant.wgsl` with `life_rows.wgsl` before it (`render_core::life::plant_source_for`).
// The cells are the GPU expansion's (`life_feed::LifeOut::cells`, `plants::pack_cell` words
// whose face word carries the cell's part and glyph in bits 24–29); `tips` is
// `life_feed::LifeDraw::slots`, six planes of `slot_cap` per slot: its tip, its `t0`, its
// candle curve's gain, its captured fade starts' first row plus one, its range base and its count-tree entry.
//
// A cell draws its part and glyph from the expansion, its plant byte from the volume (the
// compose wrote it from the canopy), and its colours from the colour table: the row of its
// `ModelKey`, faded from its previous key's row (or the colour a retarget captured) over the
// colour fade (`life_rows.wgsl`'s `shownRow`), its emission times its curve's gain. A cell
// inside solid terrain is not drawn.

// `life_feed::LifeOut`: each cell's key and the key it fades from; the colour table.
@group(1) @binding(2) var<storage, read> lifeKeys: array<u32>;
@group(1) @binding(3) var<storage, read> lifePrevKeys: array<u32>;
@group(1) @binding(4) var<storage, read> rows: array<Row>;
@group(1) @binding(5) var<storage, read> rowOf: array<u32>;

// `life_draw::DrawParams`.
struct LifeDrawParams {
    base: u32,
    rows: u32,
    keys: u32,
    fade: f32,
    slot_cap: u32,
    speciesStride: u32,
    _pad1: u32,
    _pad2: u32,
}
@group(1) @binding(6) var<uniform> lifeDraw: LifeDrawParams;

// RF-SWITCH: the cull's list (`life_feed::LifeCull`): a head of one first place a lap, then
// the cells each lap draws, in order. The visibility pass draws lap `k.x` through it, or
// every cell where `k.x` is negative (no cull) or its head is all ones (RF-VRAM: the laps saw
// more cells than the list has room for, `life_cull::ALL_CELLS`).
@group(1) @binding(7) var<storage, read> lifeCull: array<u32>;

// Fenwick select over live counts. The indirect instance ordinal skips all range slack.
fn liveCell(ordinal: u32, cap: u32) -> u32 {
    var slot = 0u;
    var left = ordinal;
    for (var bit = cap; bit > 0u; bit >>= 1u) {
        let next = slot + bit;
        if (next <= cap) {
            let count = bitcast<u32>(tips[5u * cap + next - 1u]);
            if (count <= left) {
                slot = next;
                left -= count;
            }
        }
    }
    return bitcast<u32>(tips[4u * cap + slot]) + left;
}

// NEAREST-COPY: whether this draw's lap leaves out cell `c`, whose slot is the `k`th of the
// `n` the list's suffix names from word `first` (`life_cull::hidden_words`: the slots, then
// each one's fine copy's x, then its z; an x of all ones: every lap): its centre on this lap
// within half a map of that copy's anchor, on x and, on a torus, on z (`HiddenPlant::hides`).
fn lifeHiddenOn(c: vec4<u32>, first: u32, n: u32, k: u32) -> bool {
    let xw = lifeCull[first + n + k];
    var on = xw == 0xFFFFFFFFu;
    if (!on) {
        let w = life.k.x;
        let dx = f32(c.x & 4095u) + 0.5 + f32(pc.k.z) * w - bitcast<f32>(xw);
        on = dx >= -0.5 * w && dx < 0.5 * w;
        if (WRAP_Z && on) {
            let dz = f32(c.x >> 22u) + 0.5 + f32(pc.k.w) * f32(D) - bitcast<f32>(lifeCull[first + 2u * n + k]);
            on = dz >= -0.5 * f32(D) && dz < 0.5 * f32(D);
        }
    }
    return on;
}

// The cell the visibility pass's instance `i` draws.
fn lifeCellOf(i: u32) -> u32 {
    if (pc.k.x < 0) { return liveCell(i, lifeDraw.slot_cap); }
    let head = lifeCull[u32(pc.k.x)];
    if (head == 0xFFFFFFFFu) {
        let end = arrayLength(&lifeCull) - 1u;
        let n = lifeCull[end];
        // Overflow with this camera's per-cell masks (cull_write): a missing
        // lap bit includes any fine replacement on that specific copy. For up
        // to seven laps the same word holds the physical address as well.
        if ((n & 0x80000000u) != 0u) {
            let bits = lifeCull[16u + i];
            if ((bits & (1u << u32(pc.k.x))) == 0u) { return arrayLength(&cells); }
            let opaque = bits & 0x80000000u;
            if ((n & 0x7fffffffu) <= 7u) { return opaque | ((bits & 0x7fffffffu) >> 7u); }
            return opaque | liveCell(i, lifeDraw.slot_cap);
        }
        let cell = liveCell(i, lifeDraw.slot_cap);
        let c = cells[cell];
        let slot = c.y & 0x7FFFFu;
        let first = end - 3u * n;
        var lo = first;
        var hi = first + n;
        while (lo < hi) {
            let mid = lo + (hi - lo) / 2u;
            if (lifeCull[mid] < slot) { lo = mid + 1u; } else { hi = mid; }
        }
        let listed = lo < first + n && lifeCull[lo] == slot;
        return select(cell, arrayLength(&cells), listed && lifeHiddenOn(c, first, n, lo - first));
    }
    return lifeCull[head + i];
}

// The expansion supplies the part and glyph. The effective world texel supplies the
// published winner's shade byte, with full light in empty cells. Solid terrain hides the cell.
fn lifeVoxel(i: u32, c: vec4<u32>, v: ptr<function, vec4<u32>>) -> bool {
    let p = plantCellAt(c);
    let here = at(p.x, p.y, p.z);
    if (solidV(here)) { return false; }
    var b = 0xFFu;
    if (plantBlockPart(partOf(here))) { b = here.b; }
    *v = vec4(((c.w >> 24u) & 63u) << 2u, 0u, b, 0u);
    return true;
}

// ModelKey::index puts the nine contiguous species planes first.
fn censusSpecies(i: u32) -> u32 {
    let species = lifeKeys[i] / max(lifeDraw.speciesStride, 1u);
    return select(select(2u, 1u, species == 4u), 0u, species == 2u);
}

fn lifeEmits(r: Row) -> bool {
    return max(r.emit.x, max(r.emit.y, r.emit.z)) > 0.0;
}

// Cell `i`'s colours as they show now into `LIFE_ROW` and `LIFE_GAIN`, and the emissive
// glyph bit on a crown or heart cell whose row, or the row it fades from, emits
// (`life_colour.wgsl`'s `emissive`).
fn lifeColours(i: u32, c: vec4<u32>, v: ptr<function, vec4<u32>>) {
    let slot = plantOf(c);
    let cap = lifeDraw.slot_cap;
    let t0 = tips[cap + slot];
    let fromAt = bitcast<u32>(tips[3u * cap + slot]);
    let view = RowView(lifeDraw.base, lifeDraw.rows, lifeDraw.keys, lifeDraw.fade);
    let key = lifeKeys[i];
    let prev = lifePrevKeys[i];
    let row = rowAt(view, key);
    var shown = row;
    var emits = lifeEmits(row);
    if (prev != key) {
        let start = startRow(view, prev, fromAt);
        shown = blendRows(start, row, fadeShare(pc.t.x, t0, view.fade));
        emits = emits || lifeEmits(start);
    }
    LIFE_ROW = array(shown.wood, shown.crown, shown.heart, shown.emit);
    LIFE_GAIN = tips[2u * cap + slot];
    let part = partOf(*v);
    if (emits && (part == CROWN || part == CROWN_HEART)) {
        (*v).r = (*v).r | 128u;
    }
}

// PLANT-MV: last picture's tip of slot `slot`: the seventh slot plane (`life_draw.rs`; read only
// while `life.motion.y` says the draw has it).
fn plantPrevTip(slot: u32) -> f32 {
    return tips[6u * lifeDraw.slot_cap + slot];
}

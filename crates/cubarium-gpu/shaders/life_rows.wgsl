// RF-LIFE: the colour table's rows and their fades, shared by `life_expand.wgsl` (the
// fade capture) and `life_colour.wgsl` (what a cell draws). Prepended to each by
// `life_feed.rs`; a module including it declares `rowOf: array<u32>` and `rows: array<Row>`.
//
// **The rows buffer** holds two regions: first the captured fade starts (`FROM` rows, one
// per shape cell of each instance retargeted mid-fade, `LifeFeed`'s allocator), then the
// colour table from `RowView::base` on (row 0 of the table: "no row yet").
//
// **Fades never jump** ("Nothing pops"): a cell's colour runs in a straight line from where
// it starts to its key's row over `fade` seconds from its instance's `t0`. It starts from
// its previous key's row, or, when its instance was retargeted while a fade was still
// running, from the colour it showed at that moment (`FROM_BIT` in its previous key: the
// index of its captured row in the instance's region).

struct Row {
    wood: vec4<f32>,
    crown: vec4<f32>,
    heart: vec4<f32>,
    emit: vec4<f32>,
}

// A cell's previous key with this bit set is an index into its instance's captured rows.
const FROM_BIT: u32 = 0x80000000u;

// Where the table starts in `rows`, its rows, the keys `rowOf` maps, and the fade's length.
struct RowView {
    base: u32,
    rows: u32,
    keys: u32,
    fade: f32,
}

// How far a fade begun at `t0` has gone at `t`: 0 at its start, 1 from `t0 + fade` on.
fn fadeShare(t: f32, t0: f32, fade: f32) -> f32 {
    if (fade <= 0.0) {
        return 1.0;
    }
    return clamp((t - t0) / fade, 0.0, 1.0);
}

// The table's row for `key` (row 0, black, when it has none yet).
fn rowAt(v: RowView, key: u32) -> Row {
    var r = 0u;
    if (key < v.keys) {
        r = rowOf[key];
    }
    if (r >= v.rows) {
        r = 0u;
    }
    return rows[v.base + r];
}

// `a` blended `s` of the way to `b`, `b` itself from 1 on; the alphas are `b`'s.
// SHADER-3070: one return (the RTX 3070 rule, `rtx3070_rules.rs`); `!(s >= 1.0)` keeps a NaN
// share on the blend, as the early return did.
fn blendRows(a: Row, b: Row, s: f32) -> Row {
    var o = b;
    if (!(s >= 1.0)) {
        o.wood = vec4<f32>(mix(a.wood.xyz, b.wood.xyz, s), b.wood.w);
        o.crown = vec4<f32>(mix(a.crown.xyz, b.crown.xyz, s), b.crown.w);
        o.heart = vec4<f32>(mix(a.heart.xyz, b.heart.xyz, s), b.heart.w);
        o.emit = vec4<f32>(mix(a.emit.xyz, b.emit.xyz, s), b.emit.w);
    }
    return o;
}

// Where a fade from `prev` to `key` starts: the captured row (`FROM_BIT`; `fromAt` is the
// instance's region start plus one, 0: none) or the previous key's row.
fn startRow(v: RowView, prev: u32, fromAt: u32) -> Row {
    var r: Row;
    if ((prev & FROM_BIT) != 0u && fromAt != 0u) {
        r = rows[fromAt - 1u + (prev & ~FROM_BIT)];
    } else {
        r = rowAt(v, prev & ~FROM_BIT);
    }
    return r;
}

// What a cell of key `key`, fading from `prev`, shows at `now` for an instance changing
// from `t0`.
fn shownRow(v: RowView, key: u32, prev: u32, fromAt: u32, t0: f32, now: f32) -> Row {
    var r: Row;
    if (prev == key) {
        r = rowAt(v, key);
    } else {
        r = blendRows(startRow(v, prev, fromAt), rowAt(v, key), fadeShare(now, t0, v.fade));
    }
    return r;
}

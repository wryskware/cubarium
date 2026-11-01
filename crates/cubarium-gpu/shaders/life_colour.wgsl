// RF-LIFE: plant colours from the colour table (`life_feed::LifeFeed::colour_rows`, plan
// §2.5). A row is a `voxel::VoxelStyle` (wood, crown, heart, emission; the alphas are the
// texture role, the face slots and the whole-emitter flag), found through `rowOf`, indexed
// by the cell's `ModelKey` index; row 0 is "no row yet".
//
// **A colour fade** ("Nothing pops"): a cell whose instance changed colour state draws a
// straight line from its previous key's row to its current key's, over `fade` seconds of
// the frame clock from the instance's `t0`, and ends on the current row exactly. Emission
// eases the same way. The alphas are not blended: they are the current row's.
//
// `resolve` writes every cell's row at `now`: the tests' and diagnostics' view of what the
// plant pass draws (checkpoint 4 takes `rowAt`, `fadeShare` and `blendRows` into it).

struct ColourParams {
    now: f32,
    fade: f32,
    cells: u32,
    rows: u32,
    keys: u32,
    _pad0: u32,
    _pad1: u32,
    _pad2: u32,
}

struct Row {
    wood: vec4<f32>,
    crown: vec4<f32>,
    heart: vec4<f32>,
    emit: vec4<f32>,
}

@group(0) @binding(0) var<uniform> cp: ColourParams;
// `LifeOut::cells` (`plants::pack_cell` words), `keys` and `prev_keys`.
@group(0) @binding(1) var<storage, read> cells: array<vec4<u32>>;
@group(0) @binding(2) var<storage, read> keys: array<u32>;
@group(0) @binding(3) var<storage, read> prevKeys: array<u32>;
// The instance table, `GpuInstance` as eight vec4 words: `t0` is word 18.
@group(0) @binding(4) var<storage, read> instances: array<vec4<u32>>;
@group(0) @binding(5) var<storage, read> rowOf: array<u32>;
@group(0) @binding(6) var<storage, read> rows: array<Row>;
@group(0) @binding(7) var<storage, read_write> outRows: array<Row>;

// How far a fade begun at `t0` has gone at `t`: 0 at its start, 1 from `t0 + fade` on.
fn fadeShare(t: f32, t0: f32, fade: f32) -> f32 {
    if (fade <= 0.0) {
        return 1.0;
    }
    return clamp((t - t0) / fade, 0.0, 1.0);
}

fn rowAt(key: u32) -> Row {
    var r = 0u;
    if (key < cp.keys) {
        r = rowOf[key];
    }
    if (r >= cp.rows) {
        r = 0u;
    }
    return rows[r];
}

// `a` blended `s` of the way to `b`, `b` itself from 1 on; the alphas are `b`'s.
fn blendRows(a: Row, b: Row, s: f32) -> Row {
    if (s >= 1.0) {
        return b;
    }
    var o = b;
    o.wood = vec4<f32>(mix(a.wood.xyz, b.wood.xyz, s), b.wood.w);
    o.crown = vec4<f32>(mix(a.crown.xyz, b.crown.xyz, s), b.crown.w);
    o.heart = vec4<f32>(mix(a.heart.xyz, b.heart.xyz, s), b.heart.w);
    o.emit = vec4<f32>(mix(a.emit.xyz, b.emit.xyz, s), b.emit.w);
    return o;
}

@compute @workgroup_size(64)
fn resolve(@builtin(global_invocation_id) id: vec3<u32>, @builtin(num_workgroups) groups: vec3<u32>) {
    let i = id.y * groups.x * 64u + id.x;
    if (i >= cp.cells) {
        return;
    }
    let slot = cells[i].y & 0x7FFFFu;
    let t0 = bitcast<f32>(instances[slot * 8u + 4u].z);
    let key = keys[i];
    let prev = prevKeys[i];
    if (prev == key) {
        outRows[i] = rowAt(key);
    } else {
        outRows[i] = blendRows(rowAt(prev), rowAt(key), fadeShare(cp.now, t0, cp.fade));
    }
}

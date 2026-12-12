// RF-WORLD: the scatter of the change lists into the resident lanes (render-feed plan §4.1,
// §5.1). `world_feed.rs` is the host.
//
// Material, water and pore bytes occupy three equal planes. Each record changes
// one byte atomically with respect to writes to the other three cells of that word.
// The host addresses mark words and their page directory together, every destination
// unique in the batch. The original cells still set dirty bits. A material record (or a whole slice of
// material) also ORs its brick into the third set, from word `2·dirty_words`: the bricks whose
// solidity may have changed, which the roof kernel (`rcore_roof.wgsl`) takes.
//
// One batch in `list`, word offsets in `P`:
//   [0, nm)                      material cells
//   [nm, nm + nw)                water cells
//   [.., + np)                   pore cells
//   a0, a1, a2                   the material, water and pore bytes, four a word, low first
//   [first, first + nk)          mark cells
//   writes                       (destination, value) pairs for marks and directory entries

struct Params {
    // World dims, and bricks along x and y.
    w: u32,
    h: u32,
    d: u32,
    bw: u32,
    bh: u32,
    // `scatter`: records per kind. `whole_byte`: n_mat is the cell count.
    n_mat: u32,
    n_wat: u32,
    n_por: u32,
    n_mark: u32,
    // `scatter`: where the mark cells start. `whole_byte`: the first cell.
    // `mark_bricks`: the first brick.
    first: u32,
    // `scatter`: where each lane's bytes start. `whole_byte`: plane and packed edge bytes.
    // `mark_bricks`: a[0] is the brick past the last, a[1] not 0 marks the material set too.
    a0: u32,
    a1: u32,
    a2: u32,
    // Words of one dirty set. `scatter` also ORs a record's brick into the second set (from
    // this word): the bricks a lane record touched, which the compose takes first.
    dirty_words: u32,
    writes: u32,
    n_writes: u32,
}

@group(0) @binding(0) var<uniform> P: Params;
@group(0) @binding(1) var<storage, read> list: array<u32>;
@group(0) @binding(2) var<storage, read_write> terrain: array<atomic<u32>>;
@group(0) @binding(3) var<storage, read_write> marks: array<u32>;
@group(0) @binding(4) var<storage, read_write> dirty: array<atomic<u32>>;

const GROUP: u32 = 256u;

// The flat invocation index over a grid that takes a second dimension past 65,535 groups.
fn flat(gid: vec3<u32>, groups: vec3<u32>) -> u32 {
    return gid.y * groups.x * GROUP + gid.x;
}

fn byte_at(base: u32, j: u32) -> u32 {
    return (list[base + j / 4u] >> ((j % 4u) * 8u)) & 0xFFu;
}

fn brick_of(cell: u32) -> u32 {
    let x = cell % P.w;
    let y = (cell / P.w) % P.h;
    let z = cell / (P.w * P.h);
    return ((z / 8u) * P.bh + y / 8u) * P.bw + x / 8u;
}

fn set_dirty(cell: u32) {
    let b = brick_of(cell);
    atomicOr(&dirty[b >> 5u], 1u << (b & 31u));
    atomicOr(&dirty[P.dirty_words + (b >> 5u)], 1u << (b & 31u));
}

// The cell's brick into the third set: a material record touched it.
fn set_material(cell: u32) {
    let b = brick_of(cell);
    atomicOr(&dirty[2u * P.dirty_words + (b >> 5u)], 1u << (b & 31u));
}

fn write_byte(cell: u32, plane: u32, v: u32) {
    let word = plane * (arrayLength(&terrain) / 3u) + (cell >> 2u);
    let shift = (cell & 3u) * 8u;
    atomicAnd(&terrain[word], ~(0xFFu << shift));
    atomicOr(&terrain[word], v << shift);
}

@compute @workgroup_size(256)
fn scatter(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(num_workgroups) groups: vec3<u32>) {
    let i = flat(gid, groups);
    if (i < P.n_writes) {
        let at = P.writes + i * 2u;
        marks[list[at]] = list[at + 1u];
    }
    let lanes = P.n_mat + P.n_wat + P.n_por;
    if (i >= lanes) {
        if (i - lanes < P.n_mark) {
            set_dirty(list[P.first + i - lanes]);
        }
        return;
    }
    let cell = list[i];
    if (cell >= P.w * P.h * P.d) {
        return;
    }
    if (i < P.n_mat) {
        write_byte(cell, 0u, byte_at(P.a0, i));
        set_material(cell);
    } else if (i < P.n_mat + P.n_wat) {
        write_byte(cell, 1u, byte_at(P.a1, i - P.n_mat));
    } else {
        write_byte(cell, 2u, byte_at(P.a2, i - P.n_mat - P.n_wat));
    }
    set_dirty(cell);
}

// At most three unaligned edge bytes. Whole words are copied directly.
@compute @workgroup_size(256)
fn whole_byte(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(num_workgroups) groups: vec3<u32>) {
    let i = flat(gid, groups);
    if (i >= P.n_mat) {
        return;
    }
    write_byte(P.first + i, P.a0, (P.a1 >> (8u * i)) & 0xFFu);
}

// Bricks `first .. a0` dirty: one invocation a dirty word.
@compute @workgroup_size(256)
fn mark_bricks(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(num_workgroups) groups: vec3<u32>) {
    let word = P.first / 32u + flat(gid, groups);
    let lo = max(P.first, word * 32u);
    let hi = min(P.a0, word * 32u + 32u);
    if (lo >= hi) {
        return;
    }
    let n = hi - lo;
    var bits = 0xFFFFFFFFu;
    if (n < 32u) {
        bits = (1u << n) - 1u;
    }
    atomicOr(&dirty[word], bits << (lo - word * 32u));
    if (P.a1 != 0u) {
        atomicOr(&dirty[2u * P.dirty_words + word], bits << (lo - word * 32u));
    }
}

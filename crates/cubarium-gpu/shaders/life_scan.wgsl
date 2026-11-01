// RF-LIFE: an exclusive prefix sum over `data[0..n]` in place, with the total written to
// `data[n]` (`cubarium_gpu::wgpu_backend::life_feed`). Three dispatches:
// - `scan_blocks`: one workgroup per block of 1024 values scans its block and writes the
//   block's total to `sums`;
// - `scan_sums`: one workgroup scans every block total, 1024 at a time with a carry, and
//   writes the grand total to `data[n]`;
// - `scan_add`: each block adds its block's offset.

struct ScanParams {
    n: u32,
    blocks: u32,
    _pad0: u32,
    _pad1: u32,
}

@group(0) @binding(0) var<uniform> sp: ScanParams;
@group(0) @binding(1) var<storage, read_write> data: array<u32>;
@group(0) @binding(2) var<storage, read_write> sums: array<u32>;

const BLOCK: u32 = 1024u;

var<workgroup> tmp: array<u32, 256>;

// The workgroup's inclusive scan of `v` (Hillis–Steele); `tmp[255]` then holds the total.
fn inclusive(li: u32, v: u32) -> u32 {
    tmp[li] = v;
    workgroupBarrier();
    for (var o = 1u; o < 256u; o <<= 1u) {
        var t = 0u;
        if (li >= o) {
            t = tmp[li - o];
        }
        workgroupBarrier();
        tmp[li] += t;
        workgroupBarrier();
    }
    return tmp[li];
}

@compute @workgroup_size(256)
fn scan_blocks(@builtin(workgroup_id) wg: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let base = wg.x * BLOCK + li * 4u;
    var v = array<u32, 4>(0u, 0u, 0u, 0u);
    var s = 0u;
    for (var k = 0u; k < 4u; k += 1u) {
        if (base + k < sp.n) {
            v[k] = data[base + k];
        }
        s += v[k];
    }
    var run = inclusive(li, s) - s;
    for (var k = 0u; k < 4u; k += 1u) {
        if (base + k < sp.n) {
            data[base + k] = run;
        }
        run += v[k];
    }
    if (li == 255u) {
        sums[wg.x] = tmp[255];
    }
}

@compute @workgroup_size(256)
fn scan_sums(@builtin(local_invocation_index) li: u32) {
    var carry = 0u;
    for (var c = 0u; c < sp.blocks; c += BLOCK) {
        let base = c + li * 4u;
        var v = array<u32, 4>(0u, 0u, 0u, 0u);
        var s = 0u;
        for (var k = 0u; k < 4u; k += 1u) {
            if (base + k < sp.blocks) {
                v[k] = sums[base + k];
            }
            s += v[k];
        }
        var run = carry + inclusive(li, s) - s;
        let total = tmp[255];
        workgroupBarrier();
        for (var k = 0u; k < 4u; k += 1u) {
            if (base + k < sp.blocks) {
                sums[base + k] = run;
            }
            run += v[k];
        }
        carry += total;
    }
    if (li == 0u) {
        data[sp.n] = carry;
    }
}

@compute @workgroup_size(256)
fn scan_add(@builtin(workgroup_id) wg: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let add = sums[wg.x];
    let base = wg.x * BLOCK + li * 4u;
    for (var k = 0u; k < 4u; k += 1u) {
        if (base + k < sp.n) {
            data[base + k] += add;
        }
    }
}

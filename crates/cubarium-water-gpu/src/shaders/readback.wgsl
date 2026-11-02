// GPU-WATER-D (from GPU-WATER-SPIKE): the tick's one readback. Every cell a kernel wrote this tick (the changed
// rows) goes into one list of (cell index, fill units), and the changed rows clear for the
// next tick. One atomic per workgroup places each workgroup's run of entries; past `cap` an
// entry is counted but not written (the host then reads the whole state once).

var<workgroup> wg_n: atomic<u32>;
var<workgroup> wg_at: u32;

@compute @workgroup_size(64)
fn compact(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    if li == 0u {
        atomicStore(&wg_n, 0u);
    }
    workgroupBarrier();
    let c = gid.x;
    var count = 0u;
    if c < P.plane {
        for (var w = 0u; w < P.words; w = w + 1u) {
            count = count + countOneBits(masks[c * P.words + w]);
        }
    }
    var off = 0u;
    if count > 0u {
        off = atomicAdd(&wg_n, count);
    }
    workgroupBarrier();
    if li == 0u {
        wg_at = atomicAdd(&glob[G_DELTAS], atomicLoad(&wg_n));
    }
    workgroupBarrier();
    if count > 0u {
        var j = wg_at + off;
        for (var w = 0u; w < P.words; w = w + 1u) {
            let wi = c * P.words + w;
            var m = masks[wi];
            masks[wi] = 0u;
            loop {
                if m == 0u {
                    break;
                }
                let bt = firstTrailingBit(m);
                m = m & (m - 1u);
                let i = (w * 32u + bt) * P.plane + c;
                if j < P.cap {
                    io[2u * j] = i;
                    io[2u * j + 1u] = free[i];
                }
                j = j + 1u;
            }
        }
    }
}

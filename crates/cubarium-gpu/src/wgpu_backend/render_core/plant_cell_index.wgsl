fn physicalCell(ordinal: u32) -> u32 {
    var slot = 0u;
    var left = ordinal;
    let cap = cp.slot_cap;
    for (var bit = cap; bit > 0u; bit >>= 1u) {
        let next = slot + bit;
        if (next <= cap) {
            let count = offsets[3u * cap + next];
            if (count <= left) {
                slot = next;
                left -= count;
            }
        }
    }
    return offsets[slot] + left;
}

// The plant visibility layer's sample (`core plant ids`, Rg32Uint), written by the visibility
// pass (`rcore_plant.wgsl` plantVisOf) and read by the shade (plantGroups): the cell's index
// plus one over its texel bits in `x`, the f32 view depth in `y`. Zero in both is the empty
// sample. The module that includes this declares `FEED_LIFE`.
//
// - Stamped plants (VRAM-PLANT-IDS): 13 texel bits (S up to 64), so 19 bits of index:
//   MAX_PLANT_CELLS = 2^18 fits.
// - FEED_LIFE (S at most 16): 11 texel bits leave 21 bits in `x`. The expansion holds every
//   stand's cells, losers of a voxel's claim included (World 5: 2.63M cells in 0.69M
//   voxels), more than 2^21. RF-W5-COLOUR: the index's top `PLANT_ID_HIGH` bits ride in the
//   depth word's lowest mantissa bits (a depth error under 2^-20 of itself), so the index
//   has 24 bits: `life_feed::MAX_DRAWN_CELLS` cells. Before, an index past 2^21 - 2
//   wrapped, and its pixels were shaded as another cell: its colour, its place's light.

const PLANT_ID_HIGH = 3u;

fn plantVisBits() -> u32 { return select(13u, 11u, FEED_LIFE); }
fn plantVisMask() -> u32 { return (1u << plantVisBits()) - 1u; }

// The sample of cell `cell1` (index plus one, at least 1) at texel bits `texel`, depth `depth`.
fn plantIdPack(cell1: u32, texel: u32, depth: f32) -> vec2<u32> {
    let d = bitcast<u32>(depth);
    if (FEED_LIFE) {
        let low = 32u - plantVisBits();
        let hi = (cell1 >> low) & ((1u << PLANT_ID_HIGH) - 1u);
        return vec2((cell1 << plantVisBits()) | texel, (d & ~((1u << PLANT_ID_HIGH) - 1u)) | hi);
    }
    return vec2((cell1 << plantVisBits()) | texel, d);
}

// Whether `s` holds no sample (the layer's clear value).
fn plantIdEmpty(s: vec2<u32>) -> bool {
    return s.x == 0u && s.y == 0u;
}

// The sample's cell index plus one.
fn plantIdCell(s: vec2<u32>) -> u32 {
    if (FEED_LIFE) {
        return (s.x >> plantVisBits()) | ((s.y & ((1u << PLANT_ID_HIGH) - 1u)) << (32u - plantVisBits()));
    }
    return s.x >> plantVisBits();
}

fn plantIdTexel(s: vec2<u32>) -> u32 {
    return s.x & plantVisMask();
}

fn plantIdDepth(s: vec2<u32>) -> f32 {
    if (FEED_LIFE) {
        return bitcast<f32>(s.y & ~((1u << PLANT_ID_HIGH) - 1u));
    }
    return bitcast<f32>(s.y);
}

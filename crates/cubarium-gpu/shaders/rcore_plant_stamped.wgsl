// The plant pass's cells without FEED_LIFE: today's stamped list, the volume's texels and
// the style slots (`rcore_plant.wgsl`'s own path). These never run.
fn lifeVoxel(i: u32, c: vec4<u32>, v: ptr<function, vec4<u32>>) -> bool { return false; }
fn lifeCellOf(i: u32) -> u32 { return i; }
fn lifeColours(i: u32, c: vec4<u32>, v: ptr<function, vec4<u32>>) {}
fn censusSpecies(i: u32) -> u32 { return 2u; }
// PLANT-MV: last picture's tip of plant `slot`. The stamped cells keep no previous tips (and
// write no velocity): this picture's.
fn plantPrevTip(slot: u32) -> f32 { return tips[slot]; }

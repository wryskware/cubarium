// WorldFeed's mark directory is one absolute word offset per 4³ page,
// followed by 64 words per allocated page. Zero means the whole page is bare.
fn mark_at(xyz: vec3<u32>, size: vec2<u32>) -> u32 {
    let grid = (size + vec2(3u)) / 4u;
    let p = xyz / 4u;
    let base = marks[p.x + grid.x * (p.y + grid.y * p.z)];
    var word = 0u;
    if (base != 0u) {
        let c = xyz % 4u;
        word = marks[base + c.x + 4u * c.y + 16u * c.z];
    }
    return word;
}

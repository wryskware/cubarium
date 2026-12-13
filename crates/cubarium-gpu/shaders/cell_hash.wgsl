// Shared by the world and the brick rebuild. Give crownLetsAt first-lap
// coordinates so both passes make the same decision across a seam.
fn cellHash(x: i32, y: i32, z: i32, salt: i32) -> u32 {
    var h = (u32(x) * 0x9E3779B1u) ^ (u32(y) * 0x85EBCA77u) ^ (u32(z) * 0xC2B2AE3Du)
        ^ (u32(salt) * 0x27D4EB2Fu);
    h ^= h >> 15u;
    h *= 0x2C1B3C6Du;
    h ^= h >> 12u;
    return h;
}

// The packer spreads transmission evenly down a column's crown cells.
fn crownPass(v: vec4<u32>) -> f32 { return f32(v.b >> 4u) / 15.0; }

fn crownLetsAt(v: vec4<u32>, c: vec3<i32>) -> bool {
    let h = cellHash(c.x, c.y, c.z, 32);
    return f32(h & 0xFFFFu) / 65536.0 < crownPass(v);
}

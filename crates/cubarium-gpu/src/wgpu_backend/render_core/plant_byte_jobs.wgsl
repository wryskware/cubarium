// One workgroup reads up to 64 real entries of a retained brick.
@group(0) @binding(25) var<storage,read> byteJobs: array<vec2<u32>>;
@group(0) @binding(26) var<storage,read> pageBounds: array<vec2<u32>>;
fn byteIndex(k: u32) -> u32 {
    let group = k / 64u;
    var b = 0xffffffffu;
    if (group < arrayLength(&byteJobs)) {
        let job = byteJobs[group];
        let page = pageBounds[job.x];
        let at = page.x + job.y + k % 64u;
        if (at < page.y) { b = at; }
    }
    return b;
}

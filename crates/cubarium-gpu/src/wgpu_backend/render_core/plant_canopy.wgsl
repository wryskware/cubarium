// The presenter lists only disc layers reaching a changed column. A repeated hit
// around a short torus appears twice, just as in the full disc walk.
@group(0) @binding(27) var<storage, read> columns: array<vec4<u32>>;
@group(0) @binding(28) var<storage, read> layers: array<u32>;

@compute @workgroup_size(64)
fn local_canopy(@builtin(global_invocation_id) id: vec3<u32>, @builtin(num_workgroups) groups: vec3<u32>) {
    let j = index(id, groups);
    if (j >= arrayLength(&columns)) { return; }
    let job = columns[j];
    var top = vec3<u32>(0u);
    for (var i = job.y; i < job.z; i++) {
        let layerId = layers[i];
        let c = discOf(layerId >> 2u, layerId & 3u).cell;
        if (c == 0u || any(top == vec3(c))) { continue; }
        if (c > top.x) { top = vec3(c, top.xy); }
        else if (c > top.y) { top = vec3(top.x, c, top.y); }
        else if (c > top.z) { top.z = c; }
    }
    var trans = vec4<f32>(1.0);
    var low = 65535u;
    var rest = false;
    for (var i = job.y; i < job.z; i++) {
        let layerId = layers[i];
        let d = discOf(layerId >> 2u, layerId & 3u);
        if (d.cell == 0u) { continue; }
        if (d.cell == top.x) { trans.x *= d.t; }
        else if (d.cell == top.y) { trans.y *= d.t; }
        else if (d.cell == top.z) { trans.z *= d.t; }
        else { trans.w *= d.t; low = min(low,d.cell); rest = true; }
    }
    let cell = vec4(top,select(0u,low,rest));
    let x = job.x % q.width;
    let z = job.x / q.width;
    var through = 1.0;
    var moved = false;
    for (var k = 0u; k < 4u; k++) {
        var value = 0u;
        var t = 0.0;
        if (cell[k] != 0u) {
            t = trans[k];
            through *= t;
            value = cell[k] | (quantise(through) << 16u);
        }
        let previous = atomicExchange(&canopy[planeAt(x,z,k)],value);
        moved = moved || previous != value;
        atomicStore(&canopy[4u*q.cols + job.x*4u + k],bitcast<u32>(t));
    }
    if (moved && q.dirty_on != 0u) {
        for (var y = 0u; y < q.bh; y++) {
            let b = (x >> 3u) + q.bw*(y + q.bh*(z >> 3u));
            atomicOr(&dirty[b >> 5u], 1u << (b & 31u));
        }
    }
}

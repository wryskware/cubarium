// SHADER-3070-TESTS: the functions as they were before SHADER-3070 (git show 2c08d9001^:<path>),
// verbatim, so that the tests can run each original beside its rewrite. Not a module.

// crates/cubarium-water-gpu/src/shaders/surface.wgsl
fn surface_of(c: u32) -> Stack {
    let b = sky_of(c);
    if b >= P.height {
        return Stack(NONE, ZERO64);
    }
    if !has_wet(c, b) {
        return Stack(b, rows64(b));
    }
    var y = b;
    loop {
        if y >= P.height || free[y * P.plane + c] < ONE {
            break;
        }
        y = y + 1u;
    }
    if y >= P.height {
        return Stack(P.height, rows64(P.height));
    }
    return Stack(y, add64_u32(rows64(y), free[y * P.plane + c]));
}


// crates/cubarium-water-gpu/src/shaders/pipes.wgsl
fn side_of(c: u32) -> Side {
    let b = sky_of(c);
    let st = stk_get(c);
    if (st.x >> 16u) == 1u {
        return Side(b, st.x & 0xffffu, st.y, mat_of(c));
    }
    return Side(b, b, 0u, mat_of(c));
}

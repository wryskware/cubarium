//! Bind sparse dispatch indices to the existing lighting kernels. The unmodified
//! lighting equations and the packed tool shaders share the same source.
const BYTE_JOBS: &str = include_str!("plant_byte_jobs.wgsl");

fn page_bytes(source: &str) -> String {
    let indexed = source.replace("let b = index(id, groups);\n    if (b >= total())",
        "let b = byteIndex(index(id, groups));\n    if (b == 0xffffffffu)");
    format!("{indexed}\n{BYTE_JOBS}")
}

pub(crate) fn colour() -> String {
    let source = page_bytes(super::COLOUR_WGSL)
        .replace("outRows[i] = cellRow(i, cp.now);","outRows[i] = cellRow(physicalCell(i), cp.now);")
        .replace("let c = cells[i];\n    let e = cellRow(i, cp.now)", "let i = physicalCell(ordinal);\n    let c = cells[i];\n    let e = cellRow(i, cp.now)")
        .replace("let i = index(id, groups);\n    if (i >= total()) {\n        return;\n    }\n    let i = physicalCell(ordinal);",
            "let ordinal = index(id, groups);\n    if (ordinal >= total()) { return; }\n    let i = physicalCell(ordinal);")
        .replace("glowBins[brick + 1u]", "glowBins[2u * brick + 1u]").replace("glowBins[brick]", "glowBins[2u * brick]");
    format!("{source}\n{}", include_str!("plant_cell_index.wgsl"))
}

pub(crate) fn canopy() -> String {
    format!("{}\n{}",page_bytes(include_str!("../../../shaders/canopy_build.wgsl")),include_str!("plant_canopy.wgsl"))
}

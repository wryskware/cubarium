//! Bind sparse dispatch indices to the existing lighting kernels. The unmodified
//! lighting equations and the packed tool shaders share the same source.
const BYTE_JOBS: &str = include_str!("plant_byte_jobs.wgsl");

/// The paged kernels' edit of a lighting kernel's dispatch index, in order. Declared (not
/// inline) so the shader listing guard (`single_exit_tests::unlisted_edited`) applies exactly the
/// edits the app makes: a function the app builds edited is held by its edited text only.
pub(crate) const PAGE_BYTES_EDITS: &[(&str, &str)] = &[(
    "let b = index(id, groups);\n    if (b >= total())",
    "let b = byteIndex(index(id, groups));\n    if (b == 0xffffffffu)",
)];

/// The paged colour kernel's edits, in order, after [`PAGE_BYTES_EDITS`].
pub(crate) const COLOUR_EDITS: &[(&str, &str)] = &[
    ("outRows[i] = cellRow(i, cp.now);", "outRows[i] = cellRow(physicalCell(i), cp.now);"),
    ("let c = cells[i];\n    let e = cellRow(i, cp.now)", "let i = physicalCell(ordinal);\n    let c = cells[i];\n    let e = cellRow(i, cp.now)"),
    (
        "let i = index(id, groups);\n    if (i >= total()) {\n        return;\n    }\n    let i = physicalCell(ordinal);",
        "let ordinal = index(id, groups);\n    if (ordinal >= total()) { return; }\n    let i = physicalCell(ordinal);",
    ),
    ("glowBins[brick + 1u]", "glowBins[2u * brick + 1u]"),
    ("glowBins[brick]", "glowBins[2u * brick]"),
];

/// `source` with `edits` made in order, each everywhere it occurs.
pub(crate) fn edited(source: &str, edits: &[(&str, &str)]) -> String {
    edits.iter().fold(source.to_owned(), |s, (from, to)| s.replace(from, to))
}

fn page_bytes(source: &str) -> String {
    format!("{}\n{BYTE_JOBS}", edited(source, PAGE_BYTES_EDITS))
}

pub(crate) fn colour() -> String {
    let source = edited(&page_bytes(super::COLOUR_WGSL), COLOUR_EDITS);
    format!("{source}\n{}", include_str!("plant_cell_index.wgsl"))
}

pub(crate) fn canopy() -> String {
    format!("{}\n{}",page_bytes(include_str!("../../../shaders/canopy_build.wgsl")),include_str!("plant_canopy.wgsl"))
}

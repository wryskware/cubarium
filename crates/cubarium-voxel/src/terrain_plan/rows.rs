use crate::registry::{Range, Row};
pub(crate) fn rows() -> Vec<Row> {
    let (p, n, f, a) = (
        Range::positive(),
        Range::nonneg(),
        Range::fraction(),
        Range::any(),
    );
    [
        (
            "coarse_cell_m",
            "m",
            p,
            "geological grid edge; must divide both world periods",
        ),
        ("shell_m", "m", p, "minimum roof and basin shell thickness"),
        ("channel_width_m", "m", p, "principal channel bed width"),
        (
            "channel_max_cut_m",
            "m",
            n,
            "maximum deliberate channel incision",
        ),
        (
            "channel_grade",
            "m/m",
            n,
            "descending principal channel grade",
        ),
        (
            "channel_slope_cost",
            "ratio",
            n,
            "cost of leaving the local fall line",
        ),
        (
            "channel_hardness_cost",
            "ratio",
            n,
            "cost of cutting resistant ground",
        ),
        (
            "channel_smooth_m",
            "m",
            p,
            "channel smoothing control chord tolerance",
        ),
        ("channel_depth_m", "m", n, "desired extra bed incision"),
        (
            "channel_end_scale",
            "fraction",
            f,
            "channel width and depth taper at endpoints",
        ),
        (
            "channel_variation",
            "fraction",
            f,
            "channel width and depth variation amplitude",
        ),
        (
            "channel_variation_m",
            "m",
            p,
            "channel width and depth variation wavelength",
        ),
        (
            "tidy_passes",
            "sweeps",
            Range::closed(0.0, 32.0),
            "bounded final cleanup",
        ),
        (
            "plan.origin_m.*",
            "m",
            a,
            "translation of graph, fields and geology",
        ),
        ("plan.base_m", "m", p, "shared lowland elevation"),
        ("plan.spring_m.*", "m", a, "local principal spring location"),
        (
            "plan.nodes.*.position_m.*",
            "m",
            a,
            "local feature position",
        ),
        ("plan.nodes.*.radius_m", "m", p, "compact feature support"),
        ("plan.nodes.*.relief_m", "m", a, "signed feature relief"),
        (
            "plan.curves.*.points_m.*.*",
            "m",
            a,
            "unwrapped curve control points",
        ),
        (
            "plan.curves.*.winding.*",
            "laps",
            a,
            "curve endpoint winding",
        ),
        ("plan.curves.*.width_m", "m", p, "compact curve support"),
        (
            "plan.curves.*.relief_m",
            "m",
            a,
            "signed swept profile relief",
        ),
        (
            "plan.basins.*.position_m.*",
            "m",
            a,
            "point inside intended bowl",
        ),
        (
            "plan.basins.*.level_m",
            "m",
            p,
            "desired finite water plane",
        ),
        ("plan.frames.*.origin_m.*", "m", a, "local opening mouth"),
        (
            "plan.frames.*.yaw_rad",
            "radians",
            a,
            "opening frame rotation",
        ),
        (
            "plan.frames.*.size_m.*",
            "m",
            p,
            "opening width height depth",
        ),
        (
            "fields.wavelength_m",
            "m",
            p,
            "coarsest periodic relief wavelength",
        ),
        ("fields.broad_m", "m", n, "broad noise amplitude"),
        ("fields.ridged_m", "m", n, "ridged noise amplitude"),
        (
            "fields.octaves",
            "octaves",
            Range::closed(0.0, 16.0),
            "fixed octave work budget",
        ),
        (
            "fields.persistence",
            "ratio",
            f,
            "successive octave amplitude",
        ),
        (
            "fields.lacunarity",
            "ratio",
            Range::at_least(1.0),
            "successive octave frequency",
        ),
        (
            "fields.warp_m",
            "m",
            n,
            "periodic two-component warp amplitude",
        ),
        ("fields.warp_wavelength_m", "m", p, "warp field wavelength"),
        (
            "fields.mantle_m",
            "m",
            n,
            "initial loose weathered sediment",
        ),
        (
            "fields.hardness.*",
            "fraction",
            f,
            "soft and hard stratum endpoints",
        ),
        (
            "fields.bedrock_hardness",
            "fraction",
            f,
            "bedrock material threshold",
        ),
        ("fields.strata_m", "m", p, "vertical band wavelength"),
        ("fields.strata_warp_m", "m", n, "periodic band displacement"),
        (
            "fields.geology_wavelength_m",
            "m",
            p,
            "regional geology wavelength",
        ),
        (
            "fields.band_share",
            "fraction",
            f,
            "hardness contributed by vertical bands",
        ),
        ("fields.core_m", "m", n, "impermeable core height"),
        ("fields.core_blend_m", "m", p, "core transition thickness"),
        (
            "streams.layout",
            "seed salt",
            n,
            "independent layout stream",
        ),
        (
            "streams.detail",
            "seed salt",
            n,
            "independent detail stream",
        ),
        (
            "streams.geology",
            "seed salt",
            n,
            "independent geology stream",
        ),
        (
            "streams.cavities",
            "seed salt",
            n,
            "independent cavity stream",
        ),
    ]
    .into_iter()
    .map(|(key, unit, range, what)| {
        Row::new(format!("world.landform.planned.{key}"), unit, range, what).optional()
    })
    .chain(super::crater::rows())
    .chain(super::massif::rows())
    .chain(super::ridge::rows())
    .chain(super::scarp::rows())
    .chain(crate::terrain_stack::rows())
    .collect()
}

//! RF-LIFE's CPU side: the fill quantisation thins exactly as `keeps` does, and a shape cell
//! names its neighbours. The GPU expansion is checked against `stamp_plant_turned` in
//! `crates/cubarium/tests/it/gpu_life_expand.rs`.
use super::*;

/// `keeps` keeps a cell iff `threshold / 2^24 < f`; the GPU asks `threshold < fill_q24(f)`.
/// Both agree for every threshold at and around a fraction's own step, for fractions on a
/// step, between steps, at the ends and out of range.
#[test]
fn the_quantised_fill_keeps_exactly_the_cells_the_fraction_keeps() {
    let step = 1.0 / f64::from(FULL);
    let fractions = [
        -0.5,
        0.0,
        step * 0.5,
        step,
        0.25,
        0.25 + step * 0.25,
        0.5 - step * 0.75,
        1.0 / 3.0,
        0.9999999,
        1.0 - step,
        1.0 - step * 0.5,
        1.0,
        1.5,
        f64::NAN,
    ];
    for f in fractions {
        let q = fill_q24(f);
        let around = if f.is_finite() {
            (f.clamp(0.0, 1.0) * f64::from(FULL)) as i64
        } else {
            0
        };
        for t in (around - 3..=around + 3).chain([0, i64::from(FULL) - 1]) {
            if !(0..i64::from(FULL)).contains(&t) {
                continue;
            }
            let t = t as u32;
            let cpu = f > 0.0 && (f >= 1.0 || (f64::from(t) * step) < f);
            assert_eq!(t < q, cpu, "fraction {f}, threshold {t}, fill {q}");
        }
    }
}

/// Each cell carries its four unturned neighbours' tags and materials (+x, −x, +z, −z), and
/// [`NO_TAG`] where the shape holds none.
#[test]
fn a_shape_cell_names_the_tags_of_its_neighbours() {
    let keys = KeyLayout {
        materials: 24,
        bands: 4,
        wilt_levels: 4,
        warm: 1,
        lip_material: 2,
    };
    let mut lib = ShapeLib::new(keys);
    let cell = |offset, tag, material| ShapeCell {
        offset,
        tag,
        material,
        rank: 0,
    };
    let id = lib
        .push(
            &[
                cell([0, 0, 0], 0x10, 5),
                cell([1, 0, 0], 0x21, 6),
                cell([0, 0, -1], 0x30, 7),
            ],
            0,
            None,
        )
        .unwrap();
    assert_eq!(id, 0);
    let words = lib.words();
    let centre = words[1];
    assert_eq!(centre[2], 0x21 | 0xFF << 8 | 0xFF << 16 | 0x30 << 24);
    assert_eq!(centre[3], 6 | 7 << 24);
    let east = words[2];
    assert_eq!(east[2] >> 8 & 0xFF, 0x10, "its −x neighbour is the centre");
}

/// An offset the GPU cannot pack is refused, not wrapped.
#[test]
fn a_shape_past_the_packing_is_refused() {
    let keys = KeyLayout {
        materials: 24,
        bands: 4,
        wilt_levels: 4,
        warm: 1,
        lip_material: 2,
    };
    let mut lib = ShapeLib::new(keys);
    let far = ShapeCell {
        offset: [512, 0, 0],
        tag: 0,
        material: 0,
        rank: 0,
    };
    assert!(lib.push(&[far], 0, None).is_err());
}

/// The life shaders parse and validate (naga, no device), so a GPU run fails only on behaviour.
#[test]
fn the_life_shaders_validate() {
    for (name, source) in [
        ("life_expand", EXPAND_WGSL),
        ("life_scan", include_str!("../../shaders/life_scan.wgsl")),
        ("life_colour", COLOUR_WGSL),
        ("canopy_build", include_str!("../../shaders/canopy_build.wgsl")),
        ("glow_build", include_str!("../../shaders/glow_build.wgsl")),
    ] {
        let module = naga::front::wgsl::parse_str(source)
            .unwrap_or_else(|e| panic!("{name}: {}", e.emit_to_string(source)));
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        )
        .validate(&module)
        .unwrap_or_else(|e| panic!("{name}: {}", e.emit_to_string(source)));
    }
}

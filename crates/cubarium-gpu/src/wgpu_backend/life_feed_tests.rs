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

/// PIC-SHAPES: a library's copies share its cells but not its growth: shapes pushed to one copy
/// (across the runs' boundary) leave the other as it was, and every shape reads back its own
/// cells in the GPU's order.
#[test]
fn a_copy_of_the_library_keeps_its_shapes_while_the_other_grows() {
    let keys = KeyLayout { materials: 24, bands: 4, wilt_levels: 4, warm: 1, lip_material: 2 };
    let row = |n: i32, tag: u8| -> Vec<ShapeCell> { (0..n).map(|dx| ShapeCell { offset: [dx - n / 2, 0, 0], tag, material: 3, rank: 0 }).collect() };
    let mut lib = ShapeLib::new(keys);
    lib.push(&row(3, 1), 0, None).unwrap();
    let kept = lib.clone();
    // 1000 cells a shape: the 17th passes the first run (16384 cells).
    for i in 0..20u8 {
        let mut cells = Vec::new();
        for dy in 0..10 {
            cells.extend(row(100, i).into_iter().map(|c| ShapeCell { offset: [c.offset[0], dy, 0], ..c }));
        }
        lib.push(&cells, 9, None).unwrap();
    }
    assert_eq!((kept.len(), lib.len()), (1, 21));
    assert_eq!(kept.model(0), lib.model(0));
    assert!(kept.model(1).is_empty(), "the copy has no shape 1");
    let words = lib.words();
    assert_eq!(words.len(), 21 + 3 + 20 * 1000);
    for id in 0..21u32 {
        let cells = lib.model(id);
        assert_eq!(cells.len() as u32, lib.cell_count(id));
        // Its cells are the ones its head points at in the GPU's list, in order.
        let first = 21 + words[id as usize][0] as usize;
        assert_eq!(cells, &words[first..first + cells.len()]);
        // Every cell of shape `id` carries its own tag (shape 0: tag 1; shape i + 1: tag i).
        let tag = if id == 0 { 1 } else { id - 1 };
        assert!(cells.iter().all(|c| c[1] & 255 == tag), "shape {id} reads another's cells");
    }
}

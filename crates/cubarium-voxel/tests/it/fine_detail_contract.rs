//! FINE-SKIN-APP, independent contract tests for `[render.fine]`'s detail, draw mode and
//! defaults, read from TOML text the way a config file gives them. Pixel sizes are explicit
//! (6 and 3, not the shipped 4 and 2), so nothing here pins a tuned default.

#![forbid(unsafe_code)]

use std::collections::BTreeMap;

use cubarium_voxel::registry::{FineAnimalDraw, FineConfig, FineDetail, fine_render, from_value};

fn parse(text: &str) -> Result<FineConfig, String> {
    from_value(toml::Value::Table(text.parse::<toml::Table>().map_err(|e| e.to_string())?))
}

/// Each detail takes its own size at 1080 rows and scales it by rows / 1080, whatever the
/// width: 720 (2/3), 1200 (a 16:10 1920x1200 frame, 10/9), 1440 (4/3), 1600 (a 3:2 frame,
/// 40/27) and 2160 (2x). Swapping the two sizes, or scaling by width or by a 16:9-derived
/// height, fails.
#[test]
fn each_detail_takes_its_own_1080_size_scaled_by_the_frame_height() {
    let normal = parse("detail = \"normal\"\nnormal_px = 6.0\nfine_px = 3.0").unwrap();
    let fine = parse("detail = \"fine\"\nnormal_px = 6.0\nfine_px = 3.0").unwrap();
    assert_eq!((normal.detail, fine.detail), (FineDetail::Normal, FineDetail::Fine));
    for (rows, scale) in [(1080u32, 1.0f32), (720, 2.0 / 3.0), (1200, 10.0 / 9.0), (1440, 4.0 / 3.0), (1600, 40.0 / 27.0), (2160, 2.0)] {
        let (n, f) = (normal.target_px(rows), fine.target_px(rows));
        assert!((n - 6.0 * scale).abs() < 1e-4, "normal at {rows} rows: {n}, want {}", 6.0 * scale);
        assert!((f - 3.0 * scale).abs() < 1e-4, "fine at {rows} rows: {f}, want {}", 3.0 * scale);
    }
}

/// With nothing set: the fine pass is off and a rigged animal draws as skin.
#[test]
fn by_default_the_fine_pass_is_off_and_animals_draw_as_skin() {
    for cfg in [parse("").unwrap(), FineConfig::default()] {
        assert!(!cfg.enabled, "the fine pass is on by default");
        assert_eq!(cfg.animal_draw, FineAnimalDraw::Skin);
    }
    assert_eq!(parse("animal_draw = \"live\"").unwrap().animal_draw, FineAnimalDraw::Live);
}

/// A mode outside its names, or a key the table does not have, is refused naming the bad
/// text; a non-positive pixel size fails the registry check naming its row.
#[test]
fn bad_fine_values_are_refused_by_name() {
    for (text, named) in [("detail = \"ultra\"", "ultra"), ("detail = \"Fine\"", "Fine"), ("animal_draw = \"mesh\"", "mesh"), ("target_px = 4.0", "target_px")] {
        let err = parse(text).expect_err(text);
        assert!(err.contains(named), "{text}: the error does not name {named:?}: {err}");
    }
    for key in ["normal_px", "fine_px"] {
        for bad in ["0.0", "-2.0"] {
            let cfg = parse(&format!("{key} = {bad}")).unwrap();
            let err = fine_render().check(&BTreeMap::from([("fine", cfg)])).expect_err(key);
            assert!(err.contains(&format!("render.fine.{key}")), "{key} = {bad}: {err}");
        }
    }
}

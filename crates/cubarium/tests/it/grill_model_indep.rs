//! GRILL-MODEL-TESTS (independent): the renderer draws a built grill as the picked Fieldstone
//! model `grill-stone-a`, by default and in the shipped desktop config (which names no grill),
//! and the model fits the grill's 5 x 5 cell footprint at the app's 0.125 m voxel, anchored at
//! the footprint's low corner, standing in for the ring's cells.

use std::path::PathBuf;

use cubarium::voxel::buildings::{self, BuildingsConfig, Library, Subject};
use cubarium_gpu::wgpu_backend::render_core::FinePlace;
use cubarium_voxel_sim::colony::ColonyMarks;
use cubarium_voxel_sim::colony::marks::{StandingKind, StandingMark};

const APP_VOXEL_M: f64 = 0.125;
const PICK: &str = "grill-stone-a";

fn root() -> PathBuf {
    cubarium::manifest_dir().join("../..")
}

fn models_dir() -> PathBuf {
    root().join(BuildingsConfig::default().models_dir)
}

#[test]
fn the_default_and_the_shipped_desktop_config_draw_a_grill_as_the_fieldstone_model() {
    assert_eq!(BuildingsConfig::default().candidate(Subject::Grill), PICK);
    // The shipped desktop config predates the grill's key: it loads and takes the default.
    let shipped = cubarium::voxel::load_config(&root().join("config/desktop/terrarium.toml")).expect("the desktop config loads");
    assert_eq!(shipped.render.buildings.candidate(Subject::Grill), PICK);
    // The model is listed as a grill candidate in the folder's index, so it is loaded at all.
    let lists = buildings::candidates(&models_dir()).unwrap();
    let grills = lists.iter().find(|(s, _)| *s == Subject::Grill).map(|(_, l)| l.clone()).unwrap_or_default();
    assert!(grills.iter().any(|n| n == PICK), "info.json lists grill candidates {grills:?}");
}

#[test]
fn a_built_grill_mark_draws_the_fieldstone_model_and_hides_its_ring_cells() {
    let dir = models_dir();
    let palette = buildings::read_palette(&dir.join("palette.json")).unwrap();
    let model = buildings::read_model(&dir.join(format!("{PICK}.fvx")), PICK, &palette, APP_VOXEL_M).unwrap();
    let lib = Library {
        models: vec![model],
        subjects: vec![(Subject::Grill, vec![(PICK.to_string(), Some(0))])],
        failed: vec![],
    };
    let (x0, y, z0) = (20u32, 6u32, 30u32);
    let ring: Vec<[u32; 3]> = (x0..x0 + 5)
        .flat_map(|x| (z0..z0 + 5).map(move |z| [x, y + 1, z]))
        .filter(|&[x, _, z]| x == x0 || x == x0 + 4 || z == z0 || z == z0 + 4)
        .collect();
    assert_eq!(ring.len(), 16);
    let mark = StandingMark { id: 9, kind: StandingKind::Grill, origin: [x0, y, z0], built: true, cells: ring.clone() };
    let marks = ColonyMarks { standing: vec![mark], ..ColonyMarks::default() };
    let list = buildings::standing(&marks);
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].subject, Subject::Grill);
    let (drawn, hidden) = buildings::instances(&list, &lib, &BuildingsConfig::default(), 3);
    assert_eq!(drawn.len(), 1, "the built grill draws no model");
    assert_eq!(drawn[0].model, 3, "the grill draws another model than {PICK}");
    let FinePlace::Building { pos, .. } = drawn[0].place else { panic!("not placed as a building: {:?}", drawn[0].place) };
    assert_eq!(pos, [x0 as f32, (y + 1) as f32, z0 as f32], "the model's frame is not at the footprint's low corner");
    let mut hidden = hidden;
    hidden.sort();
    assert_eq!(hidden, ring, "the model must stand in for exactly the ring's cells");
}

#[test]
fn the_fieldstone_model_fills_the_five_by_five_footprint_from_its_low_corner() {
    let f = cubarium::voxel::fine::read_fvx(&models_dir().join(format!("{PICK}.fvx"))).unwrap();
    assert!(!f.cells.is_empty());
    // `voxel_m` is the file's fine voxel: a world cell holds `per_world` of them along an edge.
    let fine_per_cell = APP_VOXEL_M / f64::from(f.voxel_m);
    for (axis, name) in [(0usize, "x"), (2, "z")] {
        let lo = f.cells.iter().map(|c| c.p()[axis]).min().unwrap();
        let hi = f.cells.iter().map(|c| c.p()[axis]).max().unwrap();
        let lo_cells = f64::from(lo) / fine_per_cell;
        let hi_cells = f64::from(hi + 1) / fine_per_cell;
        // Inside cells 0..5 of the footprint, and wider than 4 cells (not a 3 x 3 or 4 x 4 grill).
        assert!(lo_cells >= -1e-6, "{name}: the model starts {lo_cells} cells before the footprint's low corner");
        assert!(hi_cells <= 5.0 + 1e-6, "{name}: the model reaches {hi_cells} cells, past the 5-cell footprint");
        assert!(hi_cells - lo_cells > 4.0, "{name}: the model spans only {} cells", hi_cells - lo_cells);
    }
}

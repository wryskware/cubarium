//! PAL-LIMIT: **a model list whose palettes pass 2^20 rows still goes up and draws.** Wrysk's
//! 512 x 256 x 512 world (World 6 kept, 12-09) held 2944 meadow bricks of up to 795 colours
//! each, 1 234 742 palette rows in all, and the fine pass refused the whole list
//! ("too many fine palette entries"), so the game drew its first frame and then nothing. No
//! field holds a palette row in 20 bits (an entry's first row is an `i32`, a face's colour a
//! 12-bit index past it), so the only limit is the arena's size on the device.
//!
//! The fixture: 257 one-voxel red models of [`MAX_COLOURS`] rows each (1 052 672 rows), then a
//! green 2 x 2 x 2 block, its one row past 2^20. Uploaded through the call that failed
//! (`set_fine_models_with_room`) and drawn, the block must draw as a cold pass of the block
//! alone draws it: a row read at the wrong place would read a red filler row.
//!
//! A child of `core_tests`; GPU only, skips without an adapter.
#![forbid(unsafe_code)]

use super::*;
use crate::fine::{Colour, Fill, Grid, LodLook, MAX_COLOURS, Model, ModelSpec};
use crate::wgpu_backend::render_core::{FineInstance, FinePlace, FineScene};

fn view() -> CoreView {
    CoreCamera::framing([12.0, 5.5, 6.0], 20.0, 25.0, 35.0, 12.0, PIC).view(PIC)
}

fn far(a: &[u8], b: &[u8]) -> usize {
    a.chunks(4).zip(b.chunks(4)).filter(|(x, y)| x.iter().zip(y.iter()).any(|(p, q)| p.abs_diff(*q) > 16)).count()
}

fn model(name: &str, cells: Vec<[i32; 3]>, palette: Vec<Colour>) -> Model {
    Model::build(
        &ModelSpec { name: name.into(), finest: 1.0, anchor: [0.0; 3], levels: 1, fill: Fill::Ball, rigged: false },
        Grid::from_cells(cells.into_iter().map(|c| (c, 0, 0))),
        palette,
    )
    .unwrap()
}

#[test]
fn models_whose_palettes_pass_two_to_the_twenty_rows_upload_and_draw() {
    let Some(mut rig) = rig() else { return };
    rig.load(&Scene::empty().floor());
    let v = view();
    let red = Colour { base: [1.0, 0.0, 0.0], emit: None };
    let filler = model("red filler", vec![[0, 0, 0]], vec![red; MAX_COLOURS]);
    let fillers = (1usize << 20) / MAX_COLOURS + 1;
    let block: Vec<[i32; 3]> = (0..8).map(|i| [i & 1, i >> 1 & 1, i >> 2 & 1]).collect();
    let green = || model("green block", block.clone(), vec![Colour { base: [0.0, 1.0, 0.0], emit: None }]);
    let mut models = vec![filler; fillers];
    models.push(green());
    let rows: usize = models.iter().map(|m| m.palette.len()).sum();
    assert!(rows > 1 << 20 && rows - 1 >= 1 << 20, "fixture: {rows} rows, the block's row past 2^20");

    let shot = |core: &mut RenderCore| {
        core.set_fine_clock(1.0);
        let rgba = rig.shot(core, &v, CoreLook::default()).rgba;
        (rgba, core.fine_stats().unwrap())
    };
    let instance = |model: usize| FineInstance { key: 7, model, place: FinePlace::Free { pos: [11.0, 5.0, 6.0], heading: 0.0 } };
    let at_once = LodLook { fade_s: 0.0, ..LodLook::default() };

    // The app's call: an empty scene, then the whole list with room for puts.
    let mut big = rig.core();
    big.set_fine(&rig.gpu, &rig.r, Some(FineScene::default())).unwrap();
    big.set_fine_models_with_room(&rig.gpu, models, 32 << 20).expect("a list past 2^20 palette rows goes up");
    big.set_fine_instances(vec![instance(fillers)], at_once, Some(0));
    let (got, st) = shot(&mut big);
    assert_eq!(st.instances, 1, "fixture: the block is in view: {st:?}");

    let mut cold = rig.core();
    cold.set_fine(&rig.gpu, &rig.r, Some(FineScene { models: vec![green()], ..Default::default() })).unwrap();
    cold.set_fine_instances(vec![instance(0)], at_once, Some(0));
    let (want, _) = shot(&mut cold);

    // The block in red (a row read below 2^20) differs from the green one in many pixels.
    let mut red_cold = rig.core();
    red_cold.set_fine(&rig.gpu, &rig.r, Some(FineScene { models: vec![model("red block", block.clone(), vec![red])], ..Default::default() })).unwrap();
    red_cold.set_fine_instances(vec![instance(0)], at_once, Some(0));
    let (wrong, _) = shot(&mut red_cold);
    let d0 = far(&wrong, &want);
    assert!(d0 >= 20, "fixture: the red and green blocks differ in only {d0} pixels");
    assert_eq!(far(&got, &want), 0, "the block past 2^20 rows differs from a cold pass of it alone in {} pixels (red would in {d0})", far(&got, &want));
    rig.no_errors();
}

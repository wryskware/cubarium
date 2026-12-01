//! A held tile keeps its last depths until its repaint: removing the upper of two
//! overlapping sheets never leaves a tile with no caster, and once the tile budget's
//! frames have passed nothing of the removed sheet is left.
use super::*;

#[test]
fn removal_holds_each_tile_until_its_repaint() {
    let patch: Vec<_> = (0..8).flat_map(|z| (0..8).map(move |x| [x, 0, z])).collect();
    let mut f = Field::new(true, &patch);
    set_sun(&mut f.rig, [0., 1., 0.]);
    let mut records = Vec::new();
    for y in [8, 16] {
        for z in (0..D).step_by(8) {
            for x in (0..W).step_by(8) {
                records.push(instance(records.len() as u32, f.shape, (x, y, z)));
            }
        }
    }
    let removed: Vec<_> = records[records.len() / 2..].iter().map(|r| r.slot).collect();
    let look = CoreLook { shadow_hold_tiles: true, ..cached(false) };
    let budget = look.shadow_tiles_per_frame as usize;
    f.feed.upsert(&records);
    f.publish(look, 1.);
    f.settle(CoreLook { shadow_tiles_per_frame: u32::MAX, ..look }, 3);
    // One sample at the centre of every tile: the lower sheet's top is 9, the upper's 17.
    let sample = |d: &Depths| {
        let row = d.side / look.shadow_tile_texels as usize;
        let q = move |i: usize, n: u32| (i as f32 + 0.5) * n as f32 / row as f32;
        (0..row * row).map(|i| d.at(q(i % row, W), q(i / row, D))).collect::<Vec<_>>()
    };
    let tiles = sample(&f.depths(true)).len();
    f.feed.remove(&removed);
    f.publish(look, 1.);
    for i in 1..=tiles.div_ceil(budget) {
        f.frame(look);
        let heights = sample(&f.depths(true));
        let lower = heights.iter().filter(|h| (**h - 9.).abs() < 0.001).count();
        let upper = heights.iter().filter(|h| (**h - 17.).abs() < 0.001).count();
        assert_eq!(lower + upper, tiles, "a tile lost both sheets on frame {i}");
        assert_eq!(lower, tiles.min(i * budget), "tiles repainted by frame {i}");
    }
    assert!(!f.core.shadow_work_pending());
    f.rig.no_errors();
}

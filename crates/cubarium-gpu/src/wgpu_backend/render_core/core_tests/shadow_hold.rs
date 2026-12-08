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
    let look = CoreLook { shadow_tiles_per_frame: 1, shadow_tile_texels: 512, ..cached(false) };
    let budget = look.shadow_tiles_per_frame as usize;
    // One sample at the centre of every tile: the lower sheet's top is 9, the upper's 17.
    let sample = |d: &Depths| {
        let row = d.side / look.shadow_tile_texels as usize;
        let q = move |i: usize, n: u32| (i as f32 + 0.5) * n as f32 / row as f32;
        (0..row * row).map(|i| d.at(q(i % row, W), q(i / row, D))).collect::<Vec<_>>()
    };
    for hold in [true, false] {
        let look = CoreLook { shadow_hold_tiles: hold, ..look };
        f.feed.upsert(&records);
        f.publish(look, 1.);
        f.settle(CoreLook { shadow_tiles_per_frame: u32::MAX, ..look }, 3);
        let before = sample(&f.depths(true));
        assert!(before.iter().all(|h| (h - 17.).abs() < 0.001));
        let tiles = before.len();
        f.feed.remove(&removed);
        f.publish(look, 1.);
        for i in 1..=tiles.div_ceil(budget) {
            f.frame(look);
            let heights = sample(&f.depths(true));
            let lower = heights.iter().filter(|h| (**h - 9.).abs() < 0.001).count();
            let untouched = if hold { 17. } else { 0. };
            let waiting = heights.iter().filter(|h| (**h - untouched).abs() < 0.001).count();
            assert_eq!(lower + waiting, tiles, "unexpected depth on frame {i} with hold={hold}");
            assert_eq!(lower, tiles.min(i * budget), "tiles repainted by frame {i} with hold={hold}");
        }
        assert!(!f.core.shadow_work_pending());
    }
    f.rig.no_errors();
}

#[test]
fn held_tiles_repaint_before_the_first_read_after_night_or_out_of_view() {
    let mut f = Field::new(true, &[[0; 3]]);
    let daylight = [0., 1., 0.];
    let look = CoreLook { shadow_tiles_per_frame: 1, shadow_index_pages_per_frame: 1, shadow_tile_texels: 512, ..cached(false) };
    let warm = CoreLook { shadow_tiles_per_frame: 16, shadow_index_pages_per_frame: 16, ..look };
    let full_view = f.view;
    // The two columns are in distinct source pages and receiver tiles. Each
    // keeps a lower caster, so clearing without repaint would leave a hole.
    let xs = [2, 12];
    for night in [true, false] {
        let records = xs.into_iter().enumerate().flat_map(|(i, x)| {
            [instance(2 * i as u32, f.shape, (x, 5, 2)), instance(2 * i as u32 + 1, f.shape, (x, 9, 2))]
        }).collect::<Vec<_>>();
        f.feed.upsert(&records);
        f.publish(look, 1.);
        set_sun(&mut f.rig, daylight);
        f.settle(warm, 3);
        if night {
            // DUSK-SHADOWS: a set sun (one a hair up still casts).
            set_sun(&mut f.rig, [1., 0., 0.]);
        } else {
            f.view = two_views([30., G, 17.], 2.)[0].1;
        }
        f.frame(look);
        f.feed.remove(&[1, 3]);
        f.publish(look, 1.);
        f.frame(look);
        if !night {
            f.frame(look);
        }
        assert!(!f.core.shadow_work_pending());
        let held = f.depths(true);
        for x in xs {
            held.expect(x as f32 + 0.5, 2.5, 10.);
        }

        set_sun(&mut f.rig, daylight);
        f.view = full_view;
        f.frame(look);
        let shown = f.depths(false);
        for x in xs {
            shown.expect(x as f32 + 0.5, 2.5, 6.);
        }
        f.rig.no_errors();
    }
}

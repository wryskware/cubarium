//! Late allocation failures on a device without ray queries. Compare to a
//! marched frame and check a geometrically shadowed floor pixel in that frame.
use super::*;
use std::sync::{Arc, atomic::{AtomicUsize, Ordering}};

fn wall_field() -> Field {
    let mut f = Field::new(false, &[[0; 3]]);
    assert!(!f.rig.gpu.ray_queries(), "this fixture requires a non-ray-query device");
    let mut wall = f.floor.clone();
    for y in 2..8 {
        for z in 8..16 {
            wall.solid(20, y, z, 2);
        }
    }
    f.rig.load(&wall);
    f.core = f.rig.core();
    f.core.sync_meshes(&f.rig.gpu, &f.rig.r, &wall.cells).unwrap();
    f.floor = wall;
    f
}

#[test]
fn the_filtered_default_and_march_differ_at_the_walls_shadow_edge() {
    let mut f = wall_field();
    // The wall occupies [20,21] x [8,16], six voxels above the floor.
    // Equal x and z shear put the corner's projected line z=x-4 through
    // floor texel centres. An edge between centres can miss every filter tap.
    set_sun(&mut f.rig, [0.5, 1., 0.5]);
    let edge = |height: f32| (20. - 0.5 * height, 16. - 0.5 * height);
    let (cx, cz) = edge(3.);
    f.view = two_views([cx, G, cz], 4.)[0].1;
    let map = CoreLook::four_samples();
    f.publish(map, 1.);
    f.settle(map, 4);
    let filtered = f.rig.shot(&mut f.core, &f.view, map);
    let marched = f.rig.shot(&mut f.core, &f.view, CoreLook { sun: SunPath::March, ..map });
    assert!(filtered.surface == marched.surface, "both arms must see the same floor");
    let lit = floor_at(&f.view, &marched, cx, cz + 0.6, "outside the shadow");
    let dark = floor_at(&f.view, &marched, cx, cz - 0.6, "inside the shadow");
    assert!(lum(&marched, lit) > lum(&marched, dark), "fixture must straddle the shadow");
    assert!(lum(&filtered, lit) > lum(&filtered, dark), "default must cast the wall's shadow");
    let different = (8..=40).any(|i| {
        let (x, z) = edge(i as f32 / 8.);
        let p = floor_at(&f.view, &filtered, x, z, "edge");
        lum(&filtered, p) != lum(&marched, p)
    });
    assert!(different, "the two suns must differ on the projected edge of the wall");
}

fn late_failure(label: &'static str) {
    let mut f = wall_field();
    f.view = two_views([19., G, 12.], 10.)[0].1;
    let map = CoreLook::four_samples();
    set_sun(&mut f.rig, [-0.5, 1., 0.]);
    f.publish(map, 1.);
    f.settle(map, 4);
    assert!(matches!(f.core.ready_look(map).sun, SunPath::Cached { filtered: true, include_ground: false }));

    // Retain this completed projection. A new sun needs a second depth image;
    // adding one stand also needs a nonempty caster list to paint dirty pages.
    set_sun(&mut f.rig, [0.5, 1., 0.]);
    f.feed.upsert(&[instance(0, f.shape, (17, 6, 9))]);
    f.publish(map, 1.);
    let mut control = f.rig.core();
    control.sync_meshes(&f.rig.gpu, &f.rig.r, &f.floor.cells).unwrap();
    control.set_life_draw(f.core.life.life_draw.clone());
    let march = CoreLook { sun: SunPath::March, ..map };
    let reference = f.rig.shot(&mut control, &f.view, march);
    let lit = f.rig.shot(&mut control, &f.view, CoreLook {
        sun: SunPath::Raster { terrain_ray: false, draw_only: true, coarse: false, small: false }, ..map
    });
    // The ray from (19,2,12) enters the wall at (20,4,12), well below its top.
    let receiver = floor_at(&f.view, &reference, 19., 12., "wall shadow");
    assert!(lum(&reference, receiver) < lum(&lit, receiver), "traced control must cast a wall shadow");

    let calls = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&calls);
    f.rig.gpu.set_fail_hook(Some(Arc::new(move |_, name, _| {
        if name != label { return false; }
        count.fetch_add(1, Ordering::Relaxed);
        true
    })));
    for frame in 1..=3 {
        let actual = f.rig.shot(&mut f.core, &f.view, map);
        let different = actual.rgba.chunks_exact(4).zip(reference.rgba.chunks_exact(4))
            .filter(|(a, b)| a != b).count();
        assert_eq!(different, 0, "{label} frame {frame}: floor luminance {} vs marched {}",
            lum(&actual, receiver), lum(&reference, receiver));
        assert!(actual.surface == reference.surface, "{label}: changed visibility or pick");
        assert!(!f.core.shadow_work_pending(), "{label}: paused fallback still owes map frames");
    }
    assert_eq!(calls.load(Ordering::Relaxed), 1, "{label}: no allocation retry on subsequent frames");
    f.rig.no_errors();
}

#[test]
fn second_projection_failure_keeps_wall_shadow() {
    late_failure("retained plant depths");
}

#[test]
fn dirty_page_failure_keeps_wall_shadow() {
    late_failure("dirty shadow pages");
}

#[test]
fn switching_away_with_tiles_pending_then_returning_after_a_removal() {
    let mut f = Field::new(false, &[[0; 3]]);
    let map = CoreLook { shadow_index_pages_per_frame: 1, shadow_tiles_per_frame: 1,
        shadow_tile_texels: 512, ..CoreLook::four_samples() };
    let traced = CoreLook { sun: SunPath::HardwarePlantMarch, ..map };
    set_sun(&mut f.rig, [0., 1., 0.]);
    f.feed.upsert(&[instance(0, f.shape, (10, 6, 10)), instance(1, f.shape, (24, 8, 12))]);
    f.publish(map, 1.);
    f.settle(map, 32);
    f.depths(true).expect(10.5, 10.5, 7.);
    set_sun(&mut f.rig, [0.5, 1., 0.]);
    f.frame(map);
    assert!(f.core.shadow_work_pending(), "two source pages and only one page per frame");
    f.publish(traced, 1.);
    f.frame(traced);
    assert!(!f.core.shadow_work_pending(), "the traced view owes no map tiles");
    f.feed.remove(&[0]);
    f.publish(traced, 1.);
    f.publish(map, 1.);
    f.settle(map, 32);
    let depth = f.depths(true);
    // Both the old overhead sample and the removed stand's projected footprint
    // must be empty. The other top casts 9 * 0.5 voxels back along x.
    depth.expect(10.5, 10.5, 0.);
    depth.expect(7., 10.5, 0.);
    depth.expect(20., 12.5, 9.);
    f.rig.no_errors();
}

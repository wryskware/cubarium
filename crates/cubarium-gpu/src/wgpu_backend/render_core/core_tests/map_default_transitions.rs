//! Late allocation failures on a device without ray queries. Compare to a
//! marched frame and check a geometrically shadowed floor pixel in that frame.
use super::*;
use std::sync::{Arc, atomic::{AtomicUsize, Ordering}};

fn late_failure(label: &'static str) {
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
    f.view = two_views([19., G, 12.], 10.)[0].1;
    let map = CoreLook::app();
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
    control.sync_meshes(&f.rig.gpu, &f.rig.r, &wall.cells).unwrap();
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

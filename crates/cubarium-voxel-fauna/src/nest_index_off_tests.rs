//! NEST-INDEX: the nest-site brake is off at a radius of 0 (or one that is no positive
//! number), inside a window or out, however crowded the nest; a positive radius on the same
//! nest is crowded, so the brake is reachable. A child of `step`, for `nest_crowded_at`.

use super::nest_crowded_at;
use crate::{Fauna, FaunaConfig, Founder, Pose, StartingStores};

#[allow(dead_code)]
#[path = "predation_fixture.rs"]
mod fixture;

#[test]
fn radius_off_is_never_crowded() {
    let w = fixture::clock_off(1);
    let v = w.view();
    let f0 = Founder::Browser;
    let mut fauna = Fauna::new(FaunaConfig::default());
    let me = fixture::introduce(&mut fauna, &w, f0, StartingStores { body: 1.0, reserve: 0.5 });
    let tpl = fixture::animal(&fauna, me);
    for id in 1..=6 {
        let mut a = tpl;
        a.id = me + id;
        a.pose = Pose { x: tpl.pose.x, z: tpl.pose.z, heading_rad: 0.0, y_m: 0.0 };
        fauna.animals.push(a);
    }
    let (px, pz) = (tpl.pose.x, tpl.pose.z);
    let mut rule = fauna.config.founders[f0.index()].core.reproduction;
    rule.nest_crowd_max = 0;
    for windowed in [false, true] {
        if windowed {
            fauna.nest.open();
        }
        for r in [0.0, -0.0, -1.0, f64::NAN, f64::NEG_INFINITY] {
            rule.nest_radius_m = r;
            assert!(!nest_crowded_at(&fauna, me, f0, px, pz, &v, &rule), "radius {r} (window {windowed}) is off");
        }
        rule.nest_radius_m = 0.5;
        assert!(nest_crowded_at(&fauna, me, f0, px, pz, &v, &rule), "a positive radius on the same nest is crowded (window {windowed})");
        // Six others stand there: at most six allowed is not crowded, five is.
        rule.nest_crowd_max = 6;
        assert!(!nest_crowded_at(&fauna, me, f0, px, pz, &v, &rule));
        rule.nest_crowd_max = 5;
        assert!(nest_crowded_at(&fauna, me, f0, px, pz, &v, &rule));
        rule.nest_crowd_max = 0;
        fauna.nest.close();
    }
}

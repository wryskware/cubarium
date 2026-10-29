//! **STILL-REST, independent (emergence)**: written from the package's requirement, not from
//! the implementer's tests. An adult flyer emerging from a larva starts in a pose where a flyer
//! may be put ([`crate::flight::placement`]), and moves only as far as needed: no further
//! than its radius plus a voxel, and no further than a clear pose found by hand (within a
//! half-voxel search grid).
//!
//! The scene: one vaulttree with a ready larva, a one-column rock step east of its stem rising
//! past its crown's lowest foliage, so the pose over the stem there puts the flyer's disc into
//! the step by `r - V/2`.

use super::*;

#[test]
fn an_adult_emerging_beside_a_rock_step_moves_clear_only_as_far_as_it_must() {
    let mut world = world(48, 64, 16);
    let mut flora = Flora::new(flora_config());
    let (site, id) = vaulttree(&mut flora, &world, 40, 8);
    let low = {
        let fv = flora.view();
        let s = fv.stands.iter().find(|s| s.id == id).expect("the stand");
        crate::larva::crown_band(&fv, s).expect("a crown").0
    };
    let top_row = (low / V).ceil() as u32 + 1;
    for z in 0..16 {
        for y in 3..=top_row {
            world.apply(WorldCommand::SetMaterial { x: 41, y, z, material: Material::Rock });
        }
    }
    let mut cfg = with_larva(|t| {
        t.death_per_s = 0.0;
        t.crowd_death_per_s = 0.0;
    });
    cfg.founders[BW.index()].active = crate::Activity::Always;
    let mut fauna = Fauna::new(cfg);
    let (body, target) = emerge(&fauna);
    let inc = incubation(&fauna);
    put(&mut fauna, LarvaHost::Stand(id), site, None, (1.0, target, inc + 1.0));
    let born = field_step(&mut fauna, &world, &mut flora);
    assert_eq!(born.len(), 1, "fixture: one adult emerges");
    let a = born[0];

    let phys = *fauna.config().founder(BW);
    let flight = phys.flight.expect("the bellwing flies");
    let r = 0.5 * flight.span_m;
    let view = world.view();
    let over = Pose { x: (f64::from(site.x) + 0.5) * V, z: (f64::from(site.z) + 0.5) * V, heading_rad: 0.0, y_m: low };
    assert!(r > 0.5 * V, "fixture: the disc over the stem reaches the next column");
    assert!(crate::flight::placement(&view, &phys, &flight, body, &over).is_none(), "fixture: over the stem a flyer does not fit");
    // By hand: the step's west face is at x = 41 V; a disc of radius r clears it with its
    // centre west of 41 V - r. Two centimetres past that, level, is clear.
    let by_hand = Pose { x: 41.0 * V - r - 0.02, ..over };
    assert!(crate::flight::placement(&view, &phys, &flight, body, &by_hand).is_some(), "fixture: the hand-found pose is clear");
    let need = over.x - by_hand.x;

    assert!(crate::flight::placement(&view, &phys, &flight, a.body, &a.pose).is_some(), "it emerged where a flyer may not be put: {:?}", a.pose);
    let moved = ((a.pose.x - over.x).powi(2) + (a.pose.z - over.z).powi(2) + (a.pose.y_m - over.y_m).powi(2)).sqrt();
    assert!(moved <= r + V + 1e-9, "it was moved {moved:.3} m, past its radius and a voxel ({:.3} m)", r + V);
    assert!(moved <= need + 0.5 * V + 1e-9, "it was moved {moved:.3} m where {need:.3} m clears it (half a voxel's grid slack)");
}

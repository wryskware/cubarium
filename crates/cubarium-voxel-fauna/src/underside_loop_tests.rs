//! **BW-STARVE-FIX: the takeoff loop under a crown underside.** From the terrarium-wide
//! library save at m723, 15–21 of 249 bellwings a minute flipped between perched and
//! flying 80–220 times, x and z fixed, until some starved: hanging from a crown's
//! underside on held orders forward and up, each tick paid a takeoff and rose straight
//! back onto the same underside; and the hover-sip teacher, blocked under the crown,
//! climbed into it again after every drop (its `Air.overhead` reads solids, not foliage).
//!
//! The fixture is the umbrellafrond of the perch test (a full-grown frond at column 8,
//! its lowest foliage slab over column 10), plus a rock pocket under the slab: rock east
//! of column 10, and north and south of rows 3..=5 over columns 9..=10, so a body of the
//! bellwing's 0.375 m span at `(10, 4)` facing east is boxed in except to the west.

use super::*;

/// A full-grown umbrellafrond at `(8, 4)` on a 20 × 24 × 8 plain; with `pocket`, rock walls
/// east of column 10 and at rows 2 and 6 over columns 9..=10, as tall as the world.
/// Returns the world, the flora and the height of the slab's underside over column 10.
fn frond(pocket: bool) -> (World, Flora, f64) {
    let mut world = plain(20, 24, 8);
    if pocket {
        rock(&mut world, 11..=11, 3..=23);
        for (x, z) in [(9i64, 2u32), (10, 2), (9, 6), (10, 6)] {
            for y in 3..=23u32 {
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Rock });
            }
        }
    }
    let mut flora = Flora::new(FloraConfig::default());
    let site = full_stand(&mut flora, &world, Plant::Umbrellafrond, 8, 4);
    let lowest = foliage_layers(&flora, site)[0];
    let view = world.view();
    let stand = *flora.view().stand_at(site).expect("the frond");
    assert!(
        crate::layer_columns(&view, &stand, &lowest).contains(&(10, 4)),
        "fixture: the lowest slab covers column 10"
    );
    (world, flora, lowest.cell as f64 * V)
}

fn takeoffs(fauna: &Fauna) -> u64 {
    fauna.view().ledger.takeoffs
}

/// **A takeoff its tick's motion cannot carry off the perch is not taken.** In the pocket,
/// a bellwing facing the east wall rises into the frond's slab and hangs; held at forward
/// 0.7 and full lift (the hover-sip climb's orders) for 20 ticks it pays no takeoff and
/// stays hanging where it was (before the fix: a paid takeoff every tick, risen straight
/// back onto the same underside). On the ground against the same wall, forward 0.7 and
/// down likewise. Each still leaves when its orders can carry it off: forward and down
/// from the underside, up from the ground; and in the open, under the slab with nothing
/// ahead, forward and up from the underside is a takeoff as before (it moves on under
/// the slab).
#[test]
fn a_takeoff_that_would_set_it_back_where_it_was_is_not_taken_or_paid() {
    for (pocket, start_y, settle_lift, held_lift, leave, kind) in [
        (true, SURFACE + 0.3, 1.0, 1.0, (1.0, -1.0), PerchKind::Underside),
        (true, SURFACE + 0.05, -1.0, -1.0, (0.0, 1.0), PerchKind::Face),
    ] {
        let (world, mut flora, underside) = frond(pocket);
        let mut fauna = Fauna::new(FaunaConfig::default());
        let r = bellwing_flight(&fauna).span_m / 2.0;
        let (_, z) = centre(10, 4);
        let id = aloft(&mut fauna, &world, 11.0 * V - r - 0.005, z, start_y, EAST, StartingStores::FULL);
        fly(&mut fauna, id, 0.0, 0.0, settle_lift);
        let n = settle(&mut fauna, &world, &mut flora, id);
        assert_eq!(perch_kind(&fauna, id), Some(kind), "perched in {n} ticks");
        let perched = animal(&fauna, id);
        if kind == PerchKind::Underside {
            assert!(perched.pose.y_m < underside, "under the slab at {underside}: {}", perched.pose.y_m);
        }

        fly(&mut fauna, id, 0.7, 0.0, held_lift);
        let before = takeoffs(&fauna);
        steps(&mut fauna, &world, &mut flora, 20);
        let paid = takeoffs(&fauna) - before;
        let a = animal(&fauna, id);
        assert_eq!(paid, 0, "{kind:?}: pressed against the wall it paid {paid} takeoffs in 20 ticks");
        assert_eq!(a.mobility.perch, perched.mobility.perch, "{kind:?}: still on its perch");
        assert!((a.pose.y_m - perched.pose.y_m).abs() < 1e-12, "{kind:?}: where it was");

        // Orders that carry it off still do.
        fly(&mut fauna, id, leave.0, 0.0, leave.1);
        steps(&mut fauna, &world, &mut flora, 1);
        assert_eq!(takeoffs(&fauna) - before, 1, "{kind:?}: one paid takeoff to leave");
        assert_eq!(mode(&fauna, id), MobilityMode::Fly, "{kind:?}: it left its perch");
    }

    // In the open under the slab, forward and up from the underside moves it on: taken.
    let (world, mut flora, _) = frond(false);
    let mut fauna = Fauna::new(FaunaConfig::default());
    let (x, z) = centre(10, 4);
    let id = aloft(&mut fauna, &world, x, z, SURFACE + 0.3, EAST, StartingStores::FULL);
    fly(&mut fauna, id, 0.0, 0.0, 1.0);
    settle(&mut fauna, &world, &mut flora, id);
    assert_eq!(perch_kind(&fauna, id), Some(PerchKind::Underside));
    let x0 = animal(&fauna, id).pose.x;
    fly(&mut fauna, id, 0.7, 0.0, 1.0);
    let before = takeoffs(&fauna);
    steps(&mut fauna, &world, &mut flora, 1);
    assert_eq!(takeoffs(&fauna) - before, 1, "nothing ahead: the takeoff is taken");
    assert!(animal(&fauna, id).pose.x > x0, "and it moved on");
}

/// **The hover-sip teacher, blocked under a crown, does not climb back into it.** A
/// hungry bellwing (nothing in its fan) faces east in a rock pocket under the frond's
/// slab; the pocket is open only to the west. Blocked, with room to rise and the solid
/// overhead clear, the teacher climbs; it hangs from the slab. Before the fix it dropped,
/// was blocked again and climbed again, a paid takeoff every 15 ticks, facing the
/// rock for good. Now the underside it hung from blocks the climb: within 15 s it turns
/// out of the pocket.
#[test]
fn the_hover_sip_teacher_blocked_under_a_crown_turns_out_and_does_not_loop() {
    let (world, mut flora, _) = frond(true);
    let mut fauna = Fauna::new(FaunaConfig::default());
    let r = bellwing_flight(&fauna).span_m / 2.0;
    let (_, z) = centre(10, 4);
    let id = aloft(&mut fauna, &world, 11.0 * V - r - 0.005, z, SURFACE + 0.3, EAST, StartingStores::FULL);
    let teachers = fauna.config().teachers;
    assert!(fauna.set_controller(id, crate::controller::heuristic(BW, teachers)));
    let before = takeoffs(&fauna);
    let mut hung = false;
    let mut n = 0;
    while n < 300 {
        fauna.step(&world, &mut flora);
        n += 1;
        hung |= perch_kind(&fauna, id) == Some(PerchKind::Underside);
        if animal(&fauna, id).pose.x < 9.0 * V {
            break;
        }
    }
    let paid = takeoffs(&fauna) - before;
    let a = animal(&fauna, id);
    assert!(a.eating, "the bellwing is hungry, so it searches");
    assert!(hung, "fixture: blocked under the slab, the teacher climbed onto its underside");
    assert!(
        a.pose.x < 9.0 * V,
        "it left the pocket in 300 ticks: it is at {:?}, {:?}, {paid} takeoffs paid",
        a.pose,
        a.mobility.mode
    );
}

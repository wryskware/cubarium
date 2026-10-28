//! **SEED1-STUCK regression** (a child of `defend_tests`, on its fixtures). Seed 1 of the wide
//! terrarium founded a loftstrider 2.6 m from the Veilhounds' den with a bank across the way
//! away from them: LS-CALM's move off walked it into the bank, forward 1, turn 0, every
//! sample of its life, and the motor (rightly) refused every step.
//!
//! The law: a loftstrider moving off a hound it keeps off does not hold a walk its motor
//! refuses. Here the way straight away is a rock wall it is pressed against, head on (no wall
//! slide either way), and the ground along the wall is open: over a few seconds of its own
//! samples and the real motor it gets clear of the spot, and never closer to the hound.

use super::*;

fn pos(f: &Fauna, id: u64) -> (f64, f64) {
    let a = animal(f, id);
    (a.pose.x, a.pose.z)
}

/// Body `me` reads hound `vh` resting in its record now (seen, not hunting: kept off).
fn sees_resting(f: &mut Fauna, me: u64, vh: u64) {
    sees(f, me, &[(vh, class::THREAT, false)]);
    f.side_mut(|s| {
        let p = s.percepts.get_mut(&me).expect("a record");
        p.tracks.iter_mut().find(|t| t.known && t.id == vh).expect("a track of it").posture = posture::REST;
    });
}

/// `samples` controller samples of body `me`'s defence layer, each followed by its interval
/// of held motion through the motor ([`crate::body::resolve_motion`]); the held intents.
fn live(f: &mut Fauna, w: &World, me: u64, vh: u64, samples: u32) -> Vec<Option<&'static str>> {
    let cadence = LS.manifest().cadence_ticks().max(1);
    let view = w.view();
    let mut held_log = Vec::new();
    for _ in 0..samples {
        sees_resting(f, me, vh);
        let act = decide(f, w, me).unwrap_or(crate::Actions { forward: 0.0, turn: 0.0, feed: 0.0 });
        held_log.push(held(f, me));
        let a = animal(f, me);
        let phys = *f.config.founder(LS);
        let geometry = phys.body_at(a.body);
        let manifest = f.config.body_manifest(LS, a.body);
        let (mut pose, mut standing_y) = (a.pose, a.site.y);
        for _ in 0..cadence {
            crate::body::resolve_motion(
                &view,
                &mut pose,
                &mut standing_y,
                &manifest,
                &geometry,
                phys.wade_depth_m(&geometry),
                phys.step_limits(VOXEL_M),
                f.config.life.wall_friction,
                act,
            );
        }
        {
            let mut m = animal_mut(f, me);
            m.pose = pose;
            m.site.x = (pose.x / VOXEL_M).floor() as u32;
            m.site.z = (pose.z / VOXEL_M).floor() as u32;
            m.site.y = standing_y;
        }
        f.tick += cadence;
    }
    held_log
}

#[test]
fn a_loftstrider_moving_off_a_hound_into_a_wall_it_cannot_pass_gets_clear_and_never_closer() {
    let (mut w, mut f) = world(301);
    let wall_col = (24.0 / VOXEL_M) as i64;
    // Rock eight voxels over the plain (out of any lineage's step), every row: the way east is
    // shut head on, the way along the wall (north, south) is open.
    wall(&mut w, (wall_col, wall_col + 1), (0, D - 1), 8);
    let x0 = wall_col as f64 * VOXEL_M;
    // A grown loftstrider facing east, its disc just short of the wall's face.
    let adult = strider(&mut f, &w, false, 20.0, MID_Z, EAST);
    let r = radius(&f, adult);
    let start = (x0 - r - 0.01, MID_Z);
    place(&mut f, adult, start.0, start.1, EAST);
    // A resting hound due west, inside keep_m: the way away is due east, into the wall.
    let dd = d(&f);
    let vh = hound(&mut f, &w, start.0 - 0.5 * dd.keep_m, MID_Z, WEST);
    let hound_at = pos(&f, vh);
    let d0 = dist(start, hound_at);
    assert!(d0 < dd.keep_m, "the case: within keep_m ({d0:.2} m)");
    // The premise: its motor refuses the step straight away.
    {
        let a = animal(&f, adult);
        let phys = f.config.founder(LS);
        let g = phys.body_at(a.body);
        let (ok, clear) = crate::body::motor_probe(&w.view(), a.pose.x, a.pose.z, (1.0, 0.0), a.site.y, 0.25 * r, &g, phys.wade_depth_m(&g), phys.step_limits(VOXEL_M));
        assert!(!ok && clear, "the premise: clear where it stands, the wall refuses the way east");
    }
    // Twelve seconds of its own samples (the hold, a turn, a walk).
    let period_s = LS.manifest().cadence_ticks().max(1) as f64 * cubarium_voxel::DT;
    let samples = (12.0 / period_s).ceil() as u32;
    let held = live(&mut f, &w, adult, vh, samples);
    assert_eq!(held.first().copied().flatten(), Some("move_off"), "the case: it holds move off at first: {held:?}");
    let end = pos(&f, adult);
    let moved = dist(start, end);
    assert!(moved >= r, "it got clear of the wall's spot: moved {moved:.3} m (footprint radius {r:.3}); held {held:?}");
    assert!(dist(end, hound_at) >= d0 - 1e-6, "never closer to the hound: {:.3} m from {d0:.3} m", dist(end, hound_at));
}

//! **STILL-REST-2, independent (lying up)**: written from the package's requirement, not from
//! the implementer's tests. A Veilhound lying up wounded under its pack's lie-up rule is still
//! by choice ("lying up") until it gets up; a hunt in hand gets it up as surely as healing or
//! hunger do. The excuse belongs to the pack's rule: the same starving, resting hound steered
//! by anything but its pack tactic is not excused by it.

use super::*;

/// **Taking a hunt ends the excuse.** Lying up and excused; then the hound has a target (a
/// hunt in hand): it is up, and a starving pack-held hound that is up has no excuse.
#[test]
fn a_hound_lying_up_that_takes_a_hunt_loses_the_excuse() {
    let w = arena(11);
    let mut flora = Flora::new(FloraConfig::default());
    let t = tac(&Fauna::new(config()));
    let (mut f, h) = hound(&w, 0.5 * (t.lie_up_wound + 1.0));
    run(&mut f, &w, &mut flora);
    assert!(f.lying_up(h), "fixture: lying up wounded");
    assert_eq!(reason(&f, h), Some("lying up"), "fixture: excused while lying up");
    f.side_mut(|s| {
        s.hounds.entry(h).or_default().target = Some(u64::MAX);
    });
    assert!(!f.lying_up(h), "with a hunt in hand it is not lying up");
    assert_eq!(reason(&f, h), None, "a starving hound with a hunt in hand, held still, has no excuse");
}

/// **The excuse is the pack rule's, not any rester's.** The hound lying up (by the readout),
/// starving and resting: on its pack tactic's steer it is "lying up"; on its own heuristic's,
/// or with no steer read yet, it is not.
#[test]
fn the_lying_up_excuse_needs_the_pack_tactic_steering_it() {
    let w = arena(12);
    let mut flora = Flora::new(FloraConfig::default());
    let t = tac(&Fauna::new(config()));
    let (mut f, h) = hound(&w, 0.5 * (t.lie_up_wound + 1.0));
    run(&mut f, &w, &mut flora);
    let a = animal(&f, h);
    assert!(a.emergency && crate::test_social::hound(&a), "fixture: a starving pack member");
    assert!(f.lying_up(h), "fixture: lying up wounded");
    assert_eq!(crate::still_reason_of(f.config(), &a, Some(Steer::Pack), false, true), Some("lying up"));
    assert_eq!(crate::still_reason_of(f.config(), &a, Some(Steer::Heuristic), false, true), None, "on its own heuristic the pack's lie-up does not excuse it");
    assert_eq!(crate::still_reason_of(f.config(), &a, None, false, true), None, "unread, it is not excused");
    assert_eq!(crate::still_reason_of(f.config(), &a, Some(Steer::Pack), false, false), None, "not lying up, a starving pack-held hound has no excuse");
}

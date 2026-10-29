//! **STILL-REST-4, independent checks on a larva flight's crown hosts** (the test-author pass,
//! from the brief's requirement 5): the nest search passes over a shunned crown host for the
//! next fitting one, or none, and still lays on a shunned host the body is already at.
//!
//! A child of `larva_tests`, sharing its fixtures. The search is read through
//! [`crate::step::larva_goal_aimed`] with explicit shun keys ([`crate::step::nest_stand_key`]),
//! the same list the nest reflex hands it; no flight is flown.

use super::*;

/// The bellwing table with vaulttrees always drawn first and a nest search of 6 m, both set
/// here so neither shipped value decides a case.
fn tree_first() -> FaunaConfig {
    let mut c = with_larva(|t| t.vaulttree_share = 1.0);
    c.founders[BW.index()].flight.as_mut().expect("a flyer").nest_search_m = 6.0;
    c
}

fn bellwing_at(fauna: &mut Fauna, world: &World, x: f64, z: f64, y_m: f64) -> usize {
    assert!(
        fauna.apply(world, Command::IntroduceAloft { pose: Pose { x, z, heading_rad: EAST, y_m }, founder: BW, stores: StartingStores::FULL }),
        "fixture: a bellwing aloft at ({x}, {y_m}, {z})"
    );
    fauna.animals().len() - 1
}

fn goal(fauna: &mut Fauna, i: usize, world: &World, flora: &Flora, shunned: &[u64]) -> Option<(crate::step::LarvaGoal, Option<u64>)> {
    crate::step::larva_goal_aimed(fauna, i, &world.view(), flora, shunned)
}

fn aimed_at_site(g: &crate::step::LarvaGoal, s: Site) -> bool {
    match g {
        crate::step::LarvaGoal::Fly(p) => (p.x - (f64::from(s.x) + 0.5) * V).abs() < 1e-9 && (p.z - (f64::from(s.z) + 0.5) * V).abs() < 1e-9,
        crate::step::LarvaGoal::Here(_) => false,
    }
}

/// **A shunned crown host is passed over for the next, or none** (requirement 5). Two crowned
/// vaulttrees in the bellwing's nest search, the nearer 3 m off, the other 4 m; no vine. With
/// nothing shunned it flies for the nearer, its goal keyed to that tree. With the nearer
/// shunned it flies for the other, keyed to it; with both shunned it has no goal.
///
/// Catches: a shun list the stand search ignores, a shun that skips every host, and a goal
/// keyed to some other host than the one it flies at (the give-up would shun the wrong tree).
#[test]
fn a_shunned_crown_host_is_passed_over_for_the_next_or_none() {
    let world = world(40, 64, 16);
    let mut flora = Flora::new(flora_config());
    let near = vaulttree(&mut flora, &world, 22, 8);
    let far = vaulttree(&mut flora, &world, 26, 8);
    let mut fauna = Fauna::new(tree_first());
    let i = bellwing_at(&mut fauna, &world, 10.5 * V, 8.5 * V, 1.25);
    let (k_near, k_far) = (crate::step::nest_stand_key(near.1), crate::step::nest_stand_key(far.1));
    assert_ne!(k_near, k_far, "fixture: two keys");

    let (g, key) = goal(&mut fauna, i, &world, &flora, &[]).expect("a host in range");
    assert!(aimed_at_site(&g, near.0), "nothing shunned: the nearer tree: {g:?}");
    assert_eq!(key, Some(k_near), "the goal is keyed to the tree it flies at");

    let (g, key) = goal(&mut fauna, i, &world, &flora, &[k_near]).expect("the other host is still in range");
    assert!(aimed_at_site(&g, far.0), "the nearer shunned: the other tree: {g:?}");
    assert_eq!(key, Some(k_far), "keyed to the other tree");

    assert!(goal(&mut fauna, i, &world, &flora, &[k_near, k_far]).is_none(), "both shunned, no vine: no goal");
    // An unrelated key shuns nothing.
    let (g, _) = goal(&mut fauna, i, &world, &flora, &[crate::step::nest_stand_key(near.1 + far.1 + 1)]).expect("a host");
    assert!(aimed_at_site(&g, near.0), "an unrelated shun changes nothing: {g:?}");
}

/// **A shunned host the body is already at is still laid on** (requirement 5). A bellwing in
/// a crowned vaulttree's crown disc, at its band's foot: with that tree's key shunned, its goal is
/// still to lay here, on that tree, not on or toward the other tree in range.
///
/// Catches: the shun applied before the "already here" check, so a body at its host lays on,
/// or flies off to, another (or, with none, lays nothing).
#[test]
fn a_shunned_host_the_body_is_at_is_still_laid_on() {
    let world = world(40, 64, 16);
    let mut flora = Flora::new(flora_config());
    let here = vaulttree(&mut flora, &world, 22, 8);
    let other = vaulttree(&mut flora, &world, 26, 8);
    let (low, _) = crate::larva::crown_band(&flora.view(), flora.view().stand_at(here.0).expect("the tree")).expect("fixture: a crown");
    let mut fauna = Fauna::new(tree_first());
    let radius = flora.config().species(Plant::Vaulttree).crown_radius_m_at(flora.view().stand_at(here.0).expect("the tree").wood);
    assert!(radius > 0.5, "fixture: a crown wider than the offset: {radius}");
    // Half a metre off the trunk, at the crown's underside: in its disc and band.
    let i = bellwing_at(&mut fauna, &world, 22.5 * V, 8.5 * V + 0.5, low);
    for shunned in [vec![], vec![crate::step::nest_stand_key(here.1)], vec![crate::step::nest_stand_key(here.1), crate::step::nest_stand_key(other.1)]] {
        let (g, key) = goal(&mut fauna, i, &world, &flora, &shunned).expect("a host here");
        match g {
            crate::step::LarvaGoal::Here(at) => assert_eq!(at.key, LarvaHost::Stand(here.1), "it lays on the tree it is at, not the other (shunned {shunned:?})"),
            crate::step::LarvaGoal::Fly(p) => panic!("at its host it flies off to {p:?} (shunned {shunned:?})"),
        }
        assert_eq!(key, None, "laying here is no flight, so nothing to give up");
    }
}

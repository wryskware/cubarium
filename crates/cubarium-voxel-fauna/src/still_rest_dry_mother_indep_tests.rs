//! **STILL-REST, independent (a mother with no milk)**: written from the package's
//! requirement, not from the implementer's tests. A hungry dependent young beside a mother
//! whose reserve is **at or below** her nursing floor is not held beside her: it forages
//! within the leash as a sated young does (the follow leaves it to its own heuristic there)
//! and goes back to her past the leash. Beside a mother over her floor it is still held and
//! nursed.
//!
//! The mother's reserve is pinned before every tick, her stomach empty and the lineage's
//! upkeep off, so the floor case sits exactly on the line when the follow reads it. Every number is this module's scene setting or read
//! from the config.

use super::*;

/// The mother's reserve cap, from her own body and the config.
fn cap_of(f: &Fauna, id: u64) -> f64 {
    let a = animal(f, id);
    crate::body::effective_config(&f.config, &a).reserve_of(a.body)
}

/// A hungry young (reserve 0.1 of its cap) `gap_m` west of its held mother, facing her, the
/// milk slow so a nursed young stays hungry; before every tick her reserve is set to
/// `fraction` of her cap. Stepped `ticks`, the ticks the follow steered it, in all and while
/// in contact with her, the ticks it was held still beside her under that steer, the milk
/// received and the ground distance at the end.
struct Seen {
    steered: u32,
    steered_in_contact: u32,
    held: u32,
    milk: f64,
    end_m: f64,
}

fn pinned_scene(fraction: impl Fn(f64) -> f64, gap_m: f64, ticks: u32) -> Seen {
    let w = world(false);
    let mut flora = Flora::new(FloraConfig::default());
    let mut c = config(|n| n.nurse_rate_per_s = 1e-4);
    // No upkeep, so the reserve pinned before the tick is the one the young's follow reads
    // (maintenance runs before the controllers).
    c.founders[SP.index()].core.maintenance_per_s = 0.0;
    let mut f = Fauna::new(c);
    f.set_births_enabled(false);
    let m = introduce(&mut f, &w, SP, StartingStores { body: 1.0, reserve: 0.9 });
    place(&mut f, m, 6.0, LANE_Z, EAST);
    drive(&mut f, m, 0.0, false);
    let y = young(&mut f, &w, 6.0 - gap_m, LANE_Z, EAST, Some(m), 0.1);
    let floor = f.config.founder(SP).nursing.nurse_reserve_floor;
    let before = received(&f);
    let (mut steered, mut steered_in_contact, mut held) = (0, 0, 0);
    for _ in 0..ticks {
        let r = fraction(floor) * cap_of(&f, m);
        {
            let mut b = animal_mut(&mut f, m);
            b.reserve = r;
            // Nothing to digest into her reserve within the tick.
            b.stomach = crate::Stomach::default();
        }
        f.step_with(&w, &mut flora, 1);
        let a = animal(&f, y);
        if f.steer_of(y) == Some(Steer::Nurse) {
            let contact = apart(&f, &w, y, m) <= RADIUS;
            steered += 1;
            steered_in_contact += u32::from(contact);
            held += u32::from(contact && a.founder_state.held.forward == 0.0);
        }
    }
    Seen { steered, steered_in_contact, held, milk: received(&f) - before, end_m: ground_apart(&f, &w, y, m) }
}

/// **At her floor exactly she has no milk to give: the young in contact is never steered
/// while beside her, and never held there** (it wanders off, and only past the leash is it
/// steered back). Over her floor (halfway to her cap) the same young is held and nursed.
/// Rejects a "gives" test that counts the floor itself as milk, and one that ignores her
/// reserve.
#[test]
fn a_hungry_young_is_held_beside_a_mother_over_her_floor_and_not_one_at_it() {
    let over = pinned_scene(|floor| floor + 0.5 * (1.0 - floor), 0.3, 200);
    assert!(over.milk > 0.0, "over her floor she nurses it");
    assert!(over.held > 0, "and it is held still beside her ({} ticks steered)", over.steered);

    let at = pinned_scene(|floor| floor, 0.3, 200);
    assert_eq!(at.milk, 0.0, "fixture: at her floor she passes nothing");
    assert_eq!(at.held, 0, "at her floor it was held {} ticks beside her", at.held);
    assert_eq!(at.steered_in_contact, 0, "at her floor the follow steered it {} ticks in contact with her", at.steered_in_contact);
}

/// **Past the leash a hungry young of a dry mother still goes back to her.** It is treated as
/// a sated young, not as an orphan: the follow steers it home and it ends nearer her. Rejects
/// a dry mother dropping her young from the follow altogether.
#[test]
fn a_hungry_young_of_a_dry_mother_past_the_leash_goes_back_to_her() {
    let gap = 2.0 * LEASH;
    let dry = pinned_scene(|floor| 0.5 * floor, gap, 100);
    assert_eq!(dry.milk, 0.0, "fixture: she has none to give");
    assert!(dry.steered > 0, "past the leash the follow never steered it back");
    assert!(dry.end_m < gap, "and it is no nearer her ({:.2} m of {gap:.2} m)", dry.end_m);
}

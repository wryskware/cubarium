//! **BONDS-BATCH3 B: the patrol does not pick places on foreign ground** (Wrysk 2026-12-05:
//! "1, keep off unless in real need like wolves do"). The implementer's focused case.
//!
//! The rule: while a searching hound minds borders (its reserve, less what it holds back, at or
//! above `border_cross_reserve` of its cap, and its den's ground not foreign to it), its patrol
//! (`crate::hunt::choose_patch`) chooses no place that reads foreign to it
//! (`crate::pack::foreign_at`); with every candidate foreign it goes home and waits at its den.
//! Under the line it chooses as before.
//!
//! Knobs set here: the patrol on, a 2 s wait at a patch, a 10 s give-up, the search line 0.7,
//! the border line 0.3, 2 m mark cells. No tuned default is asserted. A child of
//! `tactics_tests` (the 32 m ring arena, the den at x ≈ 1.1 m on the middle row).

use super::*;

const SEARCH_LINE: f64 = 0.7;
const BORDER_LINE: f64 = 0.3;
/// A marker id no body holds a slot for: a stranger to every hound here.
const STRANGER: u64 = 999_999;
const CELL_M: f64 = 2.0;
/// The marked band, east of the den's 2 m cell: x in [2, 16) m, every row.
const BAND: (f64, f64) = (2.0, 16.0);

/// What a watch saw of the hound's patrol.
#[derive(Debug, Default)]
struct Watch {
    /// The patches it chose (each new patch it set out for), with whether each read foreign.
    chosen: Vec<((f64, f64), bool)>,
    /// How many times it stepped from free ground onto foreign ground.
    entries: u32,
}

/// One hound of a pack of one at its den facing east, its temperament neutral, a stranger's
/// fresh marks over the band east of its den; watched `secs` of whole ticks with its stomach
/// held empty, its hunger latch on and its reserve held at `share` of its cap (under the search
/// line: it searches). `line` is the border line.
fn watch(share: f64, line: f64, secs: f64) -> Watch {
    let w = arena(41);
    let mut flora = Flora::new(FloraConfig::default());
    let mut f = Fauna::new(config());
    {
        let c = f.config_mut();
        c.hunt.patrol = true;
        c.hunt.patch_wait_s = 2.0;
        c.hunt.patrol_give_up_s = 10.0;
        let phys = &mut c.founders[CH.index()];
        phys.social.as_mut().expect("a social table").mark_cell_m = CELL_M;
        let pk = phys.pack.as_mut().expect("the Veilhound's pack table");
        pk.tactics.search_reserve = SEARCH_LINE;
        pk.tactics.border_cross_reserve = line;
    }
    let h = pack(&mut f, &w, 1)[0];
    let den = crate::pack::centre(f.den_of(h).expect("a den"), VOXEL_M);
    assert!(den.0 < BAND.0, "fixture: the den west of the band ({den:?})");
    place(&mut f, h, den.0, den.1, EAST);
    animal_mut(&mut f, h).temperament = crate::Temperament::NEUTRAL;
    let mut x = BAND.0 + 0.5 * CELL_M;
    while x < BAND.1 {
        let mut z = 0.5 * CELL_M;
        while z < f64::from(D) * VOXEL_M {
            crate::test_social::mark(&mut f, &w.view(), Site { x: (x / VOXEL_M) as u32, y: SURFACE_Y, z: (z / VOXEL_M) as u32 }, STRANGER);
            z += CELL_M;
        }
        x += CELL_M;
    }
    let hold = |f: &mut Fauna| {
        let cap = crate::body::effective_config(&f.config, &animal(f, h)).reserve_of(animal(f, h).body);
        let mut a = animal_mut(f, h);
        a.reserve = share * cap;
        a.eating = true;
        a.emergency = false;
        a.stomach = crate::Stomach::default();
    };
    hold(&mut f);
    let start = animal(&f, h);
    assert!(!crate::pack::foreign_to(&f, &start, start.site, &w.view()), "fixture: it starts on free ground");
    assert!(crate::pack::foreign_at(&f, &start, (den.0 + 4.0, den.1), &w.view()), "fixture: the band reads foreign to it");
    let mut seen = Watch::default();
    let mut last = start.hunt.patch;
    let mut on = false;
    for _ in 0..ticks_s(secs) {
        f.step_with(&w, &mut flora, 1);
        hold(&mut f);
        let a = animal(&f, h);
        if a.hunt.mode == crate::hunt::HuntMode::Travel && a.hunt.patch != last {
            seen.chosen.push((a.hunt.patch, crate::pack::foreign_at(&f, &a, a.hunt.patch, &w.view())));
        }
        last = a.hunt.patch;
        let now_on = crate::pack::foreign_to(&f, &a, a.site, &w.view());
        if now_on && !on {
            seen.entries += 1;
        }
        on = now_on;
    }
    let a = animal(&f, h);
    assert!(crate::pack::foreign_at(&f, &a, (den.0 + 4.0, den.1), &w.view()), "fixture: the band still reads foreign at the end");
    seen
}

/// **Well stocked, it patrols the free side and does not walk at the border again and again**
/// (whole ticks, 90 s). Reserve 0.6 (under the 0.7 search line, at or over the 0.3 border line):
/// it chooses at least 3 patches, none of them foreign, at least one west of its den (the free
/// side round the ring), and it steps onto the marked band at most once.
#[test]
fn bonds_batch3_a_well_stocked_patrol_chooses_no_foreign_place() {
    let seen = watch(0.6, BORDER_LINE, 90.0);
    assert!(seen.chosen.len() >= 3, "it patrolled: at least 3 patches chosen ({seen:?})");
    assert!(seen.chosen.iter().all(|&(_, foreign)| !foreign), "no chosen patch reads foreign ({seen:?})");
    let ring = cubarium_voxel::WrapM::ring(RING, f64::INFINITY);
    let den_x = 4.5 * VOXEL_M;
    assert!(seen.chosen.iter().any(|&(p, _)| ring.delta((den_x, MID_Z), p).0 < -1.0), "it patrols west of its den ({seen:?})");
    assert!(seen.entries <= 1, "it does not walk onto the marked band again and again ({} entries; {seen:?})", seen.entries);
}

/// **In real need it may go east**: the same at reserve 0.6 with the border line at 0.65 (its
/// reserve under it): over 90 s at least one patch it chooses reads foreign.
#[test]
fn bonds_batch3_in_real_need_the_patrol_may_choose_foreign_places() {
    let seen = watch(0.6, 0.65, 90.0);
    assert!(seen.chosen.len() >= 3, "it patrolled: at least 3 patches chosen ({seen:?})");
    assert!(seen.chosen.iter().any(|&(_, foreign)| foreign), "under the line, some chosen patch is foreign ({seen:?})");
}

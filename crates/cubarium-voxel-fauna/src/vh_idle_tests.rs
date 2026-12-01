//! **VEILHOUND-IDLE** (2026-12-01): the smallest reproduction of the hounds that sat latched all
//! afternoon in the 24-hour continuation run (`runs/eco-bw-2026-11-30/lab-3`). The latched
//! hounds there were the growing young: the emergency latch reads the reserve with a young's
//! growth buffer held back (YOUNG-GROWTH), so a growing hound keeps it on until its fullness
//! passes its buffer plus the clear line's share; with its stomach full (eating latch off) the
//! pack tactic keeps it at the carcass it knows, mouth on the carrion, where it can neither bite
//! nor strike until the stomach drains to its appetite line. Every number is read from the
//! config or set by the case.

use super::*;

/// The lines a case reads: the growth buffer (fraction of the cap), the latch's clear line
/// (hunger), and a fullness halfway from the buffer to where a growing body's latch clears.
fn lines(f: &Fauna, h: u64) -> (f64, f64, f64) {
    let core = crate::body::effective_config(&f.config, &animal(f, h));
    let floor = core.growth_reserve_floor;
    let clear = f.config.founder(CH).emergency_clear_hunger;
    (floor, clear, floor + 0.5 * (1.0 - clear))
}

/// Hound `h` of a pack of two (its packmate far off) at (8, MID_Z) facing east, growing (half
/// its lineage's `birth_body`) or grown, its mouth over a carcass it knows (its own body of
/// carrion), and a loftstrider calf standing 3 m ahead. Every prey is worth a chase (the commit,
/// test and give-up values at their minimum): nothing in the value rule keeps it from the calf.
/// Its emergency latch on, its eating latch off; the case fills its stomach and reserve.
fn latched_scene(young: bool) -> (World, Flora, Fauna, u64, u64) {
    let w = arena(21);
    let mut flora = Flora::new(FloraConfig::default());
    let mut f = Fauna::new(config());
    if let Some(p) = f.config_mut().founders[CH.index()].pack.as_mut() {
        p.tactics.commit_value = f64::MIN;
        p.tactics.test_floor = f64::MIN;
        p.tactics.give_up_value = f64::MIN;
    }
    let hs = pack(&mut f, &w, 2);
    let h = hs[0];
    if young {
        let birth = crate::body::effective_config(&f.config, &animal(&f, h)).birth_body;
        animal_mut(&mut f, h).body = 0.5 * birth;
    }
    let a = animal(&f, h);
    let core = crate::body::effective_config(&f.config, &a);
    assert_eq!(core.holds_growth_floor(a.body), young, "fixture: growing exactly when young");
    place(&mut f, h, 8.0, MID_Z, EAST);
    place(&mut f, hs[1], 28.0, MID_Z, WEST);
    let calf = strider(&mut f, &w, true, 11.0, MID_Z, EAST);
    let a = animal(&f, h);
    let geometry = crate::body_of(&f.config, &a).expect("a body");
    let (x, z) = crate::body::mouth_columns(&w.view(), &a.pose, &geometry)[0];
    let site = Site { x: x.rem_euclid(i64::from(W)) as u32, y: a.site.y, z };
    assert!(flora.deposit(site, cubarium_voxel_flora::Deposit { kind: cubarium_voxel_flora::DepositKind::Carrion, organic: a.body, mineral: 0.25, energy: 10.0 }));
    assert!(flora.lay_carcass(site, cubarium_voxel_flora::Carcass { lineage: Founder::Browser.index() as u8, heading_rad: 0.0, organic: a.body }));
    f.side_mut(|s| {
        s.hounds.entry(h).or_default().carcass = Some(site);
    });
    {
        let mut m = animal_mut(&mut f, h);
        m.emergency = true;
        m.eating = false;
    }
    (w, flora, f, h, calf)
}

/// **The latch measures the reserve past the growth buffer.** At a fullness halfway from its
/// growth buffer to buffer + (1 − clear line), a growing hound's emergency latch stays on; a
/// grown one at the same fullness has it cleared; the growing one clears only past buffer +
/// (1 − clear line). So a young growing at a fullness of a half to nine tenths (the run's 0.65
/// to 0.67) holds the latch the whole time it grows.
#[test]
fn a_growing_hound_keeps_its_emergency_latch_until_its_buffer_plus_the_clear_line() {
    let (_, _, f0, h0, _) = latched_scene(true);
    let (floor, clear, mid) = lines(&f0, h0);
    assert!(clear > 0.0 && clear < 1.0 && floor + (1.0 - clear) < 1.0, "fixture: the lines leave room ({floor}, {clear})");
    assert!(1.0 - mid < clear, "fixture: a grown body at that fullness is under the clear line");
    let latched_after = |young: bool, fullness: f64| {
        let (w, mut flora, mut f, h, _) = latched_scene(young);
        fill(&mut f, h, 1.0, fullness);
        f.step_with(&w, &mut flora, 1);
        animal(&f, h).emergency
    };
    assert!(latched_after(true, mid), "growing, at fullness {mid}: still latched");
    assert!(!latched_after(false, mid), "grown, at fullness {mid}: cleared");
    let past = floor + (1.0 - clear) + 0.5 * (1.0 - floor - (1.0 - clear));
    assert!(!latched_after(true, past), "growing, past its buffer plus the clear line ({past}): cleared");
}

/// **The sit.** The latched young, stomach full (eating latch off), mouth on the carcass it
/// knows, a calf worth a chase 3 m ahead: for two seconds it holds its mouth on the carrion,
/// takes no bite and no step, sets no target and leaves the calf unhurt. **The way out**: the
/// same young with its stomach under its appetite line has its eating latch back on and bites.
#[test]
fn a_latched_young_with_a_full_stomach_sits_at_its_carcass_until_its_stomach_drains() {
    let (w, mut flora, mut f, h, calf) = latched_scene(true);
    let (_, _, mid) = lines(&f, h);
    let full = f.config.founder(CH).gut.full_tolerance;
    fill(&mut f, h, full, mid);
    let start = animal(&f, h).pose;
    let mut stomach = animal(&f, h).stomach.organic();
    for tick in 0..2 * u64::from(crate::TICK_HZ) {
        f.step_with(&w, &mut flora, 1);
        let a = animal(&f, h);
        assert!(a.emergency && !a.eating, "tick {tick}: latched, not eating");
        assert_ne!(a.state, crate::State::Cropping, "tick {tick}: no bite");
        assert!(a.stomach.organic() <= stomach + 1e-12, "tick {tick}: nothing eaten");
        stomach = a.stomach.organic();
    }
    let a = animal(&f, h);
    let moved = ((a.pose.x - start.x).powi(2) + (a.pose.z - start.z).powi(2)).sqrt();
    assert!(moved < 0.05, "held where it stands: moved {moved} m");
    assert!(a.founder_state.held.feed > 0.0 && a.founder_state.held.forward == 0.0, "mouth held on the carrion: {:?}", a.founder_state.held);
    assert_eq!(f.side().hounds.get(&h).and_then(|m| m.target), None, "no target taken");
    assert_eq!(animal(&f, calf).wound, 0.0, "the calf unhurt");

    let (w, mut flora, mut f, h, _) = latched_scene(true);
    let a = animal(&f, h);
    let core = crate::body::effective_config(&f.config, &a);
    fill(&mut f, h, 0.0, mid);
    let hunger = crate::step::hunger(&animal(&f, h), &core);
    let appetite = f.config.founder(CH).gut.s_start(hunger);
    fill(&mut f, h, 0.5 * appetite, mid);
    let mut bit = false;
    for _ in 0..4 * u64::from(crate::TICK_HZ) {
        let before = animal(&f, h).stomach.organic();
        f.step_with(&w, &mut flora, 1);
        let a = animal(&f, h);
        if a.state == crate::State::Cropping || a.stomach.organic() > before {
            bit = true;
            break;
        }
    }
    assert!(animal(&f, h).eating, "under its appetite line the eating latch is back on");
    assert!(bit, "and it bites at its carcass");
}

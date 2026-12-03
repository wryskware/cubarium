//! **The phases of the periodic work** (TICK-TAILS). Work that runs once in `every` ticks runs
//! on the ticks where `tick % every == phase % every`, and each periodic piece of the default
//! world has its own phase, so that two of them never fall on the same tick: before, every
//! piece ran on `tick % every == 0`, and a tick divisible by 200 carried the cue field, the slow
//! water phases, the larva field and the colony step together.
//!
//! A phase is a schedule, never a rule: what a piece does on its tick is unchanged, and its
//! period is unchanged. It is a pure function of the tick count, which the save holds, so a
//! loaded world keeps the schedule it had.
//!
//! The pieces read different clocks, so the table below gives each piece's place as **the
//! world's tick at the start of the step that carries it**, mod 20 (one simulated second); the
//! constants are residues of the clock the piece itself reads. The world's own pieces read that
//! tick; the animals' pieces read the fauna's tick, which is one higher; the publication runs
//! after the step, one higher again than the step's start.
//!
//! | step (mod 20) | piece | its constant, its clock | period (default) |
//! |---|---|---|---|
//! | every | the plant slices (`cubarium-voxel-flora`, slice k on slot k of the plant clock) | world tick | 1 (each slice 40) |
//! | every | the animals' water map: one run of a twentieth of the ripple-snails' walking-graph faces, run `t mod 20` on fauna tick `t` (`cubarium-voxel-fauna`'s `maps::water`, MAPS-SPREAD) | fauna tick | 1 (each run 20) |
//! | 0 | the weather's minute | world tick | 1200 |
//! | 1 (step 1 of 40) | the animals' detritus cue field | [`fauna_field_phases`]`[0]` = [`FAUNA_FIELD`] = 2, fauna tick | 40 |
//! | 14 (step 14 of 40) | the fungal cue field | [`fauna_field_phases`]`[1]` = 15, fauna tick | 40 |
//! | 6 (step 26 of 40) | the film cue field | [`fauna_field_phases`]`[2]` = 27, fauna tick | 40 |
//! | 18 (step 38 of 40) | the scent field | [`fauna_field_phases`]`[3]` = 39, fauna tick | 40 |
//! | 8, 18 | the scent field's bodies' laying (SIM3X-SMELL) | [`FAUNA_FIELDS`]`[3]` = 9, fauna tick | 10 |
//! | 3 | the slow water phases | [`SLOW_WATER`] = 3, world tick | 20 water steps |
//! | 5 | the walking graphs' water read | [`ROUTE_WATER`] = 6, fauna tick | 20 |
//! | 7 | the observer's publication | [`PUBLISH`] = 8, the tick after the step | 20 |
//! | 9 | the colonists' terrain flush | [`COLONY_FLUSH`] = 9, world tick | 20 |
//! | 15 | the colonists' scavenge pass | [`SCAVENGE`] = 15, world tick | 100 |
//! | 17 | the colonists' wall wear | [`WEAR`] = 17, world tick | 200 |
//! | 19 | the larva field and the colony phase ([`LARVA`] = 0, fauna tick), the session's vitals | | 200, 20 |
//!
//! The plant slices are on every step (PLANT-EVERY-TICK, 2026-11-30: 40 half-size slices on a
//! 40-tick clock, one a tick; it was 20 slices on the even steps): no step goes without one,
//! so the other pieces are kept apart from each other only. The world's own pieces still sit
//! on odd steps, where they were put when the slices took the even ones; nothing needs them
//! moved. A world whose config names 20 slices still steps them on the even steps (slice k on
//! slot 2k), as before. Two pieces of
//! periods `a` and `b` meet exactly when their steps agree mod `gcd(a, b)`; every period above
//! is a multiple of 10 or 20, so distinct steps mod 20 (and the cue fields off the others' steps
//! mod 10) keep them apart. The four cue fields shared one tick until FIELD-PHASES
//! (2026-11-30); each now has its own, so no tick updates more than one. SIM3X-SMELL
//! (2026-12-02): they update every 40 ticks (`fauna.cue.field_period_s`, 2 s), each on one of
//! the four steps of the period that carry its residue mod 10 ([`fauna_field_phases`]: fauna
//! ticks 2, 15, 27 and 39 mod 40), so one field falls in each ten ticks and the residues mod 10,
//! which keep them off the other pieces, are the table's. A knob that sets another period can bring two together again;
//! nothing breaks, they only share a tick.
//!
//! Two of the animals' maps are not phased, and the table names them so that no one looks
//! for them: the water map's film facts (every face, every `maps.water_film_every_s`, 2 s,
//! counted from the tick the map was built) and the forage index (`maps::forage`, read on the
//! ticks a glider is due a decision, which its age sets; patched from the plants' change list,
//! built whole when its keys say so or every `maps.forage_safety_refresh_s`, 10 s).
//!
//! The larva field and the weather keep the places they had: the larva field and the colony
//! phase on its clock (their schedule is the larva clock's, which the layer's tests and its
//! design notes count from tick 0), and the weather's and the vitals' small reads. Every other
//! piece moved off it.

/// The animals' detritus cue field (`cubarium-voxel-fauna`'s `step::field`, once every
/// `fauna.cue.field_period_s`): the first of [`FAUNA_FIELDS`], where all four were until FIELD-PHASES.
pub const FAUNA_FIELD: u64 = 2;
/// The four cue fields' residues mod 10 (FIELD-PHASES), in the fauna's tick: detritus, fungal,
/// film, scent. Their phases in a period are [`fauna_field_phases`].
pub const FAUNA_FIELDS: [u64; 4] = [FAUNA_FIELD, 5, 7, 9];

/// **The four cue fields' phases for a period of `every` fauna ticks** (SIM3X-SMELL): detritus,
/// fungal, film, scent, each on its residue of [`FAUNA_FIELDS`] mod 10, the `k`-th field moved
/// `k` quarters of the period on in whole tens (fauna ticks 2, 15, 27, 39 of 40), so they fall
/// one in each ten ticks of the period. A period under 40 keeps [`FAUNA_FIELDS`] as they are
/// (the old 10-tick period's 2, 5, 7, 9).
pub fn fauna_field_phases(every: u64) -> [u64; 4] {
    let quarter = 10 * (every / 40);
    [0u64, 1, 2, 3].map(|k| FAUNA_FIELDS[k as usize] + k * quarter)
}
/// The slow water phases, drainage and the water table ([`crate::World::slow_water_due`]), in
/// water steps.
pub const SLOW_WATER: u64 = 3;
/// The walking graphs' shared water read (`route_water_every_s`).
pub const ROUTE_WATER: u64 = 6;
/// The observer's publication (`cubarium-observatory`'s `Cadence::sim_s`).
pub const PUBLISH: u64 = 8;
/// The colonists' terrain flush (`SettlementConfig::edit_period_s`).
pub const COLONY_FLUSH: u64 = 9;
/// The larva field (`Larva::step_s`) and the colony phase that runs on its clock: left on the
/// old schedule, the other pieces moved off it.
pub const LARVA: u64 = 0;
/// The colonists' scavenge pass (`scavenge_period_s`).
pub const SCAVENGE: u64 = 15;
/// The colonists' wall wear (`wear_period_s`).
pub const WEAR: u64 = 17;

/// Whether tick `tick` is one of the work's: `tick ≡ phase (mod every)`; every tick when
/// `every` is 0 or 1.
#[inline]
pub fn on_phase(tick: u64, every: u64, phase: u64) -> bool {
    every <= 1 || tick % every == phase % every
}

/// The first tick after `tick` (strictly) on the phase.
#[inline]
pub fn next_on_phase(tick: u64, every: u64, phase: u64) -> u64 {
    if every <= 1 {
        return tick + 1;
    }
    let r = phase % every;
    let at = tick % every;
    tick + if at < r { r - at } else { every - (at - r) }
}

/// Which period of the schedule tick `tick` is in: the count of phase ticks at or before it.
/// Two ticks share a period exactly when no phase tick lies in `(earlier, later]`.
#[inline]
pub fn period_of(tick: u64, every: u64, phase: u64) -> u64 {
    if every <= 1 {
        return tick;
    }
    // Shifted so the phase ticks are the multiples of `every`; `every` added so nothing wraps.
    (tick + every - phase % every) / every
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_phase_picks_one_tick_in_every_period() {
        let ticks: Vec<u64> = (0..50).filter(|&t| on_phase(t, 20, 4)).collect();
        assert_eq!(ticks, vec![4, 24, 44]);
        assert!((0..5).all(|t| on_phase(t, 1, 7)), "a period of one is every tick");
        assert!((0..5).all(|t| on_phase(t, 0, 7)));
        // A phase past the period wraps: 14 in a period of 10 is 4.
        assert_eq!((0..30).filter(|&t| on_phase(t, 10, 14)).collect::<Vec<_>>(), vec![4, 14, 24]);
    }

    #[test]
    fn the_next_phase_tick_is_strictly_after() {
        assert_eq!(next_on_phase(0, 20, 4), 4);
        assert_eq!(next_on_phase(4, 20, 4), 24);
        assert_eq!(next_on_phase(5, 20, 4), 24);
        assert_eq!(next_on_phase(23, 20, 4), 24);
        assert_eq!(next_on_phase(7, 1, 3), 8);
        // Phase zero is the old schedule: the next multiple.
        assert_eq!(next_on_phase(40, 20, 0), 60);
        assert_eq!(next_on_phase(41, 20, 0), 60);
        for t in 0..100 {
            let n = next_on_phase(t, 20, 6);
            assert!(n > t && on_phase(n, 20, 6) && (t + 1..n).all(|u| !on_phase(u, 20, 6)), "tick {t} -> {n}");
        }
    }

    #[test]
    fn a_period_turns_over_on_the_phase_tick() {
        for t in 0..100u64 {
            let turns = period_of(t + 1, 20, 6) != period_of(t, 20, 6);
            assert_eq!(turns, on_phase(t + 1, 20, 6), "tick {t} to {}", t + 1);
        }
        assert_eq!(period_of(0, 20, 0), 1);
        assert_eq!(period_of(19, 20, 0), 1);
        assert_eq!(period_of(20, 20, 0), 2);
    }

    /// The default residues: no two pieces share a tick (the module table). The plant slices
    /// are on every step since PLANT-EVERY-TICK, so they are not one of the pieces kept apart.
    #[test]
    fn the_default_phases_never_meet() {
        // (period, the step that carries it: the world's tick at the step's start), by the
        // clock each piece reads: the world's tick as it is, the fauna's tick and the
        // publication one lower than their constants.
        let fauna = |phase: u64| (phase + 19) % 20;
        let pieces: [(u64, u64); 11] = [
            (10, fauna(FAUNA_FIELDS[0])),
            (10, fauna(FAUNA_FIELDS[1])),
            (10, fauna(FAUNA_FIELDS[2])),
            (10, fauna(FAUNA_FIELDS[3])),
            (20, SLOW_WATER),
            (20, fauna(ROUTE_WATER)),
            (20, fauna(PUBLISH)),
            (20, COLONY_FLUSH),
            (100, SCAVENGE),
            (200, WEAR),
            (200, fauna(LARVA)),
        ];
        for t in 0..12_000u64 {
            let due: Vec<usize> = (0..pieces.len()).filter(|&i| on_phase(t, pieces[i].0, pieces[i].1)).collect();
            assert!(due.len() <= 1, "step {t}: {due:?} meet");
        }
    }

    /// SIM3X-SMELL: at a period of 40 (2 s) the four cue fields fall one in each ten ticks, on
    /// their residues mod 10; at the old 10 they are the old phases; at any period that is a
    /// multiple of 10 no two fields share a tick and each falls once a period.
    #[test]
    fn the_cue_field_phases_spread_over_the_period() {
        assert_eq!(fauna_field_phases(10), FAUNA_FIELDS, "the old period keeps the old phases");
        let p = fauna_field_phases(40);
        assert_eq!(p.map(|x| x % 10), FAUNA_FIELDS, "each field keeps its residue mod 10");
        assert_eq!(p.map(|x| x / 10), [0, 1, 2, 3], "one field in each ten ticks");
        for every in [10u64, 20, 30, 40, 80, 120, 400] {
            let phases = fauna_field_phases(every);
            for t in 0..3 * every {
                assert!(phases.iter().filter(|&&ph| on_phase(t, every, ph)).count() <= 1, "period {every}, tick {t}");
            }
            for ph in phases {
                assert_eq!((0..3 * every).filter(|&t| on_phase(t, every, ph)).count(), 3, "period {every}: once a period");
            }
        }
    }
}

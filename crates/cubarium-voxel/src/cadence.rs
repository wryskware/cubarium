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
//! | 1, 11 | the animals' detritus cue field | [`FAUNA_FIELDS`]`[0]` = [`FAUNA_FIELD`] = 2, fauna tick | 10 |
//! | 4, 14 | the fungal cue field | [`FAUNA_FIELDS`]`[1]` = 5, fauna tick | 10 |
//! | 6, 16 | the film cue field | [`FAUNA_FIELDS`]`[2]` = 7, fauna tick | 10 |
//! | 8, 18 | the scent field | [`FAUNA_FIELDS`]`[3]` = 9, fauna tick | 10 |
//! | 1, 14, 26, 38 of 40 | the four fields' source scans (SIM3X-SMELL), each on one of its own field's ticks | [`fauna_field_scans`] = 2, 15, 27, 39, fauna tick | 40 |
//! | 3 | the slow water phases | [`SLOW_WATER`] = 3, world tick | 20 water steps |
//! | 5 | the walking graphs' water read | [`ROUTE_WATER`] = 6, fauna tick | 20 |
//! | 7 | the observer's publication | [`PUBLISH`] = 8, the tick after the step | 20 |
//! | 9 | the colonists' terrain flush | [`COLONY_FLUSH`] = 9, world tick | 20 |
//! | 13 | lake floor seepage | [`LAKE_SEEPAGE`] = 13, world tick | 20 water steps |
//! | 15 | the colonists' scavenge pass | [`SCAVENGE`] = 15, world tick | 100 |
//! | 17 | the colonists' wall wear | [`WEAR`] = 17, world tick | 200 |
//! | 19 | the larva field and the colony phase ([`LARVA`] = 0, fauna tick), the session's vitals | | 200, 20 |
//! | 10 | the rimling's soil egg bank | [`RIMLING_EGGS`] = 11, fauna tick | 200 |
//! | 12, 32 of 40 | the rimling's pod ecology | [`RIMLING`] = 13, fauna tick | 40 |
//! | every 5 | the rimling's flying pods' motion (unphased: a 5-tick piece cannot keep off the 10-tick ones) | fauna tick | 5 |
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
//! (2026-11-30); each now has its own, so no tick updates more than one. SIM3X-SMELL (2026-12-02):
//! each field still updates every 10 ticks, but reads its sources once every
//! `fauna.cue.field_period_s` (2 s, 40 ticks) and holds them between; a field's scan falls on one
//! of its own update ticks, the four a quarter period apart ([`fauna_field_scans`]), so a scan
//! never shares a tick with another scan or another piece. A knob that sets another period can bring two together again;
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

/// The animals' detritus cue field (`cubarium-voxel-fauna`'s `step::field`, every
/// `UPDATE_TICKS`): the first of [`FAUNA_FIELDS`], where all four were until FIELD-PHASES.
pub const FAUNA_FIELD: u64 = 2;
/// The four cue fields' phases (FIELD-PHASES), in the fauna's tick: detritus, fungal, film,
/// scent. One field a tick; each still every `UPDATE_TICKS` (10).
pub const FAUNA_FIELDS: [u64; 4] = [FAUNA_FIELD, 5, 7, 9];

/// **The four cue fields' source-scan phases for a scan period of `every` fauna ticks**
/// (SIM3X-SMELL): detritus, fungal, film, scent. `every` is a whole number of the fields' 10-tick
/// update period, and each scan is on one of its own field's update ticks ([`FAUNA_FIELDS`] mod
/// 10), the `k`-th field `k` quarters of the period on, in whole tens: fauna ticks 2, 15, 27 and
/// 39 of 40. A period of 10 or 20 puts every scan on the field's update ticks, as before.
pub fn fauna_field_scans(every: u64) -> [u64; 4] {
    let quarter = 10 * (every / 40);
    [0u64, 1, 2, 3].map(|k| FAUNA_FIELDS[k as usize] + k * quarter)
}
/// The slow water phases, drainage and the water table ([`crate::World::slow_water_due`]), in
/// water steps.
pub const SLOW_WATER: u64 = 3;
/// Lake floor seepage shares the slow water period, with its own phase in water steps.
pub const LAKE_SEEPAGE: u64 = 13;
/// The walking graphs' shared water read (`route_water_every_s`).
pub const ROUTE_WATER: u64 = 6;
/// The observer's publication (`cubarium-observatory`'s `Cadence::sim_s`).
pub const PUBLISH: u64 = 8;
/// The colonists' terrain flush (`SettlementConfig::edit_period_s`).
pub const COLONY_FLUSH: u64 = 9;
/// The larva field (`Larva::step_s`) and the colony phase that runs on its clock: left on the
/// old schedule, the other pieces moved off it.
pub const LARVA: u64 = 0;
/// **The rimling's pod ecology** (RS-SEAMS, `fauna.rimling.pod_step_s`, 2 s): world step 12 of
/// 20, free of every other piece.
pub const RIMLING: u64 = 13;
/// **The rimling's soil egg bank** (RS-SEAMS, `fauna.rimling.egg_step_s`, 10 s): world step 10
/// of 20, free of every other piece.
pub const RIMLING_EGGS: u64 = 11;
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
        let pieces: [(u64, u64); 14] = [
            (10, fauna(FAUNA_FIELDS[0])),
            (10, fauna(FAUNA_FIELDS[1])),
            (10, fauna(FAUNA_FIELDS[2])),
            (10, fauna(FAUNA_FIELDS[3])),
            (20, SLOW_WATER),
            (20, LAKE_SEEPAGE),
            (20, fauna(ROUTE_WATER)),
            (20, fauna(PUBLISH)),
            (20, COLONY_FLUSH),
            (100, SCAVENGE),
            (200, WEAR),
            (200, fauna(LARVA)),
            (40, fauna(RIMLING)),
            (200, fauna(RIMLING_EGGS)),
        ];
        for t in 0..12_000u64 {
            let due: Vec<usize> = (0..pieces.len()).filter(|&i| on_phase(t, pieces[i].0, pieces[i].1)).collect();
            assert!(due.len() <= 1, "step {t}: {due:?} meet");
        }
    }

    /// SIM3X-SMELL: at the default scan period (40 fauna ticks, 2 s) each field's scan is on
    /// one of its own update ticks, once a period; no two scans share a tick; and a scan never
    /// lands where another piece of the table runs (its own field's update aside). At any
    /// period that is a whole number of updates the first two still hold.
    #[test]
    fn the_source_scans_spread_over_their_fields_ticks() {
        let fauna = |phase: u64| (phase + 19) % 20;
        // Every other piece of the module table: (period, step), as `the_default_phases_never_meet`.
        let others: [(u64, u64); 9] = [
            (20, SLOW_WATER),
            (20, fauna(ROUTE_WATER)),
            (20, fauna(PUBLISH)),
            (20, COLONY_FLUSH),
            (100, SCAVENGE),
            (200, WEAR),
            (200, fauna(LARVA)),
            (40, fauna(RIMLING)),
            (200, fauna(RIMLING_EGGS)),
        ];
        for every in [10u64, 20, 30, 40, 80, 120] {
            let scans = fauna_field_scans(every);
            for t in 1..12_000u64 {
                let due: Vec<usize> = (0..4).filter(|&k| on_phase(t, every, scans[k])).collect();
                assert!(due.len() <= 1, "period {every}, fauna tick {t}: scans {due:?} meet");
                for &k in &due {
                    assert!(on_phase(t, 10, FAUNA_FIELDS[k]), "period {every}: field {k}'s scan at {t} is off its updates");
                    // The step that carries fauna tick `t` starts at world tick `t - 1`.
                    let step = t - 1;
                    if every == 40 {
                        assert!(!others.iter().any(|&(p, s)| on_phase(step, p, s)), "fauna tick {t}: a scan meets another piece");
                    }
                }
            }
            for k in 0..4 {
                assert_eq!((0..every * 5).filter(|&t| on_phase(t, every, scans[k])).count(), 5, "period {every}: once a period");
            }
        }
        // Spread: one scan in each ten ticks of the default period.
        assert_eq!(fauna_field_scans(40).map(|p| p / 10), [0, 1, 2, 3]);
        assert_eq!(fauna_field_scans(10), FAUNA_FIELDS, "at 0.5 s every update scans");
    }
}

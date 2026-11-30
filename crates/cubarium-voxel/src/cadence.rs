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
//! The residues mod 20 (one simulated second) the default world uses, with their periods:
//!
//! | residue | piece | period (default) |
//! |---|---|---|
//! | odd | the plant slices (`cubarium-voxel-flora`) | 2 |
//! | 0 | the larva field and the colony phase ([`LARVA`]), the weather's minute, the session's vitals (second and minute) | 200, 1200, 20 |
//! | 2, 12 | the animals' cue field ([`FAUNA_FIELD`]) | 10 |
//! | 4 | the slow water phases ([`SLOW_WATER`]) | 20 water steps |
//! | 6 | the walking graphs' water read ([`ROUTE_WATER`]) | 20 |
//! | 8 | the observer's publication ([`PUBLISH`]) | 20 |
//! | 10 | the colonists' terrain flush ([`COLONY_FLUSH`]) | 20 |
//! | 16 | the colonists' scavenge pass ([`SCAVENGE`]) | 100 |
//! | 18 | the colonists' wall wear ([`WEAR`]) | 200 |
//!
//! Two pieces of periods `a` and `b` meet exactly when their phases agree mod `gcd(a, b)`;
//! every period above is a multiple of 10 or 20, so distinct residues mod 20 (and the cue field
//! off the other pieces' residues mod 10) keep them apart. A knob that sets another period can
//! bring two together again; nothing breaks, they only share a tick.
//!
//! Residue 0 keeps the pieces that were left where they were: the larva field and the colony
//! phase on its clock (their schedule is the larva clock's, which the layer's tests and its
//! design notes count from tick 0), and the weather's and the vitals' small reads. Every other
//! piece moved off it.

/// The animals' cue field (`cubarium-voxel-fauna`'s `step::field`, every `UPDATE_TICKS`).
pub const FAUNA_FIELD: u64 = 2;
/// The slow water phases, drainage and the water table ([`crate::World::slow_water_due`]), in
/// water steps.
pub const SLOW_WATER: u64 = 4;
/// The walking graphs' shared water read (`route_water_every_s`).
pub const ROUTE_WATER: u64 = 6;
/// The observer's publication (`cubarium-observatory`'s `Cadence::sim_s`).
pub const PUBLISH: u64 = 8;
/// The colonists' terrain flush (`SettlementConfig::edit_period_s`).
pub const COLONY_FLUSH: u64 = 10;
/// The larva field (`Larva::step_s`) and the colony phase that runs on its clock: left on the
/// old schedule, the other pieces moved off it.
pub const LARVA: u64 = 0;
/// The colonists' scavenge pass (`scavenge_period_s`).
pub const SCAVENGE: u64 = 16;
/// The colonists' wall wear (`wear_period_s`).
pub const WEAR: u64 = 18;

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

    /// The default residues: no two pieces share a tick (the module table).
    #[test]
    fn the_default_phases_never_meet() {
        // (period, phase) of every piece in the table, the plant slices included.
        let pieces: [(u64, u64); 12] = [
            (2, 1),
            (1200, 0),
            (10, FAUNA_FIELD),
            (20, SLOW_WATER),
            (20, ROUTE_WATER),
            (20, PUBLISH),
            (20, COLONY_FLUSH),
            (200, LARVA),
            (100, SCAVENGE),
            (200, WEAR),
            // The vitals' second; its minute is the weather's.
            (20, 0),
            (1200, 0),
        ];
        for t in 0..12_000u64 {
            let due: Vec<usize> = (0..pieces.len()).filter(|&i| on_phase(t, pieces[i].0, pieces[i].1)).collect();
            // Residue 0's pieces share it on purpose (the module note).
            let shared_zero = due.iter().all(|&i| pieces[i].1 % 20 == 0);
            assert!(due.len() <= 1 || shared_zero, "tick {t}: {due:?} meet");
        }
    }
}

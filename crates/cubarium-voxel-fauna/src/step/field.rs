//! Step 3, the cue field: the senses' and the scent field's due update.

use super::*;

/// The due field update: the senses' field and the scent field, after maintenance and
/// before any controller samples.
///
/// FIELD-PHASES (SCHEDULE, 2026-11-30; Wrysk: "re-phasing the water map and four cue fields
/// across ticks (same rules and period)"): each of the four fields updates once a period, on
/// its own phase of the period ([`cubarium_voxel::cadence::fauna_field_phases`]: detritus,
/// fungal, film, scent), so no tick updates more than one.
///
/// SIM3X-SMELL (2026-12-02; Wrysk: "yes on the four items"): the period is the knob
/// `fauna.cue.field_period_s` (2 s, [`crate::senses::field_period_ticks`]) and an update runs the
/// elapsed period in 0.5 s steps ([`crate::senses::CUE_STEP_S`]), each the old update, so the
/// smell's reach and fade are the old ones. The bodies lay their scent every step as before
/// ([`crate::scent::ScentField::lay`], on the scent field's residue of every 10 ticks); the
/// update takes the layings. They read each other only through what the animals did: each
/// update reads the world, the plants and (the scent) the roster, and writes only its own
/// field; the animals' samples of the fields come after the stage. The phase is a function
/// of the fauna's tick, which the save holds.
///
/// ECS-S6: a **frozen-view stage**. It reads the bodies only from the roster (the scent each
/// standing body lays, in body order) and writes only resources: the senses' three cue fields
/// and the scent field. It writes no body, so it needs the roster current (the driver's
/// `Bodies::to_frozen`) and leaves the sync as it found it. The four fields share nothing but
/// what they read, so on a due tick they update side by side on the pool with `threads`
/// ([`crate::par::run`]), with each cue diffusion split over disjoint node ranges on the same pool.
/// Source folds and active-list order remain serial, preserving every bit.
pub(super) fn field(
    fauna: &mut FaunaCore,
    bodies: &Bodies<'_, '_>,
    view: &VoxelView<'_>,
    flora: &Flora,
    senses: Option<&mut crate::Senses>,
    start: &TickStart,
    threads: usize,
) {
    // TICK-TAILS: on their own phases of the period, off the other periodic pieces' ticks;
    // FIELD-PHASES: one field a tick.
    let every = crate::senses::field_period_ticks(&fauna.config.cue);
    let steps = crate::senses::field_steps(&fauna.config.cue);
    let phases = cubarium_voxel::cadence::fauna_field_phases(every);
    let [detritus, fungal, film, scent_due] = phases.map(|phase| cubarium_voxel::cadence::on_phase(start.tick, every, phase));
    // SIM3X-SMELL: the bodies lay their scent every step, on the scent field's residue.
    let scent_lays = cubarium_voxel::cadence::on_phase(start.tick, crate::senses::CUE_STEP_TICKS, phases[3]);
    if !(detritus || fungal || film || scent_lays) {
        return;
    }
    // SENSES-CORE: the scent field, while a live lineage smells it; the field and its layings
    // hold still while none does, as the field did before.
    let smelled = scent_lays && bodies.frozen(fauna).scent_wanted();
    if smelled {
        fauna.scent.lay(bodies.roster(), &fauna.config);
    } else if scent_due {
        fauna.scent.drop_layings();
    }
    if !(detritus || fungal || film || scent_due) {
        return;
    }
    let fv = flora.view();
    let wanted = scent_due && smelled;
    let mut scent = wanted.then(|| std::mem::take(&mut fauna.scent));
    {
        let mut jobs: Vec<crate::par::Job<'_, ()>> = Vec::with_capacity(4);
        if let Some(s) = senses {
            jobs.extend(s.update_jobs(view, &fv, threads, [detritus, fungal, film], steps));
        }
        if let Some(field) = scent.as_mut() {
            let (config, fv) = (&fauna.config, &fv);
            jobs.push(Box::new(move || field.run(view, fv, config, steps)));
        }
        #[cfg(feature = "profile")]
        cubarium_voxel::profile::add(cubarium_voxel::profile::Count::CueFieldUpdates, jobs.len() as u64);
        crate::par::run(threads, jobs);
    }
    if let Some(field) = scent {
        fauna.scent = field;
    }
}

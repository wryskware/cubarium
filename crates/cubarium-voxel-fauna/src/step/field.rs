//! Step 3, the cue field: the senses' and the scent field's due update.

use super::*;

/// The due field update: the senses' field and the scent field, after maintenance and
/// before any controller samples.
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
    // TICK-TAILS: on its own phase of the period, off the other periodic pieces' ticks.
    if !cubarium_voxel::cadence::on_phase(start.tick, crate::UPDATE_TICKS, cubarium_voxel::cadence::FAUNA_FIELD) {
        return;
    }
    let fv = flora.view();
    // SENSES-CORE: the scent field, while a live lineage smells it.
    let wanted = bodies.frozen(fauna).scent_wanted();
    let mut scent = wanted.then(|| std::mem::take(&mut fauna.scent));
    {
        let mut jobs: Vec<crate::par::Job<'_, ()>> = Vec::with_capacity(4);
        if let Some(s) = senses {
            jobs.extend(s.update_jobs(view, &fv, threads));
        }
        if let Some(field) = scent.as_mut() {
            let (animals, config, fv) = (bodies.roster(), &fauna.config, &fv);
            jobs.push(Box::new(move || field.update(view, fv, animals, config)));
        }
        crate::par::run(threads, jobs);
    }
    if let Some(field) = scent {
        fauna.scent = field;
    }
}

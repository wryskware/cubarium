//! Step 3, the cue field: the senses' and the scent field's due update.

use super::*;

/// The due field update: the senses' field and the scent field, after maintenance and
/// before any controller samples.
///
/// FIELD-PHASES (SCHEDULE, 2026-11-30; Wrysk: "re-phasing the water map and four cue fields
/// across ticks (same rules and period)"): each of the four fields updates every
/// [`crate::UPDATE_TICKS`] ticks as before, on its own phase of the period
/// ([`cubarium_voxel::cadence::FAUNA_FIELDS`]: detritus, fungal, film, scent), so no tick
/// updates more than one. They read each other only through what the animals did: each
/// update reads the world, the plants and (the scent) the roster, and writes only its own
/// field; the animals' samples of the fields come after the stage. The phase is a function
/// of the fauna's tick, which the save holds.
///
/// SIM3X-SMELL (2026-12-02): each field reads its sources (the ground's detritus, film and
/// carrion, the saprotroph stands) only once every `fauna.cue.field_period_s`
/// ([`crate::senses::source_scan_ticks`], 40 ticks), on one of its own update ticks
/// ([`cubarium_voxel::cadence::fauna_field_scans`]), and its updates in between emit the
/// sources it holds; a field whose held sources are from an earlier period (it did not run on
/// its scan tick, or has never scanned) reads them at its next update. The standing bodies'
/// scent is read from the roster at every update, as before.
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
    let [detritus, fungal, film, scent_due] =
        cubarium_voxel::cadence::FAUNA_FIELDS.map(|phase| cubarium_voxel::cadence::on_phase(start.tick, crate::UPDATE_TICKS, phase));
    if !(detritus || fungal || film || scent_due) {
        return;
    }
    let every = crate::senses::source_scan_ticks(&fauna.config.cue);
    let [p0, p1, p2, p3] =
        cubarium_voxel::cadence::fauna_field_scans(every).map(|phase| cubarium_voxel::cadence::period_of(start.tick, every, phase));
    let fv = flora.view();
    // SENSES-CORE: the scent field, while a live lineage smells it.
    let wanted = scent_due && bodies.frozen(fauna).scent_wanted();
    let mut scent = wanted.then(|| std::mem::take(&mut fauna.scent));
    {
        let mut jobs: Vec<crate::par::Job<'_, ()>> = Vec::with_capacity(4);
        if let Some(s) = senses {
            jobs.extend(s.update_jobs(view, &fv, threads, [detritus, fungal, film], [p0, p1, p2]));
        }
        if let Some(field) = scent.as_mut() {
            let (animals, remains, config, fv) = (bodies.roster(), &fauna.remains, &fauna.config, &fv);
            jobs.push(Box::new(move || field.update_in(view, fv, animals, remains, config, Some(p3))));
        }
        #[cfg(feature = "profile")]
        cubarium_voxel::profile::add(cubarium_voxel::profile::Count::CueFieldUpdates, jobs.len() as u64);
        crate::par::run(threads, jobs);
    }
    if let Some(field) = scent {
        fauna.scent = field;
    }
}

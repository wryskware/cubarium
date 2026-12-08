//! **The skewgaze** (RS-SEAMS; working name): a jay-size territorial bird that hunts flying
//! rimlings by day (plan `/build/scratch/RIMLING-PLAN/plan.md` §2 "Skewgaze", design note
//! `design/rimling-bird-bellwing-2026-12-03.md`). Plainly: ordinary individual animal bodies.
//!
//! This package leaves only the hooks the next one fills:
//! - [`steer_own`]: its own steering over its heuristic (hunting, territory, the nest), called
//!   from the controller stage's steering chain ([`crate::step`]'s controllers) for every driven
//!   skewgaze; no intent yet;
//! - [`deliver_catch`]: what becomes of one caught rimling ([`crate::pods::Parcel`]) once the
//!   act's serial pass has taken it out of its pod ([`crate::pods::PodField::take_one`]); for now
//!   it goes into the hunter's stomach.

use cubarium_voxel::VoxelView;
use cubarium_voxel_flora::{Flora, Taken};

/// **The skewgaze's own steering** (the next package's hook): `Some((actions, lift, source))`
/// replaces its heuristic's answer this sample; `None` leaves it. Reads its own body and the
/// frozen view (the pods' bins among it: [`crate::pods::PodBins`]); a catch is claimed with
/// [`crate::pods::claim_catch`]. No intent yet.
pub(crate) fn steer_own(
    _fauna: &mut crate::own::Own<'_>,
    _view: &VoxelView<'_>,
) -> Option<(crate::controller::Actions, f64, crate::Steer)> {
    None
}

/// **One caught rimling delivered** (the next package's hook): body `i` of the lane caught
/// `parcel` (claimed `for_nest` or to eat). For now the whole parcel goes into its stomach as
/// larva-class prey and its dose into its body, so every currency stays in the layer.
pub(crate) fn deliver_catch(
    fauna: &mut crate::live::Cx<'_>,
    _view: &VoxelView<'_>,
    _flora: &mut Flora,
    i: usize,
    parcel: crate::pods::Parcel,
    _for_nest: bool,
) {
    let a = &mut fauna.animals[i];
    let pool = &mut a.stomach.pools[crate::Food::Larva.index()];
    *pool = Taken { organic: pool.organic + parcel.organic, mineral: pool.mineral + parcel.mineral, energy: pool.energy + parcel.energy };
    a.dose += parcel.dose;
}

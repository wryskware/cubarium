//! **The brush's target filters** (BRUSH-TARGET), one per job: what the paint edit, the box
//! designation and `jobs_at` call a target, and what a beacon's scan opens (`crate::beacons`).
//! Target-only: no colonist, store room or route is weighed — assignment's output gate
//! (`crate::assign`) still decides who can take the order.

use cubarium_voxel_fauna::{Animal, Founder};
use cubarium_voxel_flora::{Flora, Site};

/// **Fell**: `stand` still stands on `site` and carries the fellable role
/// ([`crate::jobs::fell::target`]).
pub fn fell(flora: &Flora, stand: u64, site: Site) -> bool {
    crate::jobs::fell::target(flora, stand, site)
}

/// **Gather**: `site` holds something the gather job takes now (stand fruit, vine beads, dead
/// wood; [`crate::jobs::gather::available`]).
pub fn gather(flora: &Flora, site: Site) -> bool {
    crate::jobs::gather::available(flora, site)
}

/// **Hunt**: body `a` is no colonist (the brush paints any other body; a beacon also asks
/// [`crate::quarry::can_hunt`]).
pub fn hunt(a: &Animal) -> bool {
    a.founder != Some(Founder::Colonist)
}

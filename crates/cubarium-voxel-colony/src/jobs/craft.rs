//! **Craft** (J-CRAFT's, only if Wrysk's §8 Q2 keeps it): one recipe, a meal from fruit and meat lots, burning wood fuel at the workbench (`burned_out`, its ash a `Return`).
//!
//! **A stub** (CONTRACT): it plans nothing, its commits are refused
//! ([`Reject::Unsupported`]), and [`READY`] is `false`, so the assignment pass never hands it out.
//! Its slice edits only this file.

use cubarium_voxel_fauna::Animal;

use crate::boundary::{Frozen, Out, Seat};
use crate::route::Goal;

/// Whether this job plans and commits.
pub const READY: bool = false;

/// Where it travels this tick.
pub(crate) fn goal(_f: &Frozen<'_>, _me: &Seat) -> Option<Goal> {
    None
}

/// What it does this tick.
pub(crate) fn plan(_f: &Frozen<'_>, _me: &Seat, _body: &Animal, _out: &mut Vec<Out>) {}

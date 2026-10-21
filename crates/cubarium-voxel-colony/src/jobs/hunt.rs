//! **Hunt** (J-WOOD-MEAT's): approach on the route, `Out::Strike` (the strike intent), and at the kill hand on to a `Butcher` designation of the carcass's site.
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

//! **Dig and dump** (J-DIG-BUILD's): an approach face within reach, work per cell by knob, a `Dig` op that excavates the face; rock gives stone and soil spoil with its parcel; dump designations and `Dump` ops; `Return` hands a carry back to the plants.
//!
//! **A stub** (CONTRACT): it plans nothing, its commits are refused
//! ([`Reject::Unsupported`]), and [`READY`] is `false`, so the assignment pass never hands it out.
//! Its slice edits only this file.

use cubarium_voxel_fauna::Animal;

use crate::boundary::{Frozen, Out, Seat};
use crate::route::Goal;
use crate::commit::CommitCx;
use crate::ops::{Op, Outcome, Reject};

/// Whether this job plans and commits.
pub const READY: bool = false;

/// Where it travels this tick.
pub(crate) fn goal(_f: &Frozen<'_>, _me: &Seat) -> Option<Goal> {
    None
}

/// What it does this tick.
pub(crate) fn plan(_f: &Frozen<'_>, _me: &Seat, _body: &Animal, _out: &mut Vec<Out>) {}

/// The `dig` op at Commit: checked and applied whole, or refused (its stock returns).
pub(crate) fn commit_dig(_cx: &mut CommitCx<'_>, _op: &mut Op) -> Outcome {
    Outcome::Rejected(Reject::Unsupported)
}

/// The `dump` op at Commit: checked and applied whole, or refused (its stock returns).
pub(crate) fn commit_dump(_cx: &mut CommitCx<'_>, _op: &mut Op) -> Outcome {
    Outcome::Rejected(Reject::Unsupported)
}

/// The `return` op at Commit: checked and applied whole, or refused (its stock returns).
pub(crate) fn commit_return(_cx: &mut CommitCx<'_>, _op: &mut Op) -> Outcome {
    Outcome::Rejected(Reject::Unsupported)
}

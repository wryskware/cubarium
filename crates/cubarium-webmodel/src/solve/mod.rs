//! **WEB-SOLVE**: the food web's rates solved as an optimisation problem (Wrysk,
//! 2026-11-02, `design/ecology-balance.md`, "Principles of balance"; plan in
//! `runs/web-solve-2026-11-02/result.md`).
//!
//! - **Variables:** rates only, each a genome gene ([`cubarium_voxel::genome`]) boxed by its
//!   registry search interval. The rules stay as they are.
//! - **Constraints:** real-biology yardsticks as ranges on the budget lines
//!   ([`budget`]) and on the closed loop's outputs ([`web`]), charged as a penalty
//!   ([`problem`]).
//! - **Goal:** every lineage coexists over the closed-loop window and none sits near empty
//!   (the `pop_ratio`, `pop_min_ratio` and `adult_fullness` yardsticks).
//! - **Method:** CMA-ES on the unit box ([`cma`]): the laws have caps and branches, so no
//!   gradient; nothing here is linear enough for an LP to pay.
//!
//! The answer is a budget, not behaviour: a starting set for a sim fork A/B to confirm.

pub mod budget;
pub mod cma;
pub mod problem;
pub mod web;

#[cfg(test)]
mod tests;

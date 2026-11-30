//! The versioned plan beside the terrain feed. The sim hook publishes only a
//! shared pointer. A presenter rebuilds its cell instances when a changed plan
//! is actually visible, including a paused edit or a change of selection.
use std::sync::Arc;

use cubarium_gpu::wgpu_backend::render_core::{RenderCore, plan_marks::{PlanMarkCell, PlanMarkTiles}};
use cubarium_voxel_sim::colony::ColonyMarks;

/// Newest publication and selection for one installed world.
#[derive(Default)]
pub(super) struct PlanCells {
    generation: u64,
    revision: u64,
    marks: Arc<ColonyMarks>,
    highlight: Arc<[[u32; 3]]>,
    /// MODELS-WORLD: moves when the standing buildings and beacons change (drawn in any mode).
    standing: u64,
}

impl PlanCells {
    pub(super) fn install(&mut self, generation: u64) {
        *self = Self { generation, ..Default::default() };
    }

    pub(super) fn publish(&mut self, generation: u64, marks: &Arc<ColonyMarks>) {
        if generation == self.generation && self.marks.version != marks.version {
            if marks.plan_version == 0 || self.marks.plan_version != marks.plan_version {
                self.revision = self.revision.wrapping_add(1);
            }
            if self.marks.standing != marks.standing {
                self.standing = self.standing.wrapping_add(1);
            }
            self.marks = marks.clone();
        }
    }

    pub(super) fn highlight(&mut self, mut cells: Vec<[u32; 3]>) {
        cells.sort_unstable();
        cells.dedup();
        if self.highlight.as_ref() != cells {
            self.highlight = cells.into();
            self.revision = self.revision.wrapping_add(1);
        }
    }

    /// MODELS-WORLD: the newest marks when their standing buildings changed since `seen`.
    pub(super) fn standing_changed(&self, generation: u64, seen: u64) -> Option<(u64, Arc<ColonyMarks>)> {
        (self.generation == generation && self.standing != seen).then(|| (self.standing, self.marks.clone()))
    }

    pub(super) fn changed(&self, generation: u64, seen: u64) -> Option<(u64, Arc<ColonyMarks>, Arc<[[u32; 3]]>)> {
        (self.generation == generation && self.revision != seen)
            .then(|| (self.revision, self.marks.clone(), self.highlight.clone()))
    }
}

fn plan_marks(marks: &ColonyMarks) -> impl Iterator<Item = PlanMarkCell> + '_ {
    marks.plan_cells().map(|(cell, blocked)| PlanMarkCell { cell, state: u32::from(blocked) })
}

fn highlights(cells: &[[u32; 3]]) -> impl Iterator<Item = PlanMarkCell> + '_ {
    cells.iter().map(|&cell| PlanMarkCell { cell, state: PlanMarkCell::HIGHLIGHTED })
}

/// Owned by the presenter. The sim hook only exchanges publication pointers.
#[derive(Default)]
pub(super) struct PresenterPlan {
    marks: Arc<ColonyMarks>,
    highlight: Arc<[[u32; 3]]>,
    plan: Arc<PlanMarkTiles>,
    selection: Arc<PlanMarkTiles>,
}

impl PresenterPlan {
    pub(super) fn update(&mut self, marks: Arc<ColonyMarks>, highlight: Arc<[[u32; 3]]>) -> bool {
        let mut changed = false;
        if !Arc::ptr_eq(&self.marks, &marks) {
            // Stock, supplies and order metadata can change without changing a single mark.
            let new_plan = if marks.plan_version == 0 {
                !marks.plan_cells().eq(self.marks.plan_cells())
            } else { marks.plan_version != self.marks.plan_version };
            if new_plan {
                self.plan = Arc::new(plan_marks(&marks).collect());
                changed = true;
            }
            self.marks = marks;
        }
        if !Arc::ptr_eq(&self.highlight, &highlight) && self.highlight != highlight {
            self.selection = Arc::new(highlights(&highlight).collect());
            self.highlight = highlight;
            changed = true;
        }
        changed
    }

    pub(super) fn apply(&self, core: &mut RenderCore) {
        core.set_plan_tiles(self.plan.clone(), self.selection.clone());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cubarium_voxel_sim::colony::marks::{DesignationMark, GhostMark, PendingMark};

    #[test]
    fn plan_cells_combine_ghosts_orders_and_pending_with_highlight_precedence() {
        let mut marks = ColonyMarks::default();
        marks.ghosts.push(GhostMark { cell: [1; 3], building: 2, material: "wall".into(), supplied: false });
        marks.pending.push(PendingMark { cell: [2; 3], op: 3, kind: "dig".into() });
        let dig = DesignationMark { cells: vec![[2; 3], [3; 3]], id: 4, kind: "dig".into(), status: "open".into(), blocked: Some("no_access".into()), refused: false };
        marks.designations.push(DesignationMark { cells: vec![[4; 3]], status: "done".into(), ..dig.clone() });
        marks.designations.push(DesignationMark { cells: vec![[6; 3]], blocked: None, refused: true, ..dig.clone() });
        marks.designations.push(dig);
        let cells: PlanMarkTiles = plan_marks(&marks).chain(highlights(&[[3; 3], [5; 3]])).collect();
        assert_eq!((1..=6).filter_map(|i| cells.state([i; 3]).map(|s| ([i; 3], s))).collect::<Vec<_>>(), vec![
            ([1; 3], PlanMarkCell::PENDING), ([2; 3], PlanMarkCell::BLOCKED),
            ([3; 3], PlanMarkCell::HIGHLIGHTED), ([5; 3], PlanMarkCell::HIGHLIGHTED), ([6; 3], PlanMarkCell::BLOCKED),
        ]);
    }

    #[test]
    fn plan_cells_publish_unsupported_fills_and_the_digs_they_hold() {
        use cubarium_voxel::{Command, Config, Material, World};
        use cubarium_voxel_fauna::{Fauna, FaunaConfig};
        use cubarium_voxel_flora::{Flora, FloraConfig};
        use cubarium_voxel_sim::{Sim, SimConfig, colony};
        use serde_json::json;

        let mut world = World::empty(Config { width: 16, height: 8, depth: 16, ..Default::default() });
        let support = [4, 2, 4];
        world.apply(Command::SetMaterial { x: 4, y: 2, z: 4, material: Material::Rock });
        let mut sim = Sim::new(world, Flora::new(FloraConfig::default()), Fauna::new(FaunaConfig::default()),
            SimConfig { threads: 1, ..Default::default() }, None);
        let floating = [7, 5, 7];
        for (target, cells) in [("soil", vec![floating, [4, 3, 4]]), ("air", vec![support])] {
            let reply = cubarium_session::colony_edit_value(&mut sim, &json!({"colony": {
                "op": "plan", "target": target, "cells": cells
            }}));
            assert_eq!(reply["ok"], true, "{reply}");
        }
        let published = colony::marks(sim.fauna());
        let drawn: PlanMarkTiles = plan_marks(&published).collect();
        for cell in [floating, support] {
            assert_eq!(drawn.state(cell),
                Some(PlanMarkCell::BLOCKED), "blocked cell {cell:?}");
        }
    }

    #[test]
    fn plan_cells_refresh_after_a_paused_edit_and_drop_the_old_world() {
        let mut input = PlanCells::default();
        input.install(1);
        let posted = Arc::new(ColonyMarks { version: 3, ..Default::default() });
        input.publish(1, &posted);
        let (seen, marks, _) = input.changed(1, 0).unwrap();
        assert!(Arc::ptr_eq(&marks, &posted));
        input.publish(1, &posted);
        assert!(input.changed(1, seen).is_none());
        input.highlight(vec![[9; 3]]);
        assert_eq!(&*input.changed(1, seen).unwrap().2, &[[9; 3]]);
        input.install(2);
        input.publish(1, &posted);
        assert!(input.changed(2, 0).is_none());
    }
}

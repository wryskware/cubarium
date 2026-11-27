//! The versioned plan beside the terrain feed. The sim hook publishes only a
//! shared pointer. A presenter rebuilds its cell instances when a changed plan
//! is actually visible, including a paused edit or a change of selection.
use std::collections::BTreeMap;
use std::sync::Arc;

use cubarium_gpu::wgpu_backend::render_core::plan_marks::PlanMarkCell;
use cubarium_voxel_sim::colony::ColonyMarks;

/// Newest publication and selection for one installed world.
#[derive(Default)]
pub(super) struct PlanCells {
    generation: u64,
    revision: u64,
    marks: Arc<ColonyMarks>,
    highlight: Arc<[[u32; 3]]>,
}

impl PlanCells {
    pub(super) fn install(&mut self, generation: u64) {
        *self = Self { generation, ..Default::default() };
    }

    pub(super) fn publish(&mut self, generation: u64, marks: &Arc<ColonyMarks>) {
        if generation == self.generation && self.marks.version != marks.version {
            self.marks = marks.clone();
            self.revision = self.revision.wrapping_add(1);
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

    pub(super) fn changed(&self, generation: u64, seen: u64) -> Option<(u64, Arc<ColonyMarks>, Arc<[[u32; 3]]>)> {
        (self.generation == generation && self.revision != seen)
            .then(|| (self.revision, self.marks.clone(), self.highlight.clone()))
    }
}

pub(super) fn instances(marks: &ColonyMarks, highlight: &[[u32; 3]]) -> Arc<[PlanMarkCell]> {
    let mut cells = BTreeMap::new();
    for p in marks.ghosts.iter().map(|g| g.cell).chain(marks.pending.iter().map(|p| p.cell)) {
        cells.insert(p, PlanMarkCell::PENDING);
    }
    for designation in marks.designations.iter().filter(|m| m.status != "done") {
        let blocked = designation.blocked.is_some() || designation.refused;
        let state = if blocked { PlanMarkCell::BLOCKED } else { PlanMarkCell::PENDING };
        for &cell in &designation.cells {
            let old = cells.entry(cell).or_insert(state);
            *old = (*old).max(state);
        }
    }
    for &cell in &marks.blocked_cells {
        cells.insert(cell, PlanMarkCell::BLOCKED);
    }
    for &cell in highlight {
        cells.insert(cell, PlanMarkCell::HIGHLIGHTED);
    }
    cells.into_iter().map(|(cell, state)| PlanMarkCell { cell, state }).collect()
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
        let cells = instances(&marks, &[[3; 3], [5; 3]]);
        assert_eq!(cells.iter().map(|m| (m.cell, m.state)).collect::<Vec<_>>(), vec![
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
        let drawn = instances(&published, &[]);
        for cell in [floating, support] {
            assert_eq!(drawn.iter().find(|mark| mark.cell == cell).map(|mark| mark.state),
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

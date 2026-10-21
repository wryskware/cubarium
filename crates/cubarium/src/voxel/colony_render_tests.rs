//! **COLONY-T, law 9's renderer half** (`design/colony-plan-2026-10-18.md` §8, §10.9): an
//! anchored colony body has no model and is undrawn — no glyph, no figure — in the CPU grid
//! and in the GPU figure list, with or without the baked library, while a body beside it is
//! drawn as ever. Nothing here pins a cell count or a colour.
//!
//! Wiring (C1 wires it with the renderer skips; nothing is wired yet), in `figure.rs` beside
//! `rider_tests`:
//!
//! ```ignore
//! #[cfg(test)]
//! #[path = "colony_render_tests.rs"]
//! mod colony_render_tests;
//! ```
//!
//! Assumes C1's `Founder::Colony`, `cubarium_voxel_fauna::Anchor { host: LarvaHost }` and
//! `Animal::anchor`.

use std::path::Path;

use cubarium_voxel::{Command as WorldCommand, Config as WorldConfig, Material, World};
use cubarium_voxel_fauna::larva::LarvaHost;
use cubarium_voxel_fauna::{Anchor, Command, Fauna, FaunaConfig, StartingStores};

use super::*;

fn library() -> ModelLibrary {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/voxel-models");
    ModelLibrary::load(&root, 0.125).expect("the baked library")
}

/// A frondgrazer on a soil plain and, beside it, a colony body anchored to a (notional)
/// vaulttree host up in the air: the pair in id order.
fn grazer_and_colony() -> (World, Fauna, [Animal; 2]) {
    let c = WorldConfig { width: 24, height: 16, depth: 12, voxel_m: 0.125, ..WorldConfig::default() };
    let mut w = World::empty(c.clone());
    for z in 0..c.depth {
        for x in 0..i64::from(c.width) {
            w.apply(WorldCommand::SetMaterial { x, y: 0, z, material: Material::Soil });
        }
    }
    let mut fauna = Fauna::new(FaunaConfig::placeholder());
    assert!(fauna.apply(
        &w,
        Command::IntroduceFounder { x: 8, z: 6, founder: Founder::Browser, stores: StartingStores::FULL, heading_rad: 0.3 }
    ));
    let grazer = *fauna.view().animals.last().expect("introduced");
    let mut colony = grazer;
    colony.id = grazer.id + 1;
    colony.founder = Some(Founder::Colony);
    colony.anchor = Some(Anchor { host: LarvaHost::Stand(1) });
    colony.body = fauna.view().config.founder(Founder::Colony).core.body_min * 20.0;
    colony.pose.x += 1.0;
    colony.pose.y_m = 1.0;
    colony.site.x += 8;
    (w, fauna, [grazer, colony])
}

/// The CPU grid's cells for each of the pair, `(grazer, colony)`.
fn grid_cells(lib: Option<&ModelLibrary>) -> (usize, usize) {
    let (w, fauna, pair) = grazer_and_colony();
    let view = w.view();
    let fv = FaunaView { animals: &pair, ..fauna.view() };
    let c = view.config;
    let mut grid = Animals::empty(c.width, c.height, c.depth);
    match lib {
        Some(lib) => grid.rebuild_with(&view, Some(fv), lib),
        None => grid.rebuild(&view, Some(fv)),
    }
    assert!(grid.owned_cells().iter().all(|(_, id)| *id != pair[1].id), "no grid cell is the colony's");
    (grid.cells_of(pair[0].id).len(), grid.cells_of(pair[1].id).len())
}

/// The figure list's entries for each of the pair, `(grazer, colony)`.
fn figures(lib: Option<&ModelLibrary>) -> (usize, usize) {
    let (w, fauna, pair) = grazer_and_colony();
    let view = w.view();
    let fv = FaunaView { animals: &pair, ..fauna.view() };
    let c = view.config;
    let grid = Animals::empty(c.width, c.height, c.depth);
    let mut models = FigureModels::default();
    let mut out = Vec::new();
    specs(&grid, &view, fv, lib, &Default::default(), &mut models, &mut out);
    let count = |id: u64| out.iter().filter(|s| s.key.0 == id).count();
    (count(pair[0].id), count(pair[1].id))
}

#[test]
fn an_undrawn_colony_body_produces_no_glyph_and_no_figure() {
    let lib = library();
    for (name, l) in [("no library", None), ("the baked library", Some(&lib))] {
        let (grazer, colony) = grid_cells(l);
        assert!(grazer > 0, "{name}: fixture: the grazer beside it is drawn in the grid");
        assert_eq!(colony, 0, "{name}: the colony stamps no grid cell (no interim glyph)");
        let (grazer, colony) = figures(l);
        assert!(grazer > 0, "{name}: fixture: the grazer beside it has a figure");
        assert_eq!(colony, 0, "{name}: the colony has no figure (no glyph spec)");
    }
}

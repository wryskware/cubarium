//! SEED-MARKS: a seed mark draws on bare ground only (Wrysk 2026-12-02, design/direction.md
//! "No seed marks on ground cover"). A face ground cover holds draws no mark, whether the
//! cover lives as a carpet stand (or a tuft merged into the stand list) or as the field's
//! cell; grazed to stubble the cover still draws and still hides it (SEED-MARKS, 2026-12-04:
//! "if the cover on a face draws anything, the mark is hidden"); gone, the mark comes back. Checked through the full rebuild,
//! the change-only rebuild and the legacy surface marks the Godot feed reads.
#![forbid(unsafe_code)]

use super::*;
use cubarium_voxel::{Command as VoxelCommand, Config, Material, World};
use cubarium_voxel_flora::groundcover::drawn_stand;
use cubarium_voxel_flora::{CoverStock, FieldCell, Flora, FloraConfig, Ground, GroundCover, SeedCohort, Stand};

const TICK: u64 = 100;

/// Soil rows 0..=2: ground sites at `y = 2`, marks at `y = 3`.
fn world() -> World {
    let mut world = World::empty(Config { width: 8, height: 8, depth: 4, ..Config::default() });
    for z in 0..4 {
        for x in 0..8 {
            for y in 0..=2 {
                world.apply(VoxelCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    world
}

fn site(x: u32) -> Site {
    Site { x, y: 2, z: 1 }
}

/// A springturf seed that landed this tick: a qualifying bank, its mark recent.
fn seeded(at: Site) -> Ground {
    let mut g = Ground::new(at, 0.1);
    g.seeds = vec![SeedCohort { species: Species::Springturf, organic: 0.01, mineral: 0.0, bin_start_tick: 0 }];
    g.last_landing = Some((Species::Springturf, TICK));
    g
}

fn turf(cover: f64, foliage: f64) -> CoverStock {
    CoverStock {
        species: Species::Springturf,
        cover,
        wood: 0.5 * cover,
        foliage,
        reserve: 0.0,
        mineral: 0.0,
        aeration_stress: 0.0,
        cured: false,
        dry_s: 0.0,
        defence: 0.0,
        light: 0.0,
        moisture: 1.0,
        water_m3: 0.0,
        parcel: 0.0,
    }
}

/// A field laid by hand, loaded as a save is (its cells are saved compact).
fn field(cells: Vec<FieldCell>) -> GroundCover {
    let cells = cubarium_voxel::statecodec::compact::encode(&cells);
    serde_json::from_value(serde_json::json!({ "cells": cells })).expect("a field")
}

/// The carpet stand a stock draws as (the tuft the snapshot merges in, or a stand-lane turf).
fn carpet_stand(cfg: &FloraConfig, at: Site, stock: CoverStock) -> Stand {
    let cell = FieldCell { site: at, faces: 1, stocks: vec![stock] };
    let mut st = drawn_stand(cfg, &cell, &stock);
    st.id = 7;
    st.place = cubarium_voxel_flora::FaceLayer::Plant;
    st
}

/// How the face over `at` is held: nothing, a carpet stand, or a field cell.
enum Cover {
    Bare,
    Stand(CoverStock),
    Field(CoverStock),
}

struct Rig {
    world: World,
    flora: Flora,
    cfg: FloraConfig,
    /// The covered site (x 2) and a bare one beside it (x 5), both seeded.
    ground: Vec<Ground>,
    full: Stands,
    change: Stands,
}

impl Rig {
    fn new() -> Rig {
        let cfg = FloraConfig::default();
        let mut change = Stands::empty(0, 0, 0);
        change.set_marks_only(true);
        change.set_incremental(true);
        let mut full = Stands::empty(0, 0, 0);
        full.set_marks_only(true);
        Rig { world: world(), flora: Flora::new(cfg.clone()), cfg, ground: vec![seeded(site(2)), seeded(site(5))], full, change }
    }

    /// Draw one version with `cover` on site 2 (the change-only pass told site 2 moved, as the
    /// encoder lists the face of a listed stand) and return, for sites 2 and 5, whether each
    /// pass drew a seed mark and whether the surface marks name one.
    fn draw(&mut self, cover: &Cover) -> [[bool; 3]; 2] {
        let stands: Vec<Stand> = match cover {
            Cover::Stand(s) => vec![carpet_stand(&self.cfg, site(2), *s)],
            _ => Vec::new(),
        };
        let f = match cover {
            Cover::Field(s) => field(vec![FieldCell { site: site(2), faces: 1, stocks: vec![*s] }]),
            _ => field(Vec::new()),
        };
        let fv = FloraView { ground: &self.ground, stands: &stands, field: &f, tick: TICK, config: &self.cfg, ..self.flora.view() };
        let view = self.world.view();
        self.full.rebuild(&view, fv);
        self.change.rebuild_marks(&view, fv, Some(&[site(2)]));
        let mark = |s: &Stands, at: Site| matches!(s.at(i64::from(at.x), i64::from(at.y) + 1, at.z), Part::Sprout(_));
        let surface = |at: Site| cubarium_session::view_state::ground_marks(fv.ground_at(at).unwrap(), &fv)[3] != 0;
        [site(2), site(5)].map(|at| [mark(&self.full, at), mark(&self.change, at), surface(at)])
    }
}

const SHOWN: [bool; 3] = [true; 3];
const HIDDEN: [bool; 3] = [false; 3];

#[test]
fn a_qualifying_bank_on_bare_ground_draws_its_mark() {
    let mut r = Rig::new();
    assert_eq!(r.draw(&Cover::Bare), [SHOWN, SHOWN], "[full, change-only, surface] at sites 2 and 5");
}

#[test]
fn a_carpet_stand_on_the_face_hides_the_mark_and_death_brings_it_back() {
    let mut r = Rig::new();
    assert_eq!(r.draw(&Cover::Bare), [SHOWN, SHOWN]);
    assert_eq!(r.draw(&Cover::Stand(turf(0.8, 0.4))), [HIDDEN, SHOWN], "turf on site 2 only");
    assert_eq!(r.draw(&Cover::Stand(turf(0.8, 0.0))), [HIDDEN, SHOWN], "grazed to bare stems: still drawn");
    assert_eq!(r.draw(&Cover::Stand(turf(0.8, 0.4))), [HIDDEN, SHOWN], "grown back");
    assert_eq!(r.draw(&Cover::Bare), [SHOWN, SHOWN], "the stand dead and gone");
}

#[test]
fn a_field_cell_with_cover_hides_the_mark_and_death_brings_it_back() {
    let mut r = Rig::new();
    assert_eq!(r.draw(&Cover::Bare), [SHOWN, SHOWN]);
    // A thin cover still counts: the face is grass, even where no tuft happens to stand.
    assert_eq!(r.draw(&Cover::Field(turf(0.05, 0.02))), [HIDDEN, SHOWN], "turf cover on site 2 only");
    assert_eq!(r.draw(&Cover::Field(turf(0.8, 0.0))), [HIDDEN, SHOWN], "grazed to stubble: still drawn");
    assert_eq!(r.draw(&Cover::Field(turf(0.8, 0.4))), [HIDDEN, SHOWN], "grown back");
    assert_eq!(r.draw(&Cover::Bare), [SHOWN, SHOWN], "the cover dead and its cell gone");
}

#[test]
fn a_stand_that_is_not_ground_cover_leaves_the_mark() {
    let r = Rig::new();
    let cfg = r.cfg.clone();
    assert!(!cfg.species(Species::Vaulttree).ground_cover, "fixture: a tree is not ground cover");
    let mut tree = carpet_stand(&cfg, site(2), turf(0.8, 0.4));
    tree.species = Species::Vaulttree;
    let ground = r.ground.clone();
    let empty = field(Vec::new());
    let fv = FloraView { ground: &ground, stands: std::slice::from_ref(&tree), field: &empty, tick: TICK, config: &cfg, ..r.flora.view() };
    assert!(!fv.ground_covered(site(2)));
    assert_eq!(fv.seed_mark_shown(&ground[0]), Some(Species::Springturf));
}

#[test]
fn a_field_stock_with_no_tissue_or_no_cover_draws_nothing_and_leaves_the_mark() {
    let mut r = Rig::new();
    let mut dead = turf(0.8, 0.0);
    dead.wood = 0.0;
    assert_eq!(r.draw(&Cover::Field(dead)), [SHOWN, SHOWN], "no base tissue");
    assert_eq!(r.draw(&Cover::Field(turf(0.0, 0.0))), [SHOWN, SHOWN], "no cover");
}

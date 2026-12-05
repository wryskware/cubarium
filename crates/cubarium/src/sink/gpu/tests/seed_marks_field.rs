//! SEED-MARKS on the app's path: a seed mark draws on bare ground only (Wrysk 2026-12-03,
//! design/direction.md "No seed marks on ground cover"). The field reaches the renderer as
//! tufts among the stands and its view has no field, so these go through the snapshot
//! copier (both fills) into the encoder's mark pass, with `[render.meadow] cover_looks` off
//! and on: a face the field grows cover on draws no mark whether or not a tuft stands
//! there, a bare face draws its mark, cover arriving hides it and cover leaving brings it
//! back. A hand-built plot with the repository's baked models; no device.
#![forbid(unsafe_code)]

use super::super::feed::{FieldFeed, shared_pool};
use super::super::snapshot::{PackSnapshot, SnapshotCopier};
use super::*;
use crate::voxel::stand::Part;
use cubarium_voxel::{Command, Config, Material, World};
use cubarium_voxel_fauna::{Fauna, FaunaConfig};
use cubarium_voxel_flora::{CoverStock, FieldCell, Flora, FloraConfig, GroundCover, Ground, SeedCohort};

/// The soil's top row: ground sites sit on it, marks one above.
const TOP: u32 = 2;
/// The covered site's column and the bare one's.
const COVERED: u32 = 3;
const BARE: u32 = 9;

fn world() -> World {
    let c = Config { width: 16, height: 10, depth: 4, ..Config::default() };
    let mut w = World::empty(c.clone());
    for z in 0..c.depth {
        for x in 0..i64::from(c.width) {
            for y in 0..=TOP {
                w.apply(Command::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    w
}

fn site(x: u32) -> Site {
    Site { x, y: TOP, z: 1 }
}

/// A springturf seed that landed at tick 0: its mark shows (the default recent window is
/// far longer than these few ticks).
fn seeded(at: Site) -> Ground {
    let mut g = Ground::new(at, 0.1);
    g.seeds = vec![SeedCohort { species: Species::Springturf, organic: 0.01, mineral: 0.0, bin_start_tick: 0 }];
    g.last_landing = Some((Species::Springturf, 0));
    g
}

/// Springturf at `cover` of the face, with base tissue and `foliage` of it.
fn turf(cover: f64, foliage: f64) -> CoverStock {
    CoverStock {
        species: Species::Springturf, cover, wood: 0.5 * cover, foliage, reserve: 0.0, mineral: 0.0, aeration_stress: 0.0,
        cured: false, dry_s: 0.0, defence: 0.0, light: 0.0, moisture: 1.0, water_m3: 0.0, parcel: 0.0,
    }
}

/// A field with `stock` on the covered site (none: an empty field), loaded as a save is.
fn field(stock: Option<CoverStock>) -> GroundCover {
    let cells: Vec<FieldCell> = stock.into_iter().map(|s| FieldCell { site: site(COVERED), faces: 1, stocks: vec![s] }).collect();
    let cells = cubarium_voxel::statecodec::compact::encode(&cells);
    serde_json::from_value(serde_json::json!({ "cells": cells })).expect("a field")
}

fn encoder(w: &World, cover_looks: bool) -> Encoder {
    let mut cfg = VoxelConfig {
        sim: cubarium_session::SimParams { world: w.config().clone(), ..Default::default() },
        lighting: Lighting::Lit,
        ..VoxelConfig::default()
    };
    cfg.render.meadow.cover_looks = cover_looks;
    let lib = Arc::new(ModelLibrary::load(&crate::manifest_dir().join("../../assets/voxel-models"), w.config().voxel_m).unwrap());
    Encoder::new(&cfg, lib).unwrap()
}

/// The app's chain for one switch state: copier (with the switch) into the encoder.
struct Rig {
    world: World,
    flora: Flora,
    fauna: Fauna,
    ground: Vec<Ground>,
    copier: SnapshotCopier,
    feed: FieldFeed,
    snap: PackSnapshot,
    enc: Encoder,
    /// The hosted app's fill (`fill_scene`) or the sink's (`fill`).
    scene: bool,
    tick: u64,
}

impl Rig {
    fn new(cover_looks: bool, scene: bool) -> Rig {
        let world = world();
        let mut copier = SnapshotCopier::new(1);
        copier.set_cover_looks(cover_looks);
        let enc = encoder(&world, cover_looks);
        Rig {
            flora: Flora::new(FloraConfig { step_every: 10, ..FloraConfig::default() }),
            fauna: Fauna::new(FaunaConfig::default()),
            ground: vec![seeded(site(COVERED)), seeded(site(BARE))],
            copier,
            feed: FieldFeed::new(shared_pool()),
            snap: PackSnapshot::default(),
            enc,
            world,
            scene,
            tick: 0,
        }
    }

    /// One plant step later, the field `f` and `stands`: whether the covered site and the
    /// bare site each draw their seed mark.
    fn draw(&mut self, f: &GroundCover, stands: &[Stand]) -> [bool; 2] {
        self.tick += 10;
        let fv = FloraView { field: f, stands, ground: &self.ground, tick: self.tick, ..self.flora.view() };
        let view = self.world.view();
        if self.scene {
            self.copier.fill_scene(&view, fv, self.fauna.view(), &mut self.feed, &mut self.snap);
        } else {
            self.copier.fill(&view, fv, self.fauna.view(), &mut self.snap);
        }
        self.enc.encode_snapshot(&mut self.snap, self.tick as f64 / 20.0);
        [COVERED, BARE].map(|x| matches!(self.enc.stands.at(i64::from(x), i64::from(TOP) + 1, 1), Part::Sprout(_)))
    }
}

const BOTH: [bool; 2] = [true, true];
const BARE_ONLY: [bool; 2] = [false, true];

/// Every switch state and both fills.
fn rigs() -> Vec<(String, Rig)> {
    let mut out = Vec::new();
    for looks in [false, true] {
        for scene in [true, false] {
            out.push((format!("cover_looks {looks}, {}", if scene { "fill_scene" } else { "fill" }), Rig::new(looks, scene)));
        }
    }
    out
}

#[test]
fn field_cover_hides_the_mark_on_its_face_and_leaving_brings_it_back() {
    for (what, mut r) in rigs() {
        assert_eq!(r.draw(&field(None), &[]), BOTH, "{what}: no cover anywhere");
        // Full cover, then a thin one: the face is grass whether or not a tuft stands on it.
        assert_eq!(r.draw(&field(Some(turf(1.0, 0.4))), &[]), BARE_ONLY, "{what}: cover arrived");
        assert_eq!(r.draw(&field(Some(turf(0.02, 0.01))), &[]), BARE_ONLY, "{what}: thin cover");
        // Grazed to its stubble the cover still draws (the looks draw stubble, the tufts stems).
        assert_eq!(r.draw(&field(Some(turf(0.8, 0.0))), &[]), BARE_ONLY, "{what}: grazed");
        assert_eq!(r.draw(&field(None), &[]), BOTH, "{what}: the cover gone, its mark back");
        assert_eq!(r.draw(&field(Some(turf(0.6, 0.3))), &[]), BARE_ONLY, "{what}: cover back");
    }
}

#[test]
fn a_cover_species_stand_hides_the_mark_on_its_face() {
    for (what, mut r) in rigs() {
        let cfg = r.flora.config().clone();
        let cell = FieldCell { site: site(COVERED), faces: 1, stocks: vec![turf(1.0, 0.4)] };
        let mut st = cubarium_voxel_flora::groundcover::drawn_stand(&cfg, &cell, &cell.stocks[0]);
        st.id = 7;
        st.place = cubarium_voxel_flora::FaceLayer::Plant;
        let empty = field(None);
        assert_eq!(r.draw(&empty, &[]), BOTH, "{what}: bare");
        assert_eq!(r.draw(&empty, std::slice::from_ref(&st)), BARE_ONLY, "{what}: a springturf stand");
        st.foliage = 0.0;
        assert_eq!(r.draw(&empty, std::slice::from_ref(&st)), BARE_ONLY, "{what}: the stand grazed bare");
        assert_eq!(r.draw(&empty, &[]), BOTH, "{what}: the stand gone");
    }
}

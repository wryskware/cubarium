//! **DOOR-ROUTE, independent test pass** (`design/colony-p1-plan-2026-10-21.md` §2.6.1–2,
//! the DOOR-ROUTE row): a door is solid to every lineage but the colonist's, which passes it by
//! one predicate shared by its routes and its motor. These checks sit beside the implementer's
//! (`door_route_tests.rs`) and aim at what those leave out:
//!
//! - the **first** door in a world that never held one, on graphs warmed while it had none, and
//!   that door removed again; the world saved and loaded with a door in it;
//! - a doorway **across the ring's seam** (`x = W − 1 | 0`);
//! - a door in a doorway **lower than the colonist** (1 and 2 cells; the colonist is 8 cells
//!   tall at 0.125 m), which the open reading must not make passable;
//! - a body **standing in the doorway when the door is set** over it;
//! - the lineage-free tools (`FaunaConfig::walking_graph`, `RouteMap::for_founder`) reading a
//!   door solid, `RouteMap::for_lineage` reading it as the lineage does.
//!
//! Every expectation comes from the fixture's geometry: two halves of a soil plain joined only
//! through one doorway (a second wall is shut), so whether a graph joins them, and whether a body
//! crosses, follows from the doorway's material and size alone. The route oracle is the
//! monolithic build on the lineage's reading (`RouteTerrain::oracle_for_walking`). No tuned
//! number is pinned; body sizes are read off the config and only used to size the fixture.

use super::predation_fixture::drive;
use crate::{Activity, Fauna, FaunaConfig, Founder, Pose, RouteExport, RouteGraph, RouteMap, RouteTerrain, StartingStores};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::{Flora, FloraConfig, Site};

const COL: Founder = Founder::Colonist;
const VH: Founder = Founder::Chorister;
/// The ground's top layer.
const G: u32 = 1;
/// Heading toward −x (`Pose`'s convention: heading −π/2 moves along −x).
const WEST: f64 = -std::f64::consts::FRAC_PI_2;

/// A plain cut by a wall with a doorway (`door_xs`, one cell or more thick) and a shut wall
/// (`shut_x`), every wall full height.
#[derive(Clone)]
struct Plain {
    w: u32,
    d: u32,
    h: u32,
    v: f64,
    door_xs: Vec<u32>,
    shut_x: u32,
    door_z: std::ops::Range<u32>,
    /// The doorway's rows `G + 1..=door_top`; the wall closes it above.
    door_top: u32,
    /// One face on each half, away from the walls.
    a: Site,
    b: Site,
}

impl Plain {
    /// The implementer's proportions at 0.25 m (a Veilhound fits the doorway), its walls at
    /// `door_xs` and `shut_x`.
    fn wide(door_xs: Vec<u32>, shut_x: u32, a_x: u32, b_x: u32) -> Plain {
        Plain { w: 48, d: 12, h: 12, v: 0.25, door_xs, shut_x, door_z: 3..9, door_top: 7, a: Site { x: a_x, y: G, z: 6 }, b: Site { x: b_x, y: G, z: 6 } }
    }

    fn set(world: &mut World, x: u32, y: u32, z: u32, m: Material) {
        world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: m });
    }

    fn world(&self, doorway: Material) -> World {
        let mut world = World::empty(VoxelConfig { width: self.w, height: self.h, depth: self.d, voxel_m: self.v, seed: 11, ..VoxelConfig::default() });
        for z in 0..self.d {
            for x in 0..self.w {
                Self::set(&mut world, x, 0, z, Material::Bedrock);
                Self::set(&mut world, x, G, z, Material::Soil);
            }
            for y in G + 1..self.h {
                for &x in &self.door_xs {
                    let m = if self.door_z.contains(&z) && y <= self.door_top { doorway } else { Material::StoneWall };
                    Self::set(&mut world, x, y, z, m);
                }
                Self::set(&mut world, self.shut_x, y, z, Material::StoneWall);
            }
        }
        world.step_with(1);
        world
    }

    fn set_doorway(&self, world: &mut World, m: Material) {
        for &x in &self.door_xs {
            for z in self.door_z.clone() {
                for y in G + 1..=self.door_top {
                    Self::set(world, x, y, z, m);
                }
            }
        }
    }

    /// The doorway's floor at its middle row, in its first wall column.
    fn doorstep(&self) -> Site {
        Site { x: self.door_xs[0], y: G, z: (self.door_z.start + self.door_z.end) / 2 }
    }

    fn joined(&self, g: &RouteGraph) -> bool {
        match (g.component_of(self.a), g.component_of(self.b)) {
            (Some(p), Some(q)) => p == q,
            other => panic!("both halves' faces are nodes ({other:?})"),
        }
    }

    fn map_joined(&self, m: &RouteMap) -> bool {
        match (m.component_of(self.a), m.component_of(self.b)) {
            (Some(p), Some(q)) => p == q,
            other => panic!("both halves' faces are standable ({other:?})"),
        }
    }
}

fn config() -> FaunaConfig {
    let mut c = FaunaConfig::default();
    for f in Founder::ALL {
        c.founders[f.index()].active = Activity::Always;
    }
    c
}

/// The colonist, the Veilhound and a walker that does not climb.
const WHO: [Founder; 3] = [COL, VH, Founder::Browser];

/// Lineage `f`'s graph by the monolithic build on the reading it is owed: doors void for the
/// colonist, solid for everyone else.
fn oracle(c: &FaunaConfig, world: &World, f: Founder) -> RouteGraph {
    let view = world.view();
    let lv = if f == COL { view.doors_open() } else { view };
    let t = RouteTerrain::oracle_for_walking(&lv, c.founder(f), c.route_clearance_m, c.route_line_clearance_m);
    let mut keep = Vec::new();
    t.wadeable(&view, &mut keep);
    t.graph(&keep)
}

/// Whether a lineage passes a doorway of material `m` that is big enough for it.
fn passes(m: Material, f: Founder) -> bool {
    m == Material::Air || (m == Material::Door && f == COL)
}

/// Carry two warmed route caches (one by one, and batched under PATH-EXPORT's own check)
/// through `edits` of the doorway, asserting each lineage's graph against the oracle and the
/// join against `passes`.
fn follow_edits(c: &FaunaConfig, plain: &Plain, world: &mut World, edits: &[Material]) -> (Fauna, Fauna) {
    let mut one = Fauna::new(c.clone());
    one.set_route_export(RouteExport::Local);
    let mut batch = Fauna::new(c.clone());
    batch.set_route_export(RouteExport::Check);
    batch.pool_threads = 4;
    for (k, &m) in edits.iter().enumerate() {
        if k > 0 {
            plain.set_doorway(world, m);
        }
        let view = world.view();
        one.tick += 1;
        batch.tick += 1;
        batch.warm_routes(&view, &WHO);
        for f in WHO {
            let want = oracle(c, world, f);
            for (name, got) in [("one by one", one.routes(&view, f)), ("batched", batch.routes(&view, f))] {
                if let Some(why) = got.differs_from(&want) {
                    panic!("step {k} doorway {m:?}: {f:?}'s graph ({name}) differs from the oracle's: {why}");
                }
            }
            assert_eq!(plain.joined(&want), passes(m, f), "step {k} doorway {m:?}: {f:?}'s graph joins the halves exactly when it passes");
        }
    }
    (one, batch)
}

/// **The first door in a world that never held one** reaches graphs warmed while it held
/// none (the door-open column bits start then), the door taken away again leaves every graph
/// as it was with no door, and a door replaced by a wall shuts the colonist out too. A saved
/// and loaded world with a door reads the same graphs as the world it was saved from.
#[test]
fn the_first_door_reaches_graphs_warmed_on_a_door_free_world() {
    let c = config();
    let plain = Plain::wide(vec![16], 36, 6, 26);
    let mut world = plain.world(Material::Air);
    assert!(!world.view().may_hold_doors(), "the fixture starts door-free");
    let before: Vec<RouteGraph> = WHO.iter().map(|&f| oracle(&c, &world, f)).collect();
    let (mut one, _) = follow_edits(&c, &plain, &mut world, &[Material::Air, Material::Door, Material::Air]);
    // Back to air: every lineage's graph is the door-free one, and the colonist's reading
    // is the world's again.
    let view = world.view();
    for z in 0..plain.d {
        for x in 0..plain.w {
            for y in 0..plain.h {
                let xi = i64::from(x);
                assert_eq!(view.doors_open().is_solid(xi, y, z), view.is_solid(xi, y, z), "door gone: ({x}, {y}, {z}) reads alike");
            }
        }
    }
    for (k, &f) in WHO.iter().enumerate() {
        assert!(one.routes(&view, f).differs_from(&before[k]).is_none(), "{f:?}'s graph is the door-free graph once the door is gone");
    }
    // Door, then wall, and a load with a door in it.
    let mut world2 = plain.world(Material::Air);
    follow_edits(&c, &plain, &mut world2, &[Material::Air, Material::Door, Material::StoneWall]);
    let mut world3 = plain.world(Material::Air);
    plain.set_doorway(&mut world3, Material::Door);
    let loaded = World::load(&world3.save()).expect("loads");
    let mut fresh = Fauna::new(c.clone());
    for f in WHO {
        let got = fresh.routes(&loaded.view(), f);
        assert!(got.differs_from(&oracle(&c, &world3, f)).is_none(), "loaded with a door: {f:?}'s graph is the saved world's");
        assert_eq!(plain.joined(&got), f == COL, "loaded with a door: {f:?} joins the halves exactly when it passes doors");
    }
}

/// `ticks` of the ground motor for lineage `f`'s adult from `pose` holding full forward:
/// the poses.
fn walk(c: &FaunaConfig, world: &World, f: Founder, pose: Pose, ticks: u32) -> Vec<Pose> {
    let view = world.view();
    let phys = c.founder(f);
    let body = phys.adult_body();
    let man = c.manifest(f);
    let v = view.config.voxel_m;
    let mut pose = pose;
    let mut y = G;
    (0..ticks)
        .map(|_| {
            crate::body::resolve_motion(&view, &mut pose, &mut y, &man, &body, phys.wade_depth_m(&body), phys.step_limits(v), c.life.wall_friction, crate::Actions { forward: 1.0, turn: 0.0, feed: 0.0 });
            pose
        })
        .collect()
}

/// **A doorway across the ring's seam** (a two-cell wall at `x = W − 1` and `x = 0`): every
/// warmed graph follows Air → Door → Air there as the oracle does, the colonist's joins the
/// halves through the door and the Veilhound's does not, and held forward at it from `x = 1`
/// the colonist's body crosses the seam into the far half and the Veilhound's stops.
#[test]
fn a_door_across_the_seam_passes_the_colonist_alone() {
    let c = config();
    let plain = Plain::wide(vec![47, 0], 24, 12, 36);
    let mut world = plain.world(Material::Air);
    follow_edits(&c, &plain, &mut world, &[Material::Air, Material::Door, Material::Air, Material::Door]);
    let ring = f64::from(plain.w) * plain.v;
    // The far half: west of the seam wall, east of the shut wall.
    let far = |p: &Pose| {
        let x = p.x.rem_euclid(ring);
        x > f64::from(plain.shut_x + 1) * plain.v && x < f64::from(plain.w - 1) * plain.v
    };
    for m in [Material::Air, Material::Door] {
        let world = plain.world(m);
        for f in [COL, VH] {
            let r = c.founder(f).adult_body().footprint_radius();
            let start = Pose { x: f64::from(1) * plain.v + r + 0.6, z: 6.0 * plain.v, heading_rad: WEST, y_m: 0.0 };
            let track = walk(&c, &world, f, start, 300);
            assert_eq!(track.iter().any(far), passes(m, f), "seam doorway {m:?}: {f:?}'s body crosses into the far half exactly when it passes (last {:?})", track.last());
        }
    }
}

/// **A door lower than the colonist does not pass it**: at 0.125 m, a doorway one or two cells
/// high holding a door (wall above) leaves the colonist's graph split and its body on its own
/// side; a door as tall as the plain's open air joins and passes it. (The open reading makes the
/// door cells void, never the wall over them.)
#[test]
fn a_door_lower_than_the_colonist_does_not_let_it_through() {
    let c = config();
    let v = 0.125;
    let body = c.founder(COL).adult_body();
    let (room, r) = (body.headroom_voxels(v), body.footprint_radius());
    let route_r = r.max(c.route_clearance_m);
    assert!(room > 2, "fixture: the colonist is taller than a two-cell doorway ({room} cells)");
    let h = G + room + 4;
    let d = (2.0 * route_r / v).ceil() as u32 + 10;
    let door_z = 3..d - 3;
    assert!(f64::from(door_z.end - door_z.start) * v > 2.0 * route_r + 2.0 * v, "fixture: the doorway is wide enough for the colonist's route disc");
    let mid = d / 2;
    for (top, open) in [(G + 1, false), (G + 2, false), (h - 2, true)] {
        let plain = Plain { w: 64, d, h, v, door_xs: vec![20], shut_x: 48, door_z: door_z.clone(), door_top: top, a: Site { x: 8, y: G, z: mid }, b: Site { x: 34, y: G, z: mid } };
        let world = plain.world(Material::Door);
        let mut fauna = Fauna::new(c.clone());
        let got = fauna.routes(&world.view(), COL);
        assert!(got.differs_from(&oracle(&c, &world, COL)).is_none(), "door {} high: the colonist's graph is the oracle's", top - G);
        assert_eq!(plain.joined(&got), open, "door {} high: the colonist's graph joins the halves exactly when it fits", top - G);
        let start = Pose { x: f64::from(plain.door_xs[0] + 1) * v + r + 0.3, z: (f64::from(mid) + 0.5) * v, heading_rad: WEST, y_m: 0.0 };
        let track = walk(&c, &world, COL, start, 300);
        let crossed = track.iter().any(|p| p.x < f64::from(plain.door_xs[0]) * v);
        assert_eq!(crossed, open, "door {} high: the colonist's body crosses exactly when it fits (last {:?})", top - G, track.last());
    }
}

/// Place `f` on `site` facing west and hold it still (a scripted controller).
fn place(fauna: &mut Fauna, world: &World, f: Founder, site: Site, v: f64) -> u64 {
    assert!(fauna.apply(world, crate::Command::IntroduceFounderOnFace { site, founder: f, stores: StartingStores::FULL, heading_rad: WEST }), "{f:?} placed on {site:?}");
    let id = fauna.animals().last().expect("placed").id;
    {
        let mut a = fauna.body_mut(id);
        a.pose = Pose { x: (f64::from(site.x) + 0.5) * v, z: (f64::from(site.z) + 0.5) * v, heading_rad: WEST, y_m: 0.0 };
    }
    drive(fauna, id, 0.0, false);
    id
}

/// **A colonist standing in an open doorway when a door is set over it stays**: it is still in
/// the world on the doorway's floor after the door goes in, after a save and load of the world
/// and the fauna, and walks out the far side when driven.
#[test]
fn a_colonist_in_the_doorway_when_the_door_is_set_stays_and_walks_on() {
    let c = config();
    let plain = Plain::wide(vec![16], 36, 6, 26);
    let mut world = plain.world(Material::Air);
    let step = plain.doorstep();
    let mut fauna = Fauna::new(c.clone());
    let id = place(&mut fauna, &world, COL, step, plain.v);
    let mut flora = Flora::new(FloraConfig::default());
    fauna.step_with(&world, &mut flora, 1);
    plain.set_doorway(&mut world, Material::Door);
    for _ in 0..5 {
        fauna.step_with(&world, &mut flora, 1);
    }
    let a = *fauna.view().animal(id).expect("the colonist is still in the world after the door went in");
    assert_eq!((a.site.x, a.site.y), (step.x, step.y), "it stands on the doorway's floor");
    let world = World::load(&world.save()).expect("world loads");
    let mut fauna = Fauna::load(&fauna.save()).expect("fauna loads");
    drive(&mut fauna, id, 0.0, false);
    fauna.step_with(&world, &mut flora, 1);
    assert!(fauna.view().animal(id).is_some(), "after a save and load it is still in the doorway");
    drive(&mut fauna, id, 1.0, false);
    let mut out = false;
    for _ in 0..200 {
        fauna.step_with(&world, &mut flora, 1);
        let Some(a) = fauna.view().animal(id).copied() else { panic!("the colonist left the world walking out of the doorway") };
        if a.pose.x < f64::from(step.x - 2) * plain.v {
            out = true;
            break;
        }
    }
    assert!(out, "driven west it walks out of the doorway on the door's far side");
}

/// **A wild body standing in an open doorway when a door is set over it** is neither left
/// inside the door nor dropped from the world. The plan (§2.6.2) has the builder wait while an
/// animal's body is in the cell (`Occupied`); this checks the raw terrain edit main offers.
#[test]
#[ignore = "DEFECT (gap, builder-side, not DOOR-ROUTE): a raw door edit over a Veilhound standing in a doorway drops it from the world (step 1: its face lost its support), as a wall would; §2.6.2's Occupied wait belongs to the builder (J-DIG-BUILD) and is not on main"]
fn a_hound_in_the_doorway_when_the_door_is_set_is_not_sealed_or_lost() {
    let c = config();
    let plain = Plain::wide(vec![16], 36, 6, 26);
    let mut world = plain.world(Material::Air);
    let mut fauna = Fauna::new(c.clone());
    let id = place(&mut fauna, &world, VH, plain.doorstep(), plain.v);
    let mut flora = Flora::new(FloraConfig::default());
    fauna.step_with(&world, &mut flora, 1);
    plain.set_doorway(&mut world, Material::Door);
    for _ in 0..5 {
        fauna.step_with(&world, &mut flora, 1);
    }
    let a = fauna.view().animal(id).copied().expect("the Veilhound is still in the world");
    let view = world.view();
    let cell = |p: &Pose| ((p.x / plain.v).floor() as i64, (p.z / plain.v).floor() as u32);
    let (x, z) = cell(&a.pose);
    assert!(!view.is_solid(x, a.site.y + 1, z), "the Veilhound does not stand inside the door");
}

/// **The lineage-free tools read a door solid**: `FaunaConfig::walking_graph` and
/// `RouteMap::for_founder` on the world's view do not join the halves through a door, even for
/// the colonist's physiology; `RouteMap::for_lineage` joins them for the colonist alone.
#[test]
fn the_lineage_free_tools_read_a_door_solid() {
    let c = config();
    let plain = Plain::wide(vec![16], 36, 6, 26);
    let world = plain.world(Material::Door);
    let view = world.view();
    for f in [COL, VH] {
        let phys = c.founder(f);
        assert!(!plain.joined(&c.walking_graph(&view, phys)), "walking_graph for {f:?}'s physiology reads the door solid");
        assert!(!plain.map_joined(&RouteMap::for_founder(&view, phys)), "RouteMap::for_founder for {f:?}'s physiology reads the door solid");
        assert_eq!(plain.map_joined(&RouteMap::for_lineage(&view, f, phys)), f == COL, "RouteMap::for_lineage({f:?}) passes the door exactly when the lineage does");
    }
    // Sanity: with the doorway open, every tool joins the halves.
    let open = plain.world(Material::Air);
    assert!(plain.joined(&c.walking_graph(&open.view(), c.founder(COL))));
    assert!(plain.map_joined(&RouteMap::for_founder(&open.view(), c.founder(COL))));
}

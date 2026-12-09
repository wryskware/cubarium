//! BELLWING-WALL-TESTS (independent pass): a bellwing landed on a vine wall turns to face it
//! (Wrysk 2026-12-08: "Turn the bell so its lip rests against the wall, like a moth on a tree
//! trunk"), for the landed looks `folded` and `idle`; `hover` and ground and roof perches are
//! unchanged.
//!
//! Everything runs the app's own path from the sim's record to the drawn voxels: a real
//! bellwing introduced into a `Fauna`, its record set to what the sim writes when it perches on
//! a vine face (`MobilityMode::Perched`, `PerchAnchor::Vine(face)`, the face in the row of the
//! body's middle, the body in the cell beside it: `flight::vine_contact`), then `fine_animals`,
//! `pose_fine_animals` with the shipped rig (`assets/fine-rigs/bellwing`), the finest level's
//! drawn faces (`fine_skin::face_corners`, the CPU reference of the skinned voxels) placed as
//! the fine pass places a figure: at its feet (`pose / voxel`) on its heading's axes
//! (`figure::Orient::Ground`).
//!
//! The oracles come from the face's geometry as the flora crate defines it (`FaceDir::PosX`
//! faces +x: the voxel beyond is x + 1), not from the renderer's `Cling`: a solid cell's face
//! is a plane with an outward normal; inside the wall is past that plane. A fine voxel (the
//! finest level's edge) is the slack every check allows, as the ground perch's checks do.

use cubarium_gpu::fine_pose::PoseLook;
use cubarium_gpu::frig::Rows;
use cubarium_voxel_fauna::{Animal, Fauna, FaunaView, Founder, MobilityMode, Perch, PerchAnchor, PerchKind, Pose};
use cubarium_voxel_flora::{Face, FaceDir};

use super::{FineAnimal, FineRigged, fine_animals, pose_fine_animals};
use crate::voxel::fine::LoadedRig;
use crate::voxel::figure::Orient;
use crate::voxel::model::ModelLibrary;
use crate::voxel::{BellwingPerch, FineConfig, FineRig};

/// The world voxel, metres.
const V: f64 = 0.125;
const FRAME: f64 = 1.0 / 60.0;
/// This file's settings (explicit, not the shipped tuning): the landing's fold time, the idle
/// loop's length and the cross-fade.
const FOLD_S: f64 = 0.4;
const IDLE_S: f64 = 2.0;
const LOOK: PoseLook = PoseLook { fade_s: 0.25, walk_min_bl_s: 0.05, speed_smooth_s: 0.25 };
/// Frames from touchdown until the landing and its fade are surely over.
const SETTLED: usize = ((FOLD_S + 0.25) / FRAME) as usize + 6;
/// The ground's top: rows 0..GROUND are soil everywhere (the wall's foot too).
const GROUND: u32 = 3;

/// The bellwing's shipped entry, its folder under the checkout.
fn entry() -> FineRig {
    let e = FineRig::bellwing();
    FineRig { dir: crate::manifest_dir().join("../..").join(&e.dir), ..e }
}

fn load(perch: BellwingPerch) -> LoadedRig {
    let mut config = FineConfig { enabled: true, bellwing_perch: perch, bellwing_perch_fold_s: FOLD_S, bellwing_perch_idle_s: IDLE_S, ..FineConfig::default() };
    config.rigs = std::collections::BTreeMap::from([("bellwing".to_string(), entry())]);
    let (_, l) = crate::voxel::fine::load_rigs(&config, V).pop().expect("one entry");
    l.unwrap_or_else(|e| panic!("{}: the bellwing's rig loads: {e:#}", perch.name()))
}

/// A wall face as the flora crate names it: the solid cell `cell`'s side `dir`.
#[derive(Clone, Copy, Debug)]
struct Wall {
    face: Face,
    /// The axis across the face (0 x, 2 z), the outward normal's sign on it, and the plane.
    axis: usize,
    sign: f64,
    plane: f64,
}

impl Wall {
    fn new(cell: [u32; 3], dir: FaceDir) -> Wall {
        let (axis, sign) = match dir {
            FaceDir::PosX => (0, 1.0),
            FaceDir::NegX => (0, -1.0),
            FaceDir::PosZ => (2, 1.0),
            FaceDir::NegZ => (2, -1.0),
            FaceDir::Down => unreachable!("a wall is a side face"),
        };
        let c = f64::from(cell[axis]);
        Wall { face: Face::new(cell[0], cell[1], cell[2], dir), axis, sign, plane: if sign > 0.0 { c + 1.0 } else { c } }
    }

    /// The outward normal in the world.
    fn normal(&self) -> [f64; 3] {
        let mut n = [0.0; 3];
        n[self.axis] = self.sign;
        n
    }

    /// How far `p` (world voxels) is inside the wall: past the face's plane, against its normal.
    fn depth(&self, p: [f64; 3]) -> f64 {
        -self.sign * (p[self.axis] - self.plane)
    }

    /// Where the sim holds a body perched on this face: in the cell beside it, its centre `gap`
    /// voxels out from the plane (the sim's reach is the span's radius, 1.5 voxels, past the
    /// next cell), `along` into that cell's span along the wall, its base at `base`.
    fn body_at(&self, gap: f64, along: f64, base: f64) -> [f64; 3] {
        let f = self.face;
        let mut p = [f64::from(f.x) + along, base, f64::from(f.z) + along];
        p[self.axis] = self.plane + self.sign * gap;
        p
    }
}

/// The app's fine pass for bellwings: the sim's view, the coarse models (which bodies draw
/// fine) and the rig's driver, stepped a frame a call.
struct Scene {
    fauna: Fauna,
    lib: ModelLibrary,
    rigged: Vec<FineRigged>,
    l: LoadedRig,
    now: f64,
    /// The bellwings introduced (real bodies of the sim), in id order.
    bodies: Vec<Animal>,
}

impl Scene {
    fn new(perch: BellwingPerch, n: usize) -> Scene {
        use cubarium_voxel::{Command, Config, Material, World};
        use cubarium_voxel_fauna::{Command as FaunaCommand, FaunaConfig, StartingStores};
        let c = Config { width: 32, height: 24, depth: 24, voxel_m: V, ..Config::default() };
        let mut world = World::empty(c.clone());
        for x in 0..32 {
            for z in 0..24 {
                for y in 0..GROUND {
                    world.apply(Command::SetMaterial { x, y, z, material: Material::Soil });
                }
            }
        }
        let mut fauna = Fauna::new(FaunaConfig::default());
        let mut ids = Vec::new();
        for k in 0..n {
            let pose = Pose { x: 0.5 + k as f64, z: 1.0, heading_rad: 0.0, y_m: 1.5 };
            assert!(fauna.apply(&world, FaunaCommand::IntroduceAloft { pose, founder: Founder::Bellwing, stores: StartingStores::FULL }), "fixture: bellwing {k} aloft");
            ids.push(fauna.view().ledger.births - 1);
        }
        let bodies = ids.iter().map(|id| *fauna.view().animals.iter().find(|a| a.id == *id).expect("introduced")).collect();
        let lib = ModelLibrary::load(&crate::manifest_dir().join("../../assets/voxel-models"), V).expect("the coarse models");
        let l = load(perch);
        let rigged = vec![FineRigged {
            founder: Founder::Bellwing,
            offset: l.offset,
            driver: cubarium_gpu::fine_pose::PoseDriver::with_clips(&l.rig, V as f32, [None, None], &l.clips),
            tints: None,
            stages: Vec::new(),
            upright_intents: Vec::new(),
            perched: None, body: None,
        }];
        Scene { fauna, lib, rigged, l, now: 0.0, bodies }
    }

    /// One frame of `bodies` (the sim's records this frame): what `fine_animals` made of each,
    /// and each one's drawn rows.
    fn frame(&mut self, bodies: &[Animal]) -> Vec<(FineAnimal, Vec<Rows>)> {
        let view = FaunaView { animals: bodies, ..self.fauna.view() };
        let mut members = Vec::new();
        fine_animals(view, Some(&self.lib), &mut members);
        assert_eq!(members.len(), bodies.len(), "fixture: every adult bellwing is a fine animal");
        let seen: Vec<_> = bodies.iter().map(|a| (a.id, Founder::Bellwing, [(a.pose.x / V) as f32, (a.pose.z / V) as f32])).collect();
        let mut rows = Vec::new();
        let list = pose_fine_animals(&mut self.rigged, &[(Founder::Bellwing, 0)], &members, &seen, self.now, &LOOK, &mut rows);
        self.now += FRAME;
        members
            .into_iter()
            .map(|m| {
                let (_, model, pose) = *list.iter().find(|e| e.0 == m.id).expect("listed");
                assert_eq!(model, 0, "the bellwing has one chain");
                let (first, n) = pose.expect("posed");
                (m, rows[first as usize..(first + n) as usize].to_vec())
            })
            .collect()
    }

    fn bell(&self) -> usize {
        self.l.rig.bones.iter().position(|b| b.name == "bell").expect("the rig has a bell bone")
    }

    /// A fine voxel, world voxels.
    fn fine(&self) -> f64 {
        f64::from(self.l.model.finest)
    }

    /// Every corner of every drawn face of the finest level, posed by `rows`, in the world: at
    /// `a`'s feet on its heading's axes, as the fine pass places a figure.
    fn drawn(&self, a: &Animal, rows: &[Rows]) -> Vec<[f64; 3]> {
        let axes = Orient::Ground(a.pose.heading_rad).axes();
        let at = [a.pose.x / V, a.pose.y_m / V, a.pose.z / V];
        let level = &self.l.model.levels[0];
        (0..level.faces.len())
            .flat_map(|i| cubarium_gpu::fine_skin::face_corners(level, i, rows).0)
            .map(|c| std::array::from_fn(|k| at[k] + (0..3).map(|j| axes[j][k] * f64::from(c[j])).sum::<f64>()))
            .collect()
    }

    /// The bell's crown (its own up, the rig's y through its bone) in the world, unit length.
    fn crown(&self, a: &Animal, rows: &[Rows]) -> [f64; 3] {
        let r = &rows[self.bell()];
        let up = [r[0][1], r[1][1], r[2][1]].map(f64::from);
        let axes = Orient::Ground(a.pose.heading_rad).axes();
        let w: [f64; 3] = std::array::from_fn(|k| (0..3).map(|j| axes[j][k] * up[j]).sum());
        let n = (w[0] * w[0] + w[1] * w[1] + w[2] * w[2]).sqrt();
        w.map(|x| x / n)
    }
}

fn perched(mut a: Animal, at: [f64; 3], heading: f64, kind: PerchKind, anchor: PerchAnchor) -> Animal {
    a.pose = Pose { x: at[0] * V, z: at[2] * V, heading_rad: heading, y_m: at[1] * V };
    a.mobility.mode = MobilityMode::Perched;
    a.mobility.perch = Some(Perch { kind, anchor });
    a.mobility.falling = false;
    a
}

fn on_wall(a: Animal, w: &Wall, at: [f64; 3], heading: f64) -> Animal {
    perched(a, at, heading, PerchKind::VineFace, PerchAnchor::Vine(w.face))
}

/// Perched on the ground under it (the soil cell below its column).
fn on_ground(a: Animal, at: [f64; 3], heading: f64) -> Animal {
    let site = cubarium_voxel_flora::Site { x: at[0].floor() as u32, y: GROUND - 1, z: at[2].floor() as u32 };
    perched(a, at, heading, PerchKind::Face, PerchAnchor::Face(site))
}

fn flying(mut a: Animal, at: [f64; 3], heading: f64) -> Animal {
    a.pose = Pose { x: at[0] * V, z: at[2] * V, heading_rad: heading, y_m: at[1] * V };
    a.mobility.mode = MobilityMode::Fly;
    a.mobility.perch = None;
    a
}

fn gap(a: &[Rows], b: &[Rows]) -> f32 {
    a.iter().zip(b).flat_map(|(x, y)| (0..3).flat_map(move |r| (0..4).map(move |c| (x[r][c] - y[r][c]).abs()))).fold(0.0, f32::max)
}

/// What the requirement asks of a bellwing landed on `w`, at one frame, as a message on
/// failure: its crown points out of the wall (within 5 degrees of the face's normal, the
/// ground perch's own allowance for upright); no drawn finest voxel is inside the wall by more
/// than a fine voxel; its lip rests on the face (the nearest drawn point within a fine voxel
/// of the plane, not hanging off it). Returns the deepest point, for the caller's own checks.
fn on_the_face(s: &Scene, a: &Animal, rows: &[Rows], w: &Wall, what: &str) -> Vec<[f64; 3]> {
    let fine = s.fine();
    let crown = s.crown(a, rows);
    let n = w.normal();
    let out = crown[0] * n[0] + crown[1] * n[1] + crown[2] * n[2];
    assert!(out >= 5f64.to_radians().cos(), "{what}: the crown is {:.1} degrees off the face's outward normal (crown {crown:.3?})", out.clamp(-1.0, 1.0).acos().to_degrees());
    let pts = s.drawn(a, rows);
    let deepest = pts.iter().map(|&p| w.depth(p)).fold(f64::NEG_INFINITY, f64::max);
    assert!(deepest <= fine, "{what}: a drawn voxel's corner {:.2} fine voxels inside the wall", deepest / fine);
    assert!(deepest >= -fine, "{what}: the nearest drawn point is {:.2} fine voxels off the face: the lip does not rest on it", -deepest / fine);
    pts
}

/// The requirement on the real path: for `folded` and `idle`, on each of the four sides of a
/// wall cell (well above the ground), each at its own heading and its own distance from the
/// face within the cell beside it (where the sim may hold it), through the landing and over a
/// whole idle loop once landed: the crown points out of the wall, no drawn finest voxel is
/// inside the wall (a fine voxel's slack), and the lip rests on the face.
#[test]
fn a_bellwing_the_sim_perches_on_a_vine_face_draws_its_crown_out_and_its_lip_on_the_wall() {
    let cases = [(FaceDir::PosX, 0.0, 0.3), (FaceDir::NegX, 0.7, 0.9), (FaceDir::PosZ, 2.0, 0.55), (FaceDir::NegZ, -2.5, 0.15)];
    for perch in [BellwingPerch::Folded, BellwingPerch::Idle] {
        for (dir, heading, gap_v) in cases {
            let mut s = Scene::new(perch, 1);
            let w = Wall::new([12, GROUND + 4, 12], dir);
            let at = w.body_at(gap_v, 0.35, f64::from(GROUND + 4) + 0.2);
            let what = format!("{} on the {dir:?} face, heading {heading}, {gap_v} voxels out", perch.name());
            let b = s.bodies[0];
            for _ in 0..10 {
                s.frame(&[flying(b, at, heading)]);
            }
            let body = on_wall(b, &w, at, heading);
            let landed: Vec<_> = (0..SETTLED + (IDLE_S / FRAME) as usize).map(|_| s.frame(&[body]).remove(0)).collect();
            assert!(landed[0].0.cling.is_some(), "{what}: the sim's vine-face perch reaches the fine animal");
            for f in (SETTLED..landed.len()).step_by(30) {
                on_the_face(&s, &body, &landed[f].1, &w, &format!("{what}, landed frame {f}"));
            }
        }
    }
}

/// A young latticevine covers only a wall's lowest face, the row just above the ground, and the
/// sim perches a bellwing coming down beside it there (its middle in that row, its base just
/// above the ground, not yet on it). Turned onto that face, the landed body must not be drawn
/// into the ground under it: no drawn finest voxel below the ground's top by more than a fine
/// voxel (the ground perch's own allowance), under `folded` and `idle`, over a whole idle loop;
/// nor into the wall.
#[test]
fn a_bellwing_on_the_lowest_face_of_a_wall_is_not_drawn_into_the_ground() {
    let mut failures = Vec::new();
    for perch in [BellwingPerch::Folded, BellwingPerch::Idle] {
        for (dir, heading) in [(FaceDir::NegX, 0.3), (FaceDir::PosZ, -1.2)] {
            let mut s = Scene::new(perch, 1);
            let w = Wall::new([12, GROUND, 12], dir);
            let at = w.body_at(0.4, 0.5, f64::from(GROUND) + 0.05);
            let what = format!("{} on the {dir:?} face in the row above the ground", perch.name());
            let b = s.bodies[0];
            for _ in 0..10 {
                s.frame(&[flying(b, at, heading)]);
            }
            let body = on_wall(b, &w, at, heading);
            let landed: Vec<_> = (0..SETTLED + (IDLE_S / FRAME) as usize).map(|_| s.frame(&[body]).remove(0).1).collect();
            let mut lowest = f64::INFINITY;
            for f in (SETTLED..landed.len()).step_by(20) {
                let pts = on_the_face(&s, &body, &landed[f], &w, &format!("{what}, landed frame {f}"));
                lowest = lowest.min(pts.iter().map(|p| p[1]).fold(f64::INFINITY, f64::min));
            }
            let below = (f64::from(GROUND) - lowest) / s.fine();
            eprintln!("{what}: lowest drawn point {below:.1} fine voxels below the ground's top");
            if below > 1.0 {
                failures.push(format!("{what}: drawn {below:.1} fine voxels ({:.3} world voxels) into the ground", below * s.fine()));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// A body clinging to a wall whose heading changes (the sim turns it, or the drawn heading
/// moves on) is still drawn with its crown out of the wall and its lip on the face once the
/// change has had the landing's time to settle: the turn follows the heading it has now, not
/// the one it landed with.
#[test]
fn a_clinging_bellwing_whose_heading_changes_stays_on_the_face() {
    let mut s = Scene::new(BellwingPerch::Folded, 1);
    let w = Wall::new([12, GROUND + 4, 12], FaceDir::NegZ);
    let at = w.body_at(0.5, 0.4, f64::from(GROUND + 4) + 0.2);
    let b = s.bodies[0];
    for _ in 0..10 {
        s.frame(&[flying(b, at, 0.4)]);
    }
    for _ in 0..SETTLED {
        s.frame(&[on_wall(b, &w, at, 0.4)]);
    }
    for h in [2.3, -1.0] {
        let body = on_wall(b, &w, at, h);
        let rows = (0..SETTLED).map(|_| s.frame(&[body]).remove(0).1).last().unwrap();
        on_the_face(&s, &body, &rows, &w, &format!("heading 0.4 then {h}"));
    }
}

/// A body that stops clinging without taking off (the sim's record leaves the vine face: it
/// re-anchors on the ground under it) returns to the plain landed pose: once the landing's
/// time and its fade are over it is drawn exactly as the same body (the same id, so the same
/// idle phase) in a scene where it sat on the ground all along, with no turn left over. Then,
/// taking off and landing on the ground again, still the same.
#[test]
fn a_bellwing_that_leaves_the_wall_keeps_no_turn() {
    for perch in [BellwingPerch::Folded, BellwingPerch::Idle] {
        let (mut s, mut t) = (Scene::new(perch, 1), Scene::new(perch, 1));
        assert_eq!(s.bodies[0].id, t.bodies[0].id, "fixture: the same body in both scenes");
        let w = Wall::new([12, GROUND + 4, 12], FaceDir::PosX);
        let a = s.bodies[0];
        let at = w.body_at(0.6, 0.5, f64::from(GROUND + 4) + 0.2);
        let run = |s: &mut Scene, t: &mut Scene, mine: Animal, plain: Animal, n: usize| {
            (0..n).map(|_| (s.frame(&[mine]).remove(0).1, t.frame(&[plain]).remove(0).1)).last().unwrap()
        };
        let what = perch.name();
        run(&mut s, &mut t, flying(a, at, 1.1), flying(a, at, 1.1), 10);
        let (clung, plain) = run(&mut s, &mut t, on_wall(a, &w, at, 1.1), on_ground(a, at, 1.1), SETTLED);
        assert!(gap(&clung, &plain) > 0.1, "{what}: fixture: clinging is drawn unlike sitting ({})", gap(&clung, &plain));
        let (got, want) = run(&mut s, &mut t, on_ground(a, at, 1.1), on_ground(a, at, 1.1), SETTLED);
        assert!(gap(&got, &want) < 1e-5, "{what}: off the wall but still landed, {} off the plain landed pose", gap(&got, &want));
        run(&mut s, &mut t, flying(a, at, 1.1), flying(a, at, 1.1), 60);
        let (got, want) = run(&mut s, &mut t, on_ground(a, at, 1.1), on_ground(a, at, 1.1), SETTLED);
        assert!(gap(&got, &want) < 1e-5, "{what}: flown off and landed on the ground, {} off the plain landed pose", gap(&got, &want));
    }
}

/// What must not change. Under `hover`, a bellwing on a vine face is drawn frame for frame as
/// the same body landed on the ground. Under the default (`folded`), a body perched on the
/// ground or under a roof (an overhang's underside) carries no wall to the fine pass, and both
/// are drawn, beside a clinging body, frame for frame as in a scene with no wall at all.
#[test]
fn hover_and_ground_and_roof_perches_are_unchanged() {
    let w = Wall::new([12, GROUND + 4, 12], FaceDir::PosZ);
    let at = w.body_at(0.4, 0.5, f64::from(GROUND + 4) + 0.2);
    let ground_at = [at[0] + 4.0, at[1], at[2] + 2.0];
    let roof_at = [at[0] - 6.0, f64::from(GROUND + 6), at[2]];
    let roof = |x: Animal| perched(x, roof_at, 0.8, PerchKind::Underside, PerchAnchor::Rock { x: roof_at[0].floor() as u32, y: GROUND + 7, z: roof_at[2].floor() as u32 });

    // Hover: the wall changes nothing.
    let (mut s, mut t) = (Scene::new(BellwingPerch::Hover, 1), Scene::new(BellwingPerch::Hover, 1));
    let a = s.bodies[0];
    for f in 0..SETTLED + 20 {
        let air = f < 10;
        let (mine, plain) = if air { (flying(a, at, 0.8), flying(a, at, 0.8)) } else { (on_wall(a, &w, at, 0.8), on_ground(a, at, 0.8)) };
        let (got, want) = (s.frame(&[mine]).remove(0), t.frame(&[plain]).remove(0));
        assert!(air || got.0.cling.is_some(), "hover, frame {f}: fixture: the vine-face perch reaches the fine animal");
        assert!(gap(&got.1, &want.1) == 0.0, "hover, frame {f}: the wall-perched body is {} off the ground-perched one", gap(&got.1, &want.1));
    }

    // Folded: ground and roof records carry no wall, and are posed as without a wall beside.
    let (mut s, mut t) = (Scene::new(BellwingPerch::Folded, 3), Scene::new(BellwingPerch::Folded, 3));
    let [a, g, r] = [s.bodies[0], s.bodies[1], s.bodies[2]];
    for f in 0..SETTLED + 20 {
        let air = f < 10;
        let recs = if air { [flying(a, at, 0.8), flying(g, ground_at, 0.8), flying(r, roof_at, 0.8)] } else { [on_wall(a, &w, at, 0.8), on_ground(g, ground_at, 0.8), roof(r)] };
        // The scene with no wall: the first body sits on the ground instead.
        let other = if air { recs } else { [on_ground(a, at, 0.8), recs[1], recs[2]] };
        let (got, want) = (s.frame(&recs), t.frame(&other));
        if !air {
            assert!(got[0].0.cling.is_some(), "frame {f}: fixture: the vine-face perch reaches the fine animal");
            assert!(got[1].0.cling.is_none() && got[2].0.cling.is_none(), "frame {f}: a ground or roof perch is passed as a wall");
            assert!(got[2].0.hang_mm.is_some(), "frame {f}: fixture: the roof perch hangs");
        }
        for k in 1..3 {
            assert!(gap(&got[k].1, &want[k].1) == 0.0, "frame {f}: body {k} is {} off its pose in a scene with no wall", gap(&got[k].1, &want[k].1));
        }
    }
}

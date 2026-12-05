//! **REFLEX-FIX: the lanternjaw's flower ambush computes its route field lazily**
//! ([`flower_ambush`]): the wait beside a flower does not read the field, so it is computed
//! only once a flower needs it; the graph refresh stays where it was. Its decisions — the
//! actions, the hunt record, the ledger, the route graphs held — must be exactly those of
//! the eager version at `main` 9e7b43ab, kept verbatim below as the oracle, for every
//! lanternjaw of a plain with flowers, by day, through real ticks, and at random poses.
//! Several seeds. No tuned number is asserted.

use super::*;
use crate::{Command, FaunaConfig, StartingStores};
use cubarium_voxel::weather::DayClock;
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::{Command as FloraCommand, Flora, FloraConfig, Species};

/// Choose a reachable flower-side patch instead of a dark detritivore patch by day.
fn flower_ambush_eager(fauna: &mut Fauna, i: usize, view: &VoxelView<'_>) -> Option<Actions> {
    let a = fauna.animals()[i];
    let phys = *fauna.config.founder(a.founder?);
    let radius = phys.flower_ambush_m;
    if radius <= 0.0 {
        return None;
    }
    let v = view.config.voxel_m;
    let light_m = fauna.config.founder(Founder::Bellwing).senses.light_m;
    let mut flowers: Vec<_> = fauna
        .beacons
        .list()
        .iter()
        .filter(|b| b.kind == crate::light::BeaconKind::Flower)
        .filter_map(|b| {
            let (dx, dz) = crate::pose::wrapped_delta(a.pose.x, a.pose.z, b.x, b.z, view.config.wrap_m());
            let d = dx.hypot(dz);
            (d <= fauna.config.hunt.cue_scan_m).then_some((d, *b))
        })
        .collect();
    flowers.sort_by(|x, y| {
        x.0.total_cmp(&y.0)
            .then(x.1.x.total_cmp(&y.1.x))
            .then(x.1.z.total_cmp(&y.1.z))
    });
    // HOUND-COST: `Route` no longer carries its start node and steps (no rule read them).
    let route = fauna.lane(|cx| route_start(cx, i, view)).map(|s| (s.from, s.steps, s.route()));
    for (d, b) in flowers {
        if d <= radius && (b.y_m - a.pose.y_m).abs() <= light_m {
            {
                let mut b = fauna.body_mut(fauna.animals()[i].id);
                let m = &mut b.hunt;
                m.mode = HuntMode::Wait;
                m.patch = (a.pose.x, a.pose.z);
                m.samples = 0;
            }
            fauna.ledger_mut().hunt_wait_samples += 1;
            return Some(Actions {
                forward: 0.0,
                turn: 0.0,
                feed: 1.0,
            });
        }
        let goal = if let Some((_, _, r)) = &route {
            r.field
                .keys()
                .copied()
                .filter_map(|j| {
                    let site = r.graph.faces[j];
                    let (x, z) = r.graph.centre(j);
                    let (dx, dz) = crate::pose::wrapped_delta(x, z, b.x, b.z, view.config.wrap_m());
                    let d = dx.hypot(dz);
                    (d <= radius && (b.y_m - crate::surface_m(site.y, v)).abs() <= light_m)
                        .then_some((d, r.field[&j], j))
                })
                .min_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)).then(x.2.cmp(&y.2)))
                .map(|(_, _, j)| (r.graph.centre(j), Some(j)))
        } else if !fauna.config.hunt.reachable_only && (b.y_m - a.pose.y_m).abs() <= light_m {
            Some(((b.x, b.z), None))
        } else {
            None
        };
        let Some((patch, node)) = goal else { continue };
        let go = match (&route, node) {
            (Some((from, steps, r)), Some(j)) => fauna.lane(|cx| waypoint(cx, i, &r.graph, *from, j, *steps)),
            _ => patch,
        };
        {
            let mut b = fauna.body_mut(fauna.animals()[i].id);
            let m = &mut b.hunt;
            m.mode = HuntMode::Travel;
            m.patch = patch;
            m.samples = 0;
        }
        let (dx, dz) = crate::pose::wrapped_delta(a.pose.x, a.pose.z, go.0, go.1, view.config.wrap_m());
        fauna.ledger_mut().hunt_travel_samples += 1;
        return Some(head(
            a.pose.heading_rad,
            dx.atan2(dz),
            fauna.config.teachers.stalk,
            0.0,
        ));
    }
    None
}

const V: f64 = 0.25;
const W: u32 = 96;
const H: u32 = 24;
const D: u32 = 16;
const SURFACE_Y: u32 = 3;

pub(super) struct Rng(pub(super) u64);

impl Rng {
    pub(super) fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 33
    }
    pub(super) fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }
    pub(super) fn unit(&mut self) -> f64 {
        self.next() as f64 / f64::from(1u32 << 31)
    }
}

/// A plain by day with a raised shelf (ground off some routes), bloomcrowns in flower,
/// and lanternjaws among them.
pub(super) fn scene(seed: u64) -> (World, Flora, Fauna) {
    let mut rng = Rng(seed);
    let mut world = World::empty(VoxelConfig {
        width: W,
        height: H,
        depth: D,
        voxel_m: V,
        seed,
        day: DayClock { start_hour: 11.0, ..DayClock::default() },
        ..VoxelConfig::default()
    });
    for z in 0..D {
        for x in 0..i64::from(W) {
            let top = if (40..56).contains(&x) && z < 8 { SURFACE_Y + 6 } else { SURFACE_Y };
            for y in 1..=top {
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    let mut fc = FloraConfig::default();
    fc.bloomcrown.nectar_per_s = 1e-3;
    fc.bloomcrown.nectar_cap = 2e-3;
    let mut flora = Flora::new(fc);
    for _ in 0..30 {
        let (x, z) = (rng.below(u64::from(W)) as i64, rng.below(u64::from(D)) as u32);
        let wood = flora.config().species(Species::Bloomcrown).wood_max * (0.5 + 0.5 * rng.unit());
        let _ = flora.apply(&world, FloraCommand::Seed { x, z, species: Species::Bloomcrown, wood });
    }
    for _ in 0..40 {
        world.step();
        flora.step(&mut world);
    }
    let mut fauna = Fauna::new(FaunaConfig::default());
    let teachers = fauna.config.teachers;
    for k in 0..6u32 {
        let (x, z) = (5 + 15 * k, (5 * k) % D);
        if fauna.apply(&world, Command::IntroduceFounder { x: i64::from(x), z, founder: Founder::Lanternjaw, stores: StartingStores::HUNGRY, heading_rad: k as f64 }) {
            let id = fauna.animals().last().unwrap().id;
            fauna.set_controller(id, crate::heuristic(Founder::Lanternjaw, teachers));
        }
    }
    assert!(fauna.animals().len() >= 4, "fixture: lanternjaws");
    (world, flora, fauna)
}

/// Everything the ambush may write, as text.
pub(super) fn state(fauna: &Fauna) -> String {
    let mut routes: Vec<_> = fauna.pack_routes.iter().map(|(k, c)| (*k, c.checked, c.graph.faces.len())).collect();
    routes.sort();
    format!("{:?}\n{:?}\n{routes:?}", fauna.animals(), fauna.ledger)
}

/// Each lanternjaw: the lazy ambush and the eager one decide alike. `(waits, travels)`.
fn assert_same(fauna: &Fauna, view: &VoxelView<'_>, what: &str) -> (usize, usize) {
    let (mut waits, mut travels) = (0, 0);
    for i in 0..fauna.animals().len() {
        let (mut lazy, mut eager) = (fauna.clone(), fauna.clone());
        let got = lazy.lane(|cx| flower_ambush(cx, i, view));
        let want = flower_ambush_eager(&mut eager, i, view);
        assert_eq!(got, want, "{what}: body {} actions", fauna.animals()[i].id);
        assert_eq!(state(&lazy), state(&eager), "{what}: body {} state", fauna.animals()[i].id);
        match got {
            Some(a) if a.forward == 0.0 => waits += 1,
            Some(_) => travels += 1,
            None => {}
        }
    }
    (waits, travels)
}

/// **The lazy route decides as the eager one**, through real ticks and at random poses.
#[test]
fn lazy_route_ambush_decides_as_the_eager_one() {
    for seed in [2, 31, 777] {
        let (mut world, mut flora, mut fauna) = scene(seed);
        let mut rng = Rng(seed);
        let (mut waits, mut travels) = (0, 0);
        for tick in 0..40 {
            world.step();
            flora.step(&mut world);
            {
                let (view, fv) = (world.view(), flora.view());
                let full = fauna.config.scent.nectar_full;
                fauna.beacons.refresh(&view, &fv, full);
                let (w, t) = assert_same(&fauna, &view, &format!("seed {seed} tick {tick}"));
                (waits, travels) = (waits + w, travels + t);
                if tick % 8 == 0 {
                    let mut moved = fauna.clone();
                    let flowers: Vec<_> = moved.beacons.list().iter().filter(|b| b.kind == crate::light::BeaconKind::Flower).copied().collect();
                    moved.each_body_mut(|a| {
                        // Beside a flower half the time (the wait), anywhere else otherwise.
                        let (x, z) = if rng.below(2) == 0 && !flowers.is_empty() {
                            let b = flowers[rng.below(flowers.len() as u64) as usize];
                            (b.x + 0.3 * (rng.unit() - 0.5), b.z + 0.3 * (rng.unit() - 0.5))
                        } else {
                            (rng.unit() * f64::from(W) * V, rng.unit() * f64::from(D) * V)
                        };
                        a.pose.x = x.rem_euclid(f64::from(W) * V);
                        a.pose.z = z.clamp(0.0, f64::from(D) * V - 1e-6);
                        a.site.x = (a.pose.x / V) as u32 % W;
                        a.site.z = (a.pose.z / V) as u32;
                        a.pose.heading_rad = rng.unit() * std::f64::consts::TAU;
                    });
                    let (w, t) = assert_same(&moved, &view, &format!("seed {seed} tick {tick} moved"));
                    (waits, travels) = (waits + w, travels + t);
                }
            }
            fauna.step_with(&world, &mut flora, 1);
        }
        assert!(waits > 0 && travels > 0, "seed {seed}: waits {waits}, travels {travels}");
    }
}

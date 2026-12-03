//! **VH-DRAG** (Wrysk 2026-10-26): Veilhounds drag a kill home to within `drag_home_m` of the
//! den, unless it is too big for one hound to move. Hand-built scenes on a flat 60 m ring;
//! every distance, body and carcass is explicit, and each knob is set by the test.

use super::{body, config, put, C, FLOOR, V};
use crate::controller::Actions;
use crate::pack::tactics::{drag_carcasses, judge_kill};
use crate::{Fauna, Hound, Remains, StartingStores};
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::{Flora, FloraConfig, Site};
use std::f64::consts::FRAC_PI_2;

const WIDTH: u32 = 120;
const DEPTH: u32 = 12;
const ROW: u32 = 6;
const DEN_X: u32 = 10;
/// The hound's body (structure, org-units) every scene gives it.
const HOUND_BODY: f64 = 400.0;

fn at(x: u32) -> Site {
    Site { x, y: FLOOR, z: ROW }
}

fn wide() -> World {
    let mut world = World::empty(VoxelConfig {
        width: WIDTH,
        height: 16,
        depth: DEPTH,
        voxel_m: V,
        seed: 907,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        ..VoxelConfig::default()
    });
    for z in 0..DEPTH {
        for x in 0..WIDTH {
            for y in 1..=FLOOR {
                world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Soil });
            }
        }
    }
    world
}

/// Metres between the centres of two sites on the ring.
fn apart(a: Site, b: Site, world: &World) -> f64 {
    let ring = world.view().config.wrap_m();
    let (ax, az) = crate::pack::centre(a, V);
    let (bx, bz) = crate::pack::centre(b, V);
    let (dx, dz) = ring.delta((ax, az), (bx, bz));
    (dx * dx + dz * dz).sqrt()
}

struct Scene {
    world: World,
    flora: Flora,
    fauna: Fauna,
    pack: u64,
    hounds: Vec<u64>,
    den: Site,
}

/// A pack of `n` grown hounds of body [`HOUND_BODY`], fed and calm, its den at [`DEN_X`]; the
/// knobs as given; no carcass yet.
fn scene(n: usize, drag_home_m: f64, ratio: f64, speed: f64) -> Scene {
    let world = wide();
    let mut cfg = config();
    let phys = &mut cfg.founders[C.index()];
    let k = HOUND_BODY / phys.core.body_max;
    phys.scale_mass(k);
    phys.core.growth_max_per_s = 0.0;
    phys.cadence.cycle_s = 0.0;
    let pk = phys.pack.as_mut().unwrap();
    pk.pack_size = n;
    pk.tactics.enabled = true;
    pk.provision_rate_per_s = 0.0;
    pk.drag_home_m = drag_home_m;
    pk.drag_max_body_ratio = ratio;
    pk.drag_speed_fraction = speed;
    let mut fauna = Fauna::new(cfg);
    fauna.set_births_enabled(false);
    let den = at(DEN_X);
    let pack = fauna.found_pack_sized(&world, den, C, StartingStores::FULL, FRAC_PI_2, n).expect("a pack");
    let teachers = fauna.config.teachers;
    let mut hounds: Vec<u64> = fauna.animals().iter().filter(|a| a.pack.is_some_and(|m| m.pack == pack)).map(|a| a.id).collect();
    hounds.sort_unstable();
    for &id in &hounds {
        fauna.controllers.set(id, crate::controller::heuristic(C, teachers));
        let mut a = fauna.body_mut(id);
        a.body = HOUND_BODY;
        a.eating = false;
        a.emergency = false;
    }
    fauna.tick = 1000;
    // REMAINS: no rot, so a drag's matter is the body's alone (a body rots as it lies on the
    // animal layer's step; these scenes test the drag).
    let flora = Flora::new(FloraConfig { carrion_decomposition: 0.0, ..FloraConfig::default() });
    Scene { world, flora, fauna, pack, hounds, den }
}

impl Scene {
    /// REMAINS: a dead frondgrazer on `s` that died holding `died` organic units and holds
    /// `organic` now (the rest eaten): its remains id.
    fn carcass(&mut self, s: Site, organic: f64, died: f64) -> u64 {
        let c = self.fauna.lay_remains(s, crate::Founder::Browser, died, 0.3, V).expect("a body is laid");
        self.fauna.lane(|cx| {
            let r = crate::remains::find_mut(&mut cx.remains, c).expect("the record");
            crate::remains::take(r, died - organic);
        });
        c
    }

    /// Hound `id` on `s`, facing the den (−x).
    fn stand(&mut self, id: u64, s: Site) {
        put(&mut self.fauna, id, s);
        self.fauna.body_mut(id).pose.heading_rad = -FRAC_PI_2;
    }

    fn hold(&mut self, id: u64, c: u64) {
        let tick = self.fauna.tick;
        self.fauna.side_mut(|t| {
            t.hounds.insert(id, Hound { drag: Some(c), drag_since: tick, carcass: Some(c), ..Hound::default() });
        });
    }

    fn mem(&self, id: u64) -> Hound {
        self.fauna.side().hounds.get(&id).copied().unwrap_or_default()
    }

    /// Every dead body lying, with the face it lies on and what it holds.
    fn carcasses(&self) -> Vec<(Site, f64, f64, f64, Remains)> {
        self.fauna.view().remains.iter().map(|r| (r.site, r.held.organic, r.held.mineral, r.held.energy, r.clone())).collect()
    }

    /// The carrion in the scene, the dead bodies' and the ground's: organic, mineral, energy.
    fn carrion(&self) -> (f64, f64, f64) {
        let ground = self.flora.view().ground.iter().fold((0.0, 0.0, 0.0), |t, g| (t.0 + g.carrion, t.1 + g.carrion_mineral, t.2 + g.carrion_energy));
        self.fauna.view().remains.iter().fold(ground, |t, r| (t.0 + r.held.organic, t.1 + r.held.mineral, t.2 + r.held.energy))
    }

    fn steer(&mut self, id: u64) -> Actions {
        let (view, fv) = (self.world.view(), self.flora.view());
        self.fauna.lane(|cx| {
            let i = cx.animals.index_of(id).unwrap();
            crate::pack::steer(cx, i, &view, &fv, false, 1.0, Actions::REST, None).expect("the tactic")
        })
    }

    fn judge(&mut self, killer: u64, c: u64) {
        let (view, pack, den) = (self.world.view(), self.pack, self.den);
        let pk = self.fauna.config.founder(C).pack.unwrap();
        self.fauna.lane(|cx| {
            let i = cx.animals.index_of(killer).unwrap();
            judge_kill(cx, i, &view, &pk, pack, crate::pack::centre(den, V), c, true);
        });
    }

    fn carry(&mut self) {
        let view = self.world.view();
        self.fauna.lane(|cx| drag_carcasses(cx, &view));
    }
}

/// A frondgrazer-sized kill 20 m from the den is dragged until it lies within `drag_home_m`,
/// with its carrion (organic, mineral, energy) conserved and no second record made.
#[test]
fn a_grazer_sized_kill_twenty_metres_out_is_dragged_home_with_its_matter() {
    let mut s = scene(1, 18.0, 1.5, 0.5);
    let h = s.hounds[0];
    let kill = at(DEN_X + 40);
    assert!((apart(kill, s.den, &s.world) - 20.0).abs() < 1e-9, "fixture: the kill is 20 m out");
    let c = s.carcass(kill, 300.0, 300.0);
    s.stand(h, kill);
    s.hold(h, c);
    let before = s.carrion();
    let mut home = false;
    for _ in 0..300 {
        s.fauna.step_with(&s.world, &mut s.flora, 1);
        if s.mem(h).drag.is_none() {
            home = true;
            break;
        }
    }
    assert!(home, "the drag ended within 300 ticks");
    let lying = s.carcasses();
    assert_eq!(lying.len(), 1, "one carcass record: {lying:?}");
    let (site, ..) = lying[0];
    assert!(apart(site, s.den, &s.world) <= 18.0, "it lies {} m from the den", apart(site, s.den, &s.world));
    assert!(site != kill, "it moved");
    let after = s.carrion();
    assert!((after.0 - before.0).abs() < 1e-9 && (after.1 - before.1).abs() < 1e-9 && (after.2 - before.2).abs() < 1e-9, "matter conserved: {before:?} -> {after:?}");
    let l = &s.fauna.ledger;
    assert_eq!(l.hound_drags_home, 1);
    assert!(l.hound_drag_m >= 2.0 - 1e-9, "metres dragged booked: {}", l.hound_drag_m);
}

/// A carcass bigger than `drag_max_body_ratio` times the hound's body (an adult loftstrider's)
/// stays where it fell: judged left at the kill, and a drag held on it lets go.
#[test]
fn a_kill_too_big_for_the_hound_stays_where_it_fell() {
    let mut s = scene(1, 10.0, 1.5, 0.5);
    let h = s.hounds[0];
    let kill = at(DEN_X + 40);
    let organic = 1.5 * HOUND_BODY * 2.5;
    let c = s.carcass(kill, organic, organic);
    s.stand(h, kill);
    s.judge(h, c);
    assert!(s.mem(h).drag.is_none(), "no hound takes it in hand");
    assert_eq!((s.fauna.ledger.hound_kills_left, s.fauna.ledger.hound_kills_drag), (1, 0));
    assert!((s.fauna.ledger.hound_kills_left_organic - organic).abs() < 1e-9);
    s.hold(h, c);
    for _ in 0..40 {
        s.fauna.step_with(&s.world, &mut s.flora, 1);
    }
    assert!(s.mem(h).drag.is_none(), "the drag let go");
    let lying = s.carcasses();
    assert_eq!(lying.len(), 1);
    assert_eq!(lying[0].0, kill, "it did not move");
}

/// A kill already within `drag_home_m` of the den is judged home and does not move.
#[test]
fn a_kill_already_inside_the_radius_does_not_move() {
    let mut s = scene(1, 10.0, 1.5, 0.5);
    let h = s.hounds[0];
    let kill = at(DEN_X + 10);
    assert!(apart(kill, s.den, &s.world) < 10.0);
    let c = s.carcass(kill, 300.0, 300.0);
    s.stand(h, kill);
    s.judge(h, c);
    assert!(s.mem(h).drag.is_none());
    assert_eq!((s.fauna.ledger.hound_kills_home, s.fauna.ledger.hound_kills_drag), (1, 0));
    s.hold(h, c);
    for _ in 0..40 {
        s.fauna.step_with(&s.world, &mut s.flora, 1);
    }
    assert!(s.mem(h).drag.is_none());
    assert_eq!(s.carcasses()[0].0, kill, "it did not move");
}

/// Outside the radius the killer takes a kill its body can move in hand; when it cannot, the
/// first grown packmate in id order with its mouth over the kill whose body can.
#[test]
fn the_killer_drags_else_the_first_able_packmate_at_the_kill() {
    let mut s = scene(3, 10.0, 1.5, 0.5);
    let (a, b, c) = (s.hounds[0], s.hounds[1], s.hounds[2]);
    let kill = at(DEN_X + 40);
    let k = s.carcass(kill, 300.0, 300.0);
    for &id in &[a, b, c] {
        s.stand(id, at(DEN_X + 41));
    }
    s.judge(c, k);
    assert_eq!(s.mem(c).drag, Some(k), "the killer");
    assert!(s.mem(a).drag.is_none() && s.mem(b).drag.is_none());
    let mut s = scene(3, 10.0, 1.5, 0.5);
    let (a, b, c) = (s.hounds[0], s.hounds[1], s.hounds[2]);
    let k = s.carcass(kill, 300.0, 300.0);
    for &id in &[a, b, c] {
        s.stand(id, at(DEN_X + 41));
    }
    // The killer too small to move it; the lowest id too, so the next one there.
    s.fauna.body_mut(c).body = 100.0;
    s.fauna.body_mut(a).body = 100.0;
    s.judge(c, k);
    assert_eq!(s.mem(b).drag, Some(k), "the first able packmate there");
    assert!(s.mem(a).drag.is_none() && s.mem(c).drag.is_none());
}

/// Two hounds holding one carcass, both in reach and dragging: it moves once in the tick, to the
/// lower id's face, and the other lets go.
#[test]
fn two_hounds_at_one_carcass_move_it_once_a_tick() {
    let mut s = scene(2, 10.0, 1.5, 0.5);
    let (a, b) = (s.hounds[0], s.hounds[1]);
    let kill = at(DEN_X + 40);
    let k = s.carcass(kill, 300.0, 300.0);
    s.stand(a, at(DEN_X + 39));
    s.stand(b, at(DEN_X + 38));
    for &id in &[a, b] {
        s.hold(id, k);
        s.fauna.side_mut(|t| t.hounds.get_mut(&id).unwrap().dragging = true);
    }
    let before = s.carrion();
    s.carry();
    let lying = s.carcasses();
    assert_eq!(lying.len(), 1, "{lying:?}");
    assert_eq!(lying[0].0, at(DEN_X + 39), "carried once, by the lower id");
    assert_eq!(s.mem(a).drag, Some(k));
    assert!(s.mem(b).drag.is_none(), "the other let go");
    assert_eq!(s.carrion(), before);
    // Stepped together from the start, they never hold it both after a move.
    let mut s = scene(2, 10.0, 1.5, 0.5);
    let (a, b) = (s.hounds[0], s.hounds[1]);
    let k = s.carcass(kill, 300.0, 300.0);
    s.stand(a, kill);
    s.stand(b, kill);
    s.hold(a, k);
    s.hold(b, k);
    let mut moved = false;
    for _ in 0..80 {
        let was = s.carcasses()[0].0;
        s.fauna.step_with(&s.world, &mut s.flora, 1);
        let now = s.carcasses();
        assert_eq!(now.len(), 1);
        if now[0].0 != was {
            moved = true;
            let holders = [a, b].iter().filter(|&&id| s.mem(id).drag.is_some()).count();
            assert!(holders <= 1, "one holder after a move");
            let on = [a, b].iter().any(|&id| body(&s.fauna, id).site == now[0].0);
            assert!(on, "it lies on a dragger's face");
        }
    }
    assert!(moved, "fixture: the carcass moved");
}

/// The dragging hound asks `drag_speed_fraction` of its pace, eats nothing on the way, and its
/// ground speed stays at that fraction of its cruise.
#[test]
fn the_dragging_hound_walks_at_the_drag_speed() {
    let speed = 0.25;
    let mut s = scene(1, 10.0, 1.5, speed);
    let h = s.hounds[0];
    let kill = at(DEN_X + 40);
    let c = s.carcass(kill, 300.0, 300.0);
    s.stand(h, kill);
    s.hold(h, c);
    let act = s.steer(h);
    assert!((act.forward - speed).abs() < 1e-9, "{act:?}");
    assert_eq!(act.feed, 0.0);
    assert!(s.mem(h).dragging);
    let cruise = s.fauna.config.manifest(C).cruise_m_per_s;
    let x0 = body(&s.fauna, h).pose.x;
    let ticks = 40;
    for _ in 0..ticks {
        s.fauna.step_with(&s.world, &mut s.flora, 1);
        let v = body(&s.fauna, h).speed_m_s;
        assert!(v <= speed * cruise * 1.05 + 1e-9, "speed {v} over {speed} x {cruise}");
    }
    let walked = x0 - body(&s.fauna, h).pose.x;
    let t = ticks as f64 * crate::DT;
    assert!(walked > 0.5 * speed * cruise * t, "it walked home: {walked} m in {t} s");
}

/// REMAINS: **a drag moves everything** (a pose change). The record keeps who it was (id,
/// lineage, size, time and cause of death), what it holds and held at death, its rot and so
/// whether it draws collapsed; it comes to lie at the dragger's point on its face, heading
/// kept, and the faces under its footprint are read again there. Its decomposition then sheds
/// under the new footprint and nothing under the old one.
#[test]
fn a_drag_moves_the_whole_record_and_where_it_rots() {
    for (carrion, died) in [(300.0, 300.0), (60.0, 400.0)] {
        let mut s = scene(1, 10.0, 1.5, 0.5);
        let h = s.hounds[0];
        let kill = at(DEN_X + 40);
        let c = s.carcass(kill, carrion, died);
        let (_, _, _, _, record) = s.carcasses()[0].clone();
        let rc = s.fauna.config.remains;
        s.stand(h, at(DEN_X + 39));
        s.hold(h, c);
        s.fauna.side_mut(|t| t.hounds.get_mut(&h).unwrap().dragging = true);
        s.carry();
        let lying = s.carcasses();
        assert_eq!(lying.len(), 1);
        let moved = lying[0].4.clone();
        let hound = body(&s.fauna, h);
        assert_eq!(moved.site, at(DEN_X + 39), "on the dragger's face");
        assert_eq!((moved.pose.x, moved.pose.z), (hound.pose.x, hound.pose.z), "at the dragger's point");
        assert_eq!(moved.pose.y_m, crate::surface_m(moved.site.y, V), "lying on that face");
        assert_eq!(moved.pose.heading_rad, record.pose.heading_rad, "heading kept");
        let want = crate::step::body_faces(&s.world.view(), &s.fauna.config, moved.lineage, moved.body, moved.pose, moved.site);
        assert_eq!(moved.faces, want, "its footprint read where it lies now");
        assert!(moved.faces.contains(&at(DEN_X + 39)) && !moved.faces.contains(&at(DEN_X + 41)), "the faces follow the body");
        let same = Remains { pose: moved.pose, site: moved.site, faces: moved.faces.clone(), ..record.clone() };
        assert_eq!(moved, same, "everything else moved whole ({carrion} of {died})");
        assert_eq!(moved.collapsed(&rc), record.collapsed(&rc), "it draws as it did ({carrion} of {died})");
    }
    // Where it rots: dragged two faces west, its mineral sheds under the new footprint only.
    let mut s = scene(1, 10.0, 1.5, 0.5);
    s.flora = Flora::new(FloraConfig::default());
    let h = s.hounds[0];
    let kill = at(DEN_X + 40);
    let c = s.carcass(kill, 300.0, 300.0);
    let old = s.carcasses()[0].4.faces.clone();
    s.stand(h, at(DEN_X + 37));
    s.fauna.body_mut(h).pose.x = (f64::from(DEN_X + 37) + 0.5) * V;
    let reach = s.fauna.config.founder(C).body_at(HOUND_BODY).length_m + V;
    assert!(3.0 * V <= reach, "fixture: the body is in its jaws");
    s.hold(h, c);
    s.fauna.side_mut(|t| t.hounds.get_mut(&h).unwrap().dragging = true);
    s.carry();
    let new = s.carcasses()[0].4.faces.clone();
    let gone: Vec<Site> = old.iter().copied().filter(|f| !new.contains(f)).collect();
    assert!(!gone.is_empty(), "fixture: it left some of its old faces");
    let mineral = |s: &Scene, f: Site| s.flora.view().ground_at(f).map_or(0.0, |g| g.mineral);
    let before: Vec<f64> = new.iter().chain(&gone).map(|&f| mineral(&s, f)).collect();
    let flora = &mut s.flora;
    s.fauna.lane(|cx| crate::remains::decay(cx, flora, 2.0));
    let after: Vec<f64> = new.iter().chain(&gone).map(|&f| mineral(&s, f)).collect();
    for (k, f) in new.iter().enumerate() {
        assert!(after[k] > before[k], "its mineral sheds under it now, {f:?}: {} -> {}", before[k], after[k]);
    }
    for (k, f) in gone.iter().enumerate() {
        let k = new.len() + k;
        assert_eq!(after[k], before[k], "nothing sheds where it lay, {f:?}");
    }
}

/// One thread and four step a drag to the same bytes, flora included.
#[test]
fn a_drag_steps_the_same_on_one_thread_and_four() {
    let make = || {
        let mut s = scene(2, 18.0, 1.5, 0.5);
        let (a, b) = (s.hounds[0], s.hounds[1]);
        let kill = at(DEN_X + 40);
        let c = s.carcass(kill, 300.0, 300.0);
        s.stand(a, kill);
        s.stand(b, at(DEN_X + 41));
        s.hold(a, c);
        s
    };
    let (mut s1, mut s4) = (make(), make());
    let start = s1.carcasses()[0].0;
    for tick in 0..60 {
        s1.fauna.step_with(&s1.world, &mut s1.flora, 1);
        s4.fauna.step_with(&s4.world, &mut s4.flora, 4);
        assert!(s1.fauna.bodies_agree() && s1.fauna.sides_agree(), "tick {tick}: one thread");
        assert!(s4.fauna.bodies_agree() && s4.fauna.sides_agree(), "tick {tick}: four threads");
        assert_eq!(s1.carcasses(), s4.carcasses(), "tick {tick}: the carcasses differ");
    }
    assert!(s1.carcasses()[0].0 != start, "fixture: the carcass moved");
    assert!(s1.fauna.save() == s4.fauna.save(), "the saves differ at 1 and 4 threads");
}

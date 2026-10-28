//! Independent requirements for the Veilhound's temporary way-out hold.
//! Only observations and action results are asserted; no expiry value is injected.
use super::super::*;
use crate::{Command, FaunaConfig, Founder, Pose, StartingStores};
use cubarium_voxel::{Command as Edit, Config, Material, World};
use cubarium_voxel_flora::Site;

const F: Founder = Founder::Chorister;
const V: f64 = 0.25;
const WALK: Actions = Actions {
    forward: 1.0,
    turn: 0.0,
    feed: 1.0,
};
const REST: Actions = Actions {
    forward: 0.0,
    turn: 0.0,
    feed: 1.0,
};

struct Edge {
    world: World,
    fauna: Fauna,
    id: u64,
    index: usize,
    beside: Site,
    on: Site,
    period: u64,
}

impl Edge {
    fn new() -> Self {
        let mut world = World::empty(Config {
            width: 48,
            depth: 16,
            height: 18,
            voxel_m: V,
            ..Config::default()
        });
        for z in 0..16 {
            for x in 0..48 {
                for y in 1..=if x >= 32 { 14 } else { 2 } {
                    world.apply(Edit::SetMaterial {
                        x,
                        y,
                        z,
                        material: Material::Soil,
                    });
                }
            }
        }
        let mut cfg = FaunaConfig::default();
        cfg.teachers.motor_refused = 0.5;
        let pack = cfg.founders[F.index()].pack.as_mut().unwrap();
        pack.pack_size = 1;
        pack.pit_search_m = 3.0;
        let mut fauna = Fauna::new(cfg);
        assert!(fauna.apply(
            &world,
            Command::FoundPack {
                den: Site { x: 8, y: 2, z: 8 },
                founder: F,
                stores: StartingStores::FULL,
                heading_rad: std::f64::consts::FRAC_PI_2,
            }
        ));
        let index = fauna
            .animals()
            .iter()
            .position(|a| a.pack.is_some_and(|p| !p.pup))
            .unwrap();
        let a = fauna.animals()[index];
        let period = fauna.config.manifest(F).cadence_ticks().max(1);
        let phys = fauna.config.founder(F);
        let (radius, _) = node_radii(&phys.body_at(a.body), &phys.hunter.unwrap(), V);
        let view = world.view();
        let graph = fauna.pack_routes(&view, F);
        let beside = (12..32)
            .rev()
            .map(|x| Site { x, y: 2, z: 8 })
            .find(|&s| {
                graph.face(s).is_none() && graph.node_near(s, centre(s, V), radius).is_some()
            })
            .expect("fixture: supported face beside a reachable graph node");
        let on = (8..beside.x)
            .rev()
            .map(|x| Site { x, y: 2, z: 8 })
            .find(|&s| graph.face(s).is_some())
            .expect("fixture: graph face");
        Self {
            world,
            fauna,
            id: a.id,
            index,
            beside,
            on,
            period,
        }
    }

    fn stand(&mut self, site: Site, delivered: f64) {
        let mut a = self.fauna.body_mut(self.id);
        let (x, z) = centre(site, V);
        a.site = site;
        a.pose = Pose {
            x,
            z,
            y_m: crate::surface_m(site.y, V),
            heading_rad: std::f64::consts::FRAC_PI_2,
        };
        a.founder_state.feedback.attempted_equivalent = 1.0;
        a.founder_state.feedback.delivered_equivalent = delivered;
    }

    fn ask(&mut self, act: Actions) -> Option<Actions> {
        self.fauna
            .lane(|cx| out_of_pit(cx, self.index, &self.world.view(), act))
    }

    fn begin(&mut self) -> Actions {
        self.stand(self.beside, 0.0);
        self.ask(WALK)
            .expect("refused beside the graph: a way out exists")
    }
}

#[test]
fn held_still_way_out_survives_delivered_intervals() {
    let mut e = Edge::new();
    let first = e.begin();
    assert_ne!(
        first.turn, WALK.turn,
        "the way out turns away from the riser"
    );
    assert_eq!(first.feed, 0.0);
    // Longer than the initial lease: each actual escape interval must renew it.
    for _ in 0..6 {
        e.fauna.tick += e.period;
        e.stand(e.beside, 1.0);
        let next = e
            .ask(WALK)
            .expect("delivered escape interval must not restore the tactic's walk");
        assert_eq!(
            [next.forward, next.turn, next.feed],
            [first.forward, first.turn, first.feed]
        );
    }
}

#[test]
fn held_still_node_face_clears_and_free_bodies_stay_free() {
    let mut e = Edge::new();
    for site in [e.on, e.beside] {
        e.stand(site, 1.0);
        assert!(
            e.ask(WALK).is_none(),
            "never wedged: the tactic keeps its walk"
        );
    }
    e.begin();
    e.fauna.tick += e.period;
    e.stand(e.on, 1.0);
    assert!(
        e.ask(WALK).is_none(),
        "on a node face the tactic keeps its walk"
    );
    // Return beside it before the old lease could expire: this detects a missing clear.
    e.stand(e.beside, 1.0);
    assert!(
        e.ask(WALK).is_none(),
        "reaching a node must clear the old hold immediately"
    );
}

#[test]
fn held_still_two_period_gap_and_nonwalking_calls_expire() {
    for consult_rest in [false, true] {
        let mut e = Edge::new();
        e.begin();
        e.stand(e.beside, 1.0);
        e.fauna.tick += e.period;
        if consult_rest {
            assert!(
                e.ask(REST).is_none(),
                "feeding in place is not a way-out walk"
            );
        }
        e.fauna.tick += e.period;
        // At the boundary, a <= comparison would renew the hold forever on these calls.
        for _ in 0..3 {
            assert!(
                e.ask(WALK).is_none(),
                "two periods without walking the way out must expire it (rest={consult_rest})"
            );
            e.fauna.tick += 2 * e.period;
        }
    }
}

#[test]
fn held_still_no_way_found_does_not_renew() {
    let mut e = Edge::new();
    e.begin();
    e.stand(e.beside, 1.0);
    e.fauna.tick += e.period;
    // Off any supported face (mid-air over the floor), with a one-column search, the hold
    // body finds no way onto the graph.
    let set_reach = |e: &mut Edge, m: f64| {
        std::sync::Arc::make_mut(&mut e.fauna.config).founders[F.index()].pack.as_mut().unwrap().pit_search_m = m;
    };
    set_reach(&mut e, 0.01);
    e.stand(Site { x: 20, y: 10, z: 8 }, 1.0);
    assert!(e.ask(WALK).is_none(), "fixture: no way onto the graph from here");
    set_reach(&mut e, 3.0);
    e.stand(e.beside, 1.0);
    e.fauna.tick += e.period;
    assert!(
        e.ask(WALK).is_none(),
        "an unsuccessful way-out search must not renew the hold"
    );
}

#[test]
fn held_still_save_omits_hold_and_its_field() {
    let mut e = Edge::new();
    e.begin();
    e.stand(e.beside, 1.0);
    let held_save = e.fauna.save();
    let mut loaded = Fauna::load(&held_save).expect("held body save loads");
    assert!(
        loaded
            .lane(|cx| out_of_pit(cx, e.index, &e.world.view(), WALK))
            .is_none(),
        "save/load must not carry the escape hold"
    );
    e.fauna.lane(|cx| {
        cx.side.pit_escape.remove(&e.id);
    });
    assert_eq!(
        held_save,
        e.fauna.save(),
        "session hold must not change saved bytes"
    );
    let fields = serde_json::to_value(crate::side::SavedSides::default()).unwrap();
    assert!(
        fields.get("pit_escape").is_none(),
        "session hold must not add even an empty positional save field"
    );
}

use super::*;
use bevy_ecs::{entity::Entity, system::SystemState};
use cubarium_voxel::{Command as WorldCommand, Config, Material, World};
use cubarium_voxel_fauna::{BodySpec, Fauna, FaunaConfig, FaunaParam, Founder, Horizon, Placed, Spot};
use cubarium_voxel_flora::{Command as FloraCommand, FloraConfig, Species, Taken};

use crate::designate::{Delivery, Designation};
use crate::jobs::{Job, JobKind};
use crate::ops::ColonyRequests;
use crate::{Carry, ColonyState};

const SITE: Site = Site { x: 4, y: 1, z: 4 };
const VOXEL_M: f64 = 0.25;
const AT: [f64; 3] = [4.5 * VOXEL_M, 2.0 * VOXEL_M, 4.5 * VOXEL_M];
const UNDER_FRUIT: f64 = 1.0 / 1024.0;
const TOP_FRUIT: f64 = 2.0 * UNDER_FRUIT;
const MINERAL_FRACTION: f64 = 0.125;
const ENERGY_DENSITY: f64 = 4.0;

struct Fixture {
    world: World,
    flora: Flora,
    fauna: Fauna,
    colonist: u64,
}

impl Fixture {
    fn new(top_fruit: f64) -> Self {
        let mut world = World::empty(Config {
            width: 8, height: 8, depth: 8, voxel_m: VOXEL_M, ..Config::default()
        });
        for x in 0..8 {
            for z in 0..8 {
                world.apply(WorldCommand::SetMaterial { x, y: SITE.y, z, material: Material::Soil });
            }
        }

        let mut config = FloraConfig::default();
        config.vaulttree.crown_height_m = [2.0; 2];
        config.bloomcrown.crown_height_m = [0.25; 2];
        config.bloomcrown.fruit_mineral_fraction = MINERAL_FRACTION;
        config.bloomcrown.energy_density = ENERGY_DENSITY;
        let mut flora = Flora::new(config.clone());
        assert!(flora.apply(&world, FloraCommand::Seed {
            x: i64::from(SITE.x), z: SITE.z, species: Species::Vaulttree, wood: config.vaulttree.wood_max,
        }));
        assert!(flora.apply(&world, FloraCommand::SeedBeneath {
            site: SITE, species: Species::Bloomcrown, wood: config.bloomcrown.wood_max,
        }));
        assert_eq!(flora.view().stand_at(SITE).unwrap().species, Species::Vaulttree);
        assert_eq!(flora.view().understorey_at(SITE).unwrap().species, Species::Bloomcrown);
        // Seed the fixture's crop stocks directly through the flora document.
        let mut doc = serde_json::to_value(&flora).unwrap();
        doc["stands"][0]["fruit"] = top_fruit.into();
        doc["stands"][1]["fruit"] = UNDER_FRUIT.into();
        doc["stands"][1]["mineral"] = 1.0.into();
        flora = serde_json::from_value(doc).unwrap();
        flora.set_config_rebinned(config);

        let mut fauna = Fauna::new(FaunaConfig::default());
        let Placed::Body { id: colonist, .. } = fauna
            .place_body(&world, &flora, Founder::Colonist, Spot::Face(SITE), BodySpec::default())
            .unwrap()
        else {
            panic!("fixture needs a colonist body");
        };
        crate::make_colonist(&mut fauna, colonist).unwrap();
        let body = fauna.view().animal(colonist).unwrap().body;
        let knobs = &mut fauna.config_mut().settlement;
        knobs.trip_margin = 0.0;
        knobs.gather.carry_body_fraction = 2.0 * TOP_FRUIT / body;
        knobs.gather.fruit_s_per_org = 2.0 / (UNDER_FRUIT * f64::from(TICK_HZ));
        Self { world, flora, fauna, colonist }
    }

    fn plan_take(&mut self, work_ticks: u32) -> Request {
        let config = self.fauna.config().clone();
        let mut state = ColonyState::default();
        state.designations.push(Designation::new(
            1, DesignationKind::Gather { sites: vec![SITE] }, 0, 1, Delivery::Instant,
        ));
        let ecs = self.fauna.ecs_mut();
        let mut params = SystemState::<FaunaParam>::new(ecs);
        let mut fauna = params.get_mut(ecs).unwrap();
        let view = fauna.ext_view();
        let body = *view.body(self.colonist).unwrap();
        let cx = Ctx {
            view,
            world: self.world.view(),
            flora: &self.flora,
            config: &config,
            knobs: &config.settlement,
            tick: 0,
            voxel_m: VOXEL_M,
            wrap: self.world.config().wrap_m(),
            horizon: Horizon::NOON,
            day_s: self.world.config().day.day_s(),
        };
        let frozen = Frozen { cx: &cx, state: &state, routes: &Default::default() };
        let mut seat = Seat {
            id: self.colonist,
            entity: Entity::PLACEHOLDER,
            job: Job {
                kind: JobKind::Gather,
                phase: Phase::Work,
                designation: Some(1),
                target: Some(Target::Site([SITE.x, SITE.y, SITE.z])),
                progress: f64::from(work_ticks - 2) / f64::from(TICK_HZ),
                ..Job::default()
            },
            body,
            carry: Carry::default(),
            fleeing: false,
            wary: Default::default(),
            practice: Default::default(),
            urge: Default::default(),
        };
        let mut out = Vec::new();
        plan(&frozen, &seat, &body, &mut out);
        assert!(!out.iter().any(|o| matches!(o, Out::Request(_))), "one tick of work remains");
        seat.job = out.drain(..).find_map(|o| match o {
            Out::Job(job) => Some(job),
            _ => None,
        }).expect("the job advanced its work");
        plan(&frozen, &seat, &body, &mut out);
        out.into_iter().find_map(|o| match o {
            Out::Request(request) => Some(request),
            _ => None,
        }).expect("the crop's work time elapsed")
    }

    fn commit(&mut self, request: Request) -> Outcome {
        let generation = crate::colonist(&self.fauna, self.colonist).unwrap().1.generation;
        let ecs = self.fauna.ecs_mut();
        let mut state = ecs.resource_mut::<ColonyState>();
        let id = state.ids.take();
        state.ops.0.insert(id, Op {
            id, colonist: Some(self.colonist), generation, request, at: AT, stock: None,
            tick: 0, deferred_since: None,
        });
        ecs.resource_mut::<ColonyRequests>().0.push(id);
        crate::commit::commit(ecs, &mut self.world, &mut self.flora);
        ecs.resource::<ColonyState>().receipts.0[&id].outcome
    }

    fn load(&self) -> Option<Held> {
        crate::colonist(&self.fauna, self.colonist).unwrap().2.load
    }
}

#[test]
fn understorey_fruit_makes_a_site_available() {
    let f = Fixture::new(0.0);
    assert!(available(&f.flora, SITE));
    assert!(crate::brush::gather(&f.flora, SITE));
    assert_eq!(holds(&f.flora, SITE, BioFood::Fruit).0, UNDER_FRUIT);
}

#[test]
fn an_understorey_take_goes_to_hands_and_both_ledgers() {
    let mut f = Fixture::new(0.0);
    let id = f.flora.view().understorey_at(SITE).unwrap().id;
    let request = f.plan_take(2);
    assert_eq!(request, Request::Take { site: SITE, stand: id });
    let expected = Taken {
        organic: UNDER_FRUIT,
        mineral: MINERAL_FRACTION * UNDER_FRUIT,
        energy: ENERGY_DENSITY * UNDER_FRUIT,
    };
    let Outcome::Committed(amounts) = f.commit(request) else { panic!("the understorey take must commit") };
    let held = f.load().expect("the fruit is in the colonist's hands");
    assert_eq!(amounts.stock, Some(held.id));
    assert_eq!(amounts.taken, expected);
    assert_eq!(held.stock, Stock::bio(BioFood::Fruit, expected));
    assert_eq!(crate::state(&f.fauna).ledger.from_flora, expected);
    let v = f.flora.view();
    assert_eq!(v.understorey_at(SITE).unwrap().fruit, 0.0);
    let l = v.ledger;
    assert_eq!(
        [l.colony_organic_out, l.colony_mineral_out, l.colony_energy_out],
        [expected.organic, expected.mineral, expected.energy],
    );
    assert_eq!([l.consumed_organic_out, l.consumed_mineral_out, l.consumed_energy_out], [0.0; 3]);
}

#[test]
fn the_top_crop_is_taken_first_when_both_plants_have_fruit() {
    let mut f = Fixture::new(TOP_FRUIT);
    let id = f.flora.view().stand_at(SITE).unwrap().id;
    assert_eq!(holds(&f.flora, SITE, BioFood::Fruit).0, TOP_FRUIT + UNDER_FRUIT);
    let request = f.plan_take(4);
    assert_eq!(request, Request::Take { site: SITE, stand: id });
    let Outcome::Committed(amounts) = f.commit(request) else { panic!("the top crop take must commit") };
    assert_eq!(amounts.taken.organic, TOP_FRUIT);
    let v = f.flora.view();
    assert_eq!(v.stand_at(SITE).unwrap().fruit, 0.0);
    assert_eq!(v.understorey_at(SITE).unwrap().fruit, UNDER_FRUIT);
}

#[test]
fn a_take_for_an_id_on_neither_layer_is_target_gone() {
    let mut f = Fixture::new(TOP_FRUIT);
    let missing = f.flora.view().stands_on(SITE).iter().map(|s| s.id).max().unwrap() + 1;
    assert_eq!(
        f.commit(Request::Take { site: SITE, stand: missing }),
        Outcome::Rejected(Reject::TargetGone),
    );
    assert!(f.load().is_none());
    assert_eq!(crate::state(&f.fauna).ledger.from_flora, Taken::default());
    let v = f.flora.view();
    assert_eq!(v.stand_at(SITE).unwrap().fruit, TOP_FRUIT);
    assert_eq!(v.understorey_at(SITE).unwrap().fruit, UNDER_FRUIT);
}

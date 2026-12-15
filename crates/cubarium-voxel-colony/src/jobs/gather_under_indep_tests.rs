use super::{available, holds, plan, Source, DEAD_WOOD, VINE};
use bevy_ecs::{entity::Entity, system::SystemState};
use cubarium_voxel::{Command as WorldCommand, Config, Material, World};
use cubarium_voxel_fauna::{BodySpec, Fauna, FaunaConfig, FaunaParam, Founder, Horizon, Placed, Spot};
use cubarium_voxel_flora::{
    Command as FloraCommand, Deposit, DepositKind, Face, FaceDir, FaceLayer, Flora, FloraConfig,
    Site, Species, SpurPhase, Taken, VineSeed,
};

use crate::boundary::{Ctx, Frozen, Out, Seat};
use crate::jobs::{Job, JobKind, Phase};
use crate::ops::{ColonyRequests, Op, OpId, Outcome, Reject, Request};
use crate::stock::{BioFood, Held, Stock};
use crate::ColonyState;

const SITE: Site = Site { x: 4, y: 1, z: 4 };
const OTHER: Site = Site { x: 5, ..SITE };
const VOXEL_M: f64 = 0.25;
const AT: [f64; 3] = [4.5 * VOXEL_M, 2.0 * VOXEL_M, 4.5 * VOXEL_M];
const MINERAL_PER_FRUIT: f64 = 0.25;
const ENERGY_PER_FRUIT: f64 = 8.0;
const WEST: Face = Face { x: SITE.x, y: SITE.y, z: SITE.z, dir: FaceDir::NegX };
const NORTH: Face = Face { dir: FaceDir::NegZ, ..WEST };

struct Fixture {
    world: World,
    flora: Flora,
    fauna: Fauna,
    colonist: u64,
    designation: u64,
}

impl Fixture {
    fn new() -> Self {
        let mut world = World::empty(Config {
            width: 8,
            height: 8,
            depth: 8,
            voxel_m: VOXEL_M,
            soil_hold_deg: 0.0,
            ..Config::default()
        });
        for site in [SITE, OTHER, Site { x: 3, y: 0, ..SITE }, Site { z: 3, y: 0, ..SITE }] {
            world.apply(WorldCommand::SetMaterial {
                x: i64::from(site.x),
                y: site.y,
                z: site.z,
                material: Material::Soil,
            });
        }
        let mut config = FloraConfig::default();
        config.vaulttree.crown_height_m = [2.0; 2];
        config.bloomcrown.crown_height_m = [0.25; 2];
        for plant in [&mut config.vaulttree, &mut config.bloomcrown] {
            plant.fruit_mineral_fraction = MINERAL_PER_FRUIT;
            plant.energy_density = ENERGY_PER_FRUIT;
        }
        config.latticevine.mineral_fraction = 0.0;
        config.latticevine.energy_density = ENERGY_PER_FRUIT;
        let flora = Flora::new(config);

        let mut config = FaunaConfig::default();
        config.settlement.trip_margin = 0.0;
        config.settlement.gather.fruit_s_per_org = 0.0;
        config.settlement.gather.wood_s_per_org = 0.0;
        let mut fauna = Fauna::new(config);
        let spec = BodySpec { fullness: Some(1.0), ..BodySpec::default() };
        let Placed::Body { id: colonist, .. } = fauna
            .place_body(&world, &flora, Founder::Colonist, Spot::Face(SITE), spec)
            .unwrap()
        else {
            panic!("fixture needs a colonist body");
        };
        crate::make_colonist(&mut fauna, colonist).unwrap();
        let designation = super::designate(&mut fauna, vec![SITE]).unwrap();
        Self { world, flora, fauna, colonist, designation }
    }

    fn plant(&mut self, site: Site, layer: FaceLayer, species: Species) {
        let wood = self.flora.view().config.species(species).wood_max;
        let command = if layer == FaceLayer::Under {
            FloraCommand::SeedBeneath { site, species, wood }
        } else {
            FloraCommand::SeedOnFace { site, species, wood }
        };
        assert!(self.flora.apply(&self.world, command), "seed {species:?} on {site:?}");
    }

    fn set_fruit(&mut self, site: Site, layer: FaceLayer, fruit: f64) -> u64 {
        let view = self.flora.view();
        let id = view.stand_in(site, layer).unwrap().id;
        let config = view.config.clone();
        let mut doc = serde_json::to_value(&self.flora).unwrap();
        let stand = doc["stands"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|stand| stand["id"].as_u64() == Some(id))
            .unwrap();
        stand["fruit"] = fruit.into();
        stand["mineral"] = (1.0 + MINERAL_PER_FRUIT * fruit).into();
        self.flora = serde_json::from_value(doc).unwrap();
        self.flora.set_config_rebinned(config);
        id
    }

    fn two_plants(&mut self, top: f64, under: f64) -> (u64, u64) {
        self.plant(SITE, FaceLayer::Plant, Species::Vaulttree);
        self.plant(SITE, FaceLayer::Under, Species::Bloomcrown);
        (
            self.set_fruit(SITE, FaceLayer::Plant, top),
            self.set_fruit(SITE, FaceLayer::Under, under),
        )
    }

    fn add_beads(&mut self, west: f64, north: f64) {
        for (face, root, stock) in [
            (WEST, Site { x: 3, y: 0, ..SITE }, west),
            (NORTH, Site { z: 3, y: 0, ..SITE }, north),
        ] {
            self.flora
                .seed_vine(&self.world, VineSeed { root, first: face, reserve: 0.0, lineage: None })
                .expect("fixture vine has a root beside the gather site");
            assert!(self.flora.set_spur(face, SpurPhase::Fruit, stock));
        }
    }

    fn beads(&self) -> [f64; 2] {
        [WEST, NORTH].map(|face| self.flora.spur_stock(face, SpurPhase::Fruit))
    }

    fn capacity(&self) -> f64 {
        let body = self.fauna.view().animal(self.colonist).unwrap().body;
        self.fauna.config().settlement.carry_load(body)
    }

    fn load(&self) -> Option<Held> {
        crate::colonist(&self.fauna, self.colonist).unwrap().2.load
    }

    fn travel_job(&self) -> Job {
        Job {
            kind: JobKind::Gather,
            phase: Phase::Travel,
            designation: Some(self.designation),
            ..Job::default()
        }
    }

    fn plan_step(&mut self, job: Job) -> Vec<Out> {
        let config = self.fauna.config().clone();
        let state = crate::state(&self.fauna);
        let carry = crate::colonist(&self.fauna, self.colonist).unwrap().2;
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
        let seat = Seat {
            id: self.colonist,
            entity: Entity::PLACEHOLDER,
            job,
            body,
            carry,
            fleeing: false,
            wary: Default::default(),
            practice: Default::default(),
            urge: Default::default(),
        };
        let mut out = Vec::new();
        plan(&frozen, &seat, &body, &mut out);
        out
    }

    fn planned_take(&mut self, job: Job, stand: u64) -> (Job, Request) {
        let out = self.plan_step(job);
        let waiting = next_job(&out, Phase::Await);
        let requests: Vec<_> = out.into_iter().filter_map(|output| match output {
            Out::Request(request) => Some(request),
            _ => None,
        }).collect();
        assert_eq!(requests, [Request::Take { site: SITE, stand }]);
        (waiting, requests.into_iter().next().unwrap())
    }

    fn commit(&mut self, request: Request) -> (OpId, Outcome) {
        let generation = crate::colonist(&self.fauna, self.colonist).unwrap().1.generation;
        let ecs = self.fauna.ecs_mut();
        let mut state = ecs.resource_mut::<ColonyState>();
        let id = state.ids.take();
        state.ops.0.insert(id, Op {
            id,
            colonist: Some(self.colonist),
            generation,
            request,
            at: AT,
            stock: None,
            tick: 0,
            deferred_since: None,
        });
        ecs.resource_mut::<ColonyRequests>().0.push(id);
        crate::commit::commit(ecs, &mut self.world, &mut self.flora);
        (id, ecs.resource::<ColonyState>().receipts.0[&id].outcome)
    }

    fn assert_booked(&self, expected: Taken) {
        assert_eq!(crate::state(&self.fauna).ledger.from_flora, expected);
        let l = self.flora.view().ledger;
        assert_eq!(
            [l.colony_organic_out, l.colony_mineral_out, l.colony_energy_out],
            [expected.organic, expected.mineral, expected.energy],
        );
        assert_eq!([l.consumed_organic_out, l.consumed_mineral_out, l.consumed_energy_out], [0.0; 3]);
    }

    fn assert_transfer(&self, outcome: Outcome, food: BioFood, take: Taken, total: Taken) {
        let Outcome::Committed(amounts) = outcome else {
            panic!("expected committed {food:?} take, got {outcome:?}");
        };
        assert_eq!(amounts.taken, take);
        let held = self.load().expect("the take reaches the colonist's hands");
        assert_eq!(amounts.stock, Some(held.id));
        assert_eq!(held.stock, Stock::bio(food, total));
        self.assert_booked(total);
    }
}

fn next_job(out: &[Out], phase: Phase) -> Job {
    let next = out.iter().find_map(|output| match output {
        Out::Job(job) => Some(*job),
        _ => None,
    }).expect("the gather job advances");
    assert_eq!(next.phase, phase);
    next
}

fn fruit(organic: f64) -> Taken {
    Taken { organic, mineral: MINERAL_PER_FRUIT * organic, energy: ENERGY_PER_FRUIT * organic }
}

#[test]
fn pending_take_follows_demoted_stand() {
    let mut f = Fixture::new();
    let crop = f.capacity() / 4.0;
    f.plant(SITE, FaceLayer::Plant, Species::Bloomcrown);
    let named = f.set_fruit(SITE, FaceLayer::Plant, crop);
    let (_, request) = f.planned_take(f.travel_job(), named);

    // The taller recruit takes the top slot and the original stand keeps its id beneath.
    f.plant(SITE, FaceLayer::Under, Species::Vaulttree);
    let rival = f.set_fruit(SITE, FaceLayer::Plant, 2.0 * crop);
    assert_ne!(rival, named);
    assert_eq!(f.flora.view().understorey_at(SITE).unwrap().id, named);
    let (_, outcome) = f.commit(request);
    f.assert_transfer(outcome, BioFood::Fruit, fruit(crop), fruit(crop));
    let view = f.flora.view();
    assert_eq!(view.understorey_at(SITE).unwrap().fruit, 0.0);
    assert_eq!(view.stand_at(SITE).unwrap().fruit, 2.0 * crop);
}

#[test]
fn successive_takes_conserve_both_crops() {
    let mut f = Fixture::new();
    let capacity = f.capacity();
    let top = capacity / 4.0;
    let under = capacity;
    let beads = [capacity / 2.0, capacity / 8.0];
    let (top_id, under_id) = f.two_plants(top, under);
    f.add_beads(beads[0], beads[1]);
    assert_eq!(
        holds(&f.flora, SITE, BioFood::Fruit),
        (top + under + (beads[0] + beads[1]), Some(Source::Stand(top_id))),
    );

    let (mut waiting, request) = f.planned_take(f.travel_job(), top_id);
    let (op, outcome) = f.commit(request);
    f.assert_transfer(outcome, BioFood::Fruit, fruit(top), fruit(top));
    let view = f.flora.view();
    assert_eq!(view.stand_at(SITE).unwrap().fruit, 0.0);
    assert_eq!(view.understorey_at(SITE).unwrap().fruit, under);
    assert_eq!(f.beads(), beads);

    waiting.op = Some(op);
    let travel = next_job(&f.plan_step(waiting), Phase::Travel);
    let (_, request) = f.planned_take(travel, under_id);
    let second = under.min(capacity - top);
    let (_, outcome) = f.commit(request);
    f.assert_transfer(outcome, BioFood::Fruit, fruit(second), fruit(top + second));
    let view = f.flora.view();
    assert_eq!(view.stand_at(SITE).unwrap().fruit, 0.0);
    assert_eq!(view.understorey_at(SITE).unwrap().fruit, under - second);
    assert_eq!(f.beads(), beads);
    assert_eq!(under, view.understorey_at(SITE).unwrap().fruit + second);
}

#[test]
fn empty_crops_fall_back_to_vine_beads() {
    for has_plants in [true, false] {
        let mut f = Fixture::new();
        if has_plants {
            f.two_plants(0.0, 0.0);
        }
        let beads = f.capacity() / 4.0;
        f.add_beads(beads, 2.0 * beads);
        let total = 3.0 * beads;
        assert!(available(&f.flora, SITE));
        assert_eq!(holds(&f.flora, SITE, BioFood::Fruit), (total, Some(Source::Vine)));
        let (_, request) = f.planned_take(f.travel_job(), VINE);
        let (_, outcome) = f.commit(request);
        let expected = Taken { organic: total, mineral: 0.0, energy: ENERGY_PER_FRUIT * total };
        f.assert_transfer(outcome, BioFood::Fruit, expected, expected);
        assert_eq!(f.beads(), [0.0; 2]);
        assert!(!available(&f.flora, SITE));
    }
}

#[test]
fn fungus_and_offsite_ids_leave_stock_untouched() {
    let mut f = Fixture::new();
    let crop = f.capacity() / 4.0;
    f.two_plants(crop, crop);
    f.plant(SITE, FaceLayer::Fungus, Species::Glowcap);
    f.plant(OTHER, FaceLayer::Plant, Species::Bloomcrown);
    // Give the fungus a synthetic crop so treating it as a plant could withdraw stock.
    let fungus = f.set_fruit(SITE, FaceLayer::Fungus, crop);
    let offsite = f.set_fruit(OTHER, FaceLayer::Plant, 2.0 * crop);
    assert_eq!(holds(&f.flora, SITE, BioFood::Fruit).0, 2.0 * crop);
    let before = serde_json::to_value(&f.flora).unwrap();
    let items = crate::state(&f.fauna).items;

    for stand in [fungus, offsite] {
        let (_, outcome) = f.commit(Request::Take { site: SITE, stand });
        assert_eq!(outcome, Outcome::Rejected(Reject::TargetGone), "stand {stand}");
        assert!(f.load().is_none());
        assert_eq!(crate::state(&f.fauna).items, items);
        f.assert_booked(Taken::default());
        assert_eq!(serde_json::to_value(&f.flora).unwrap(), before, "stand {stand} changed flora");
    }
}

#[test]
fn top_only_take_is_limited_by_carry_room() {
    let mut f = Fixture::new();
    let capacity = f.capacity();
    let crop = 2.0 * capacity;
    f.plant(SITE, FaceLayer::Plant, Species::Bloomcrown);
    let top = f.set_fruit(SITE, FaceLayer::Plant, crop);
    assert!(available(&f.flora, SITE));
    assert_eq!(holds(&f.flora, SITE, BioFood::Fruit), (crop, Some(Source::Stand(top))));
    let (_, request) = f.planned_take(f.travel_job(), top);
    let (_, outcome) = f.commit(request);
    f.assert_transfer(outcome, BioFood::Fruit, fruit(capacity), fruit(capacity));
    assert_eq!(f.flora.view().stand_at(SITE).unwrap().fruit, crop - capacity);
}

#[test]
fn dead_wood_take_is_proportional_to_the_log() {
    let mut f = Fixture::new();
    let load = f.capacity();
    let log = Deposit { kind: DepositKind::DeadWood, organic: 2.0 * load, mineral: 0.5, energy: 4.0 };
    assert!(f.flora.deposit(SITE, log));
    assert!(available(&f.flora, SITE));
    assert_eq!(holds(&f.flora, SITE, BioFood::Wood), (log.organic, Some(Source::DeadWood)));
    let (_, request) = f.planned_take(f.travel_job(), DEAD_WOOD);
    let (_, outcome) = f.commit(request);
    let share = load / log.organic;
    let expected = Taken { organic: load, mineral: share * log.mineral, energy: share * log.energy };
    f.assert_transfer(outcome, BioFood::Wood, expected, expected);
    let ground = f.flora.view().ground_at(SITE).unwrap();
    assert_eq!(ground.dead_wood, log.organic - expected.organic);
    assert_eq!(ground.dead_wood_mineral, log.mineral - expected.mineral);
    assert_eq!(ground.dead_wood_energy, log.energy - expected.energy);
}

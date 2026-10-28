//! Independent YOUNG-GROWTH oracles: held tissue cannot sate a body. All quantities
//! below are fixture inputs or hand-worked consequences of that requirement.

use crate::controller::{Actions, Controller, Response};
use crate::step::maintenance::hunger;
use crate::{
    Activity, Animal, Command, Fauna, FaunaConfig, Food, Founder, SpeciesConfig, StartingStores,
    State,
};
use cubarium_voxel::weather::DayClock;
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::{Flora, FloraConfig};

fn config() -> FaunaConfig {
    let mut c = FaunaConfig::default();
    c.life.day_line = 0.4;
    for (lineage, floor, reserve_cap) in
        [(Founder::Browser, 0.5, 4.0), (Founder::Blind, 0.125, 1.0)]
    {
        let p = &mut c.founders[lineage.index()];
        p.core.body_min = 1.0;
        p.core.body_max = 8.0;
        p.core.birth_body = 5.0;
        p.core.birth_cost = 2.0;
        p.core.reproduction.egg_organic = 2.0;
        p.core.reserve_cap = reserve_cap;
        p.core.growth_reserve_floor = floor;
        p.core.growth_max_per_s = 0.0;
        p.core.maintenance_per_s = 0.0;
        p.core.lifespan_median_s = 0.0;
        p.active = Activity::Diurnal;
        p.lure_daylight = false;
        p.wake_hunger = 0.9;
        p.emergency_clear_hunger = 0.7;
        p.temperament = crate::TemperamentTable::inert();
        p.adult_length_m = 0.25;
        p.adult_width_m = 0.125;
        p.adult_height_m = 0.125;
        p.gut.stomach_k = 0.25;
        p.gut.s0 = 0.125;
        p.gut.full_tolerance = 0.9375;
        p.gut.refill_gap = 0.125;
        p.gut.mass_exponent = 1.0;
        p.gut.digestion_s = [1e12; Food::COUNT];
        p.gut.bite_per_body_s = 0.0;
    }
    // A different placeholder table catches using the species instead of the lineage.
    c.frondgrazer.growth_reserve_floor = 0.875;
    c.frondgrazer.reserve_cap = 8.0;
    c
}

fn world(hour: f64) -> World {
    let mut w = World::empty(VoxelConfig {
        width: 24,
        height: 6,
        depth: 8,
        voxel_m: 0.25,
        seed: 17,
        day: DayClock {
            start_hour: hour,
            ..DayClock::default()
        },
        ..VoxelConfig::default()
    });
    for x in 0..24 {
        for z in 0..8 {
            for y in 1..=2 {
                w.apply(WorldCommand::SetMaterial {
                    x,
                    y,
                    z,
                    material: Material::Soil,
                });
            }
        }
    }
    w
}

struct Still;
impl Controller for Still {
    fn drive(&mut self, _: &[f64]) -> Response {
        Response::Bounded(Actions::REST)
    }
    fn reset(&mut self) {}
}

fn put(
    f: &mut Fauna,
    w: &World,
    lineage: Founder,
    body: f64,
    reserve_fraction: f64,
    brood_fraction: f64,
) -> u64 {
    let slot = f.animals().len();
    let p = *f.config().founder(lineage);
    assert!(f.apply(
        w,
        Command::IntroduceFounder {
            x: 2 + 3 * (slot % 7) as i64,
            z: 1 + (slot / 7) as u32,
            founder: lineage,
            stores: StartingStores {
                body: body / p.core.body_max,
                reserve: reserve_fraction
            },
            heading_rad: 0.0,
        }
    ));
    let id = f.animals().last().unwrap().id;
    {
        let mut a = f.body_mut(id);
        a.reproduction.brood = brood_fraction * p.core.reserve_of(body);
        a.reproduction.refractory_ticks = 100;
        a.emergency = false;
        a.eating = false;
        a.state = State::Resting;
        a.stomach = Default::default();
        a.stomach.pools[Food::Foliage.index()].organic = 0.5 * p.gut.capacity(body);
    }
    assert!(f.set_controller(id, Box::new(Still)));
    id
}

fn reading_fixture() -> (Animal, SpeciesConfig) {
    let w = world(0.0);
    let mut f = Fauna::new(config());
    put(&mut f, &w, Founder::Browser, 2.0, 0.5, 0.0);
    let mut sc = f.config().founder(Founder::Browser).core;
    sc.growth_reserve_floor = 0.375;
    (f.animals()[0], sc)
}

fn reads(a: &Animal, sc: &SpeciesConfig, expected: f64) {
    let h = hunger(a, sc);
    assert!(
        h.is_finite() && (0.0..=1.0).contains(&h),
        "invalid hunger {h}"
    );
    assert_eq!(
        h,
        expected,
        "body {}, reserve {}, brood {}, cap {}, floor {}",
        a.body,
        a.reserve,
        a.reproduction.brood,
        sc.reserve_of(a.body),
        sc.growth_reserve_floor
    );
}

#[test]
fn held_buffers_overlap_and_only_surplus_sates() {
    let (mut a, sc) = reading_fixture();
    // Cap 8, growth hold 3. For example reserve 5 with brood 1 leaves 2 fed,
    // whereas brood 4 leaves 1 fed. Adding the holds gives the wrong answers.
    for (reserve, brood, expected) in [
        (0.0, 0.0, 1.0),
        (1.0, 0.0, 1.0),
        (3.0, 0.0, 1.0),
        (4.0, 0.0, 0.875),
        (7.0, 0.0, 0.5),
        (11.0, 0.0, 0.0),
        (14.0, 0.0, 0.0),
        (5.0, 1.0, 0.75),
        (5.0, 4.0, 0.875),
        (5.0, 5.0, 1.0),
        (5.0, 9.0, 1.0),
    ] {
        a.reserve = reserve;
        a.reproduction.brood = brood;
        reads(&a, &sc, expected);
    }
}

#[test]
fn current_body_cap_and_both_young_boundaries() {
    let (mut a, mut sc) = reading_fixture();
    for reserve_cap in [1.0, 4.0] {
        sc.reserve_cap = reserve_cap;
        for (body, expected) in [
            (2.0, 0.75),
            (4.0, 0.75),
            (5.0, 0.375),
            (6.0, 0.375),
            (8.0, 0.375),
        ] {
            a.body = body;
            a.reserve = 0.625 * reserve_cap * body;
            a.reproduction.brood = 0.0;
            reads(&a, &sc, expected);
        }
    }
    // Even if birth_body exceeds body_max, a body at its maximum has no growth hold.
    // This boundary is exercised directly; it need not be a valid founding config.
    sc.body_max = 4.0;
    for (body, expected) in [(3.0, 0.75), (4.0, 0.375), (4.5, 0.375)] {
        a.body = body;
        a.reserve = 0.625 * sc.reserve_of(body);
        reads(&a, &sc, expected);
    }
    // Adult brood still holds 1/8 of cap, independent of the configured growth hold.
    sc.body_max = 8.0;
    a.body = sc.birth_body;
    a.reproduction.brood = 0.125 * sc.reserve_of(a.body);
    a.reserve = 0.625 * sc.reserve_of(a.body);
    for floor in [0.0, 0.375, 1.0] {
        sc.growth_reserve_floor = floor;
        reads(&a, &sc, 0.5);
    }
}

#[test]
fn zero_floor_keeps_brood_only_hunger() {
    let (mut a, mut sc) = reading_fixture();
    sc.growth_reserve_floor = 0.0;
    for body in [2.0, 5.0, 8.0] {
        a.body = body;
        let cap = sc.reserve_of(body);
        for reserve_fraction in [0.0, 0.25, 0.75, 1.0, 1.5] {
            for brood_fraction in [0.0, 0.125, 0.75, 2.0] {
                a.reserve = reserve_fraction * cap;
                a.reproduction.brood = brood_fraction * cap;
                let fed_fraction = (reserve_fraction - brood_fraction).max(0.0);
                reads(&a, &sc, (1.0 - fed_fraction).clamp(0.0, 1.0));
            }
        }
    }
}

#[test]
fn zero_cap_is_finite_and_sated() {
    let (mut a, mut sc) = reading_fixture();
    for floor in [0.0, 0.375, 1.0] {
        sc.growth_reserve_floor = floor;
        for (body, reserve_cap) in [(2.0, 0.0), (0.0, 4.0)] {
            a.body = body;
            sc.reserve_cap = reserve_cap;
            for reserve in [0.0, 2.0] {
                a.reserve = reserve;
                a.reproduction.brood = 1.0;
                reads(&a, &sc, 0.0);
            }
        }
    }
}

#[test]
fn hunger_reads_leave_body_and_config_unchanged() {
    let (mut a, sc) = reading_fixture();
    a.reserve = 5.0;
    a.reproduction.brood = 1.0;
    let before = (a, postcard::to_stdvec(&sc).unwrap());
    let mut other = sc;
    other.growth_reserve_floor = 0.0;
    std::thread::scope(|scope| {
        for _ in 0..4 {
            let (a, sc, other) = (&a, &sc, &other);
            scope.spawn(move || {
                for _ in 0..16 {
                    reads(a, sc, 0.75);
                    reads(a, other, 0.5);
                    reads(a, sc, 0.75);
                }
            });
        }
    });
    assert_eq!(a, before.0, "reading hunger changed the body");
    assert_eq!(
        postcard::to_stdvec(&sc).unwrap(),
        before.1,
        "reading hunger changed config"
    );
}

fn animal(f: &Fauna, id: u64) -> &Animal {
    f.animals().iter().find(|a| a.id == id).unwrap()
}

#[test]
fn off_phase_floor_wakes_but_adult_and_other_lineage_sleep() {
    let w = world(0.0);
    let mut flora = Flora::new(FloraConfig::default());
    let mut f = Fauna::new(config());
    let young = put(&mut f, &w, Founder::Browser, 2.0, 0.5, 0.0);
    let empty = put(&mut f, &w, Founder::Browser, 2.0, 0.0, 0.0);
    let adult = put(&mut f, &w, Founder::Browser, 5.0, 0.5, 0.0);
    let other = put(&mut f, &w, Founder::Blind, 2.0, 0.5, 0.0);
    let other_floor = put(&mut f, &w, Founder::Blind, 2.0, 0.125, 0.0);
    // Start the floor body asleep, with no prior emergency: the latch must activate.
    f.body_mut(young).state = State::Asleep;
    for _ in 0..3 {
        f.step_with(&w, &mut flora, 1);
        for id in [young, empty, other_floor] {
            let a = animal(&f, id);
            assert!(
                a.emergency,
                "{id}: an empty effective reserve is an emergency"
            );
            assert_ne!(a.state, State::Asleep);
            assert!(
                a.eating,
                "{id}: a half-full stomach is below the empty-reserve appetite"
            );
        }
        for id in [adult, other] {
            assert!(!animal(&f, id).emergency, "{id}: actual surplus must sate");
            assert_eq!(animal(&f, id).state, State::Asleep);
        }
    }
}

#[test]
fn on_phase_appetite_matches_empty_reserve_and_rejects_real_surplus() {
    let w = world(12.0);
    let mut flora = Flora::new(FloraConfig::default());
    let mut c = config();
    c.founders[Founder::Blind.index()].core.growth_reserve_floor = 0.0;
    let mut f = Fauna::new(c);
    let floor = put(&mut f, &w, Founder::Browser, 2.0, 0.5, 0.0);
    let empty = put(&mut f, &w, Founder::Browser, 5.0, 0.0, 0.0);
    let adult = put(&mut f, &w, Founder::Browser, 5.0, 0.5, 0.0);
    let surplus = put(&mut f, &w, Founder::Browser, 2.0, 0.875, 0.0);
    let zero_floor = put(&mut f, &w, Founder::Blind, 2.0, 0.5, 0.0);
    f.step_with(&w, &mut flora, 1);
    // Explicit gut: s0=1/8, full-gap=13/16. At hunger 1 the half-full gut
    // starts eating; at hunger 1/2 or 5/8 its appetite threshold is below 1/2.
    for id in [floor, empty] {
        assert!(
            animal(&f, id).eating,
            "{id}: must have the empty-reserve appetite"
        );
    }
    for id in [adult, surplus, zero_floor] {
        assert_ne!(
            animal(&f, id).state,
            State::Asleep,
            "{id}: appetite control must be awake"
        );
        assert!(!animal(&f, id).eating, "{id}: real surplus lowers appetite");
    }
}

#[test]
#[cfg(feature = "parallel")]
fn mixed_young_and_adult_ticks_equal_at_one_and_four_threads() {
    let w = world(0.0);
    let mut serial = Fauna::new(config());
    for _ in 0..4 {
        for (lineage, body, reserve, brood) in [
            (Founder::Browser, 2.0, 0.5, 0.0),
            (Founder::Browser, 2.0, 0.75, 0.625),
            (Founder::Browser, 5.0, 0.5, 0.0),
            (Founder::Blind, 2.0, 0.125, 0.0),
            (Founder::Blind, 2.0, 0.5, 0.0),
            (Founder::Blind, 5.0, 0.5, 0.0),
        ] {
            put(&mut serial, &w, lineage, body, reserve, brood);
        }
    }
    let mut parallel = serial.clone();
    // Controllers have no state and are deliberately installed on both twins.
    let ids: Vec<_> = parallel.animals().iter().map(|a| a.id).collect();
    for id in ids {
        assert!(parallel.set_controller(id, Box::new(Still)));
    }
    let mut flora_serial = Flora::new(FloraConfig::default());
    let mut flora_parallel = Flora::new(FloraConfig::default());
    assert!(
        serial.save() == parallel.save(),
        "fixture: identical starting states"
    );
    for tick in 1..=4 {
        serial.step_with(&w, &mut flora_serial, 1);
        parallel.step_with(&w, &mut flora_parallel, 4);
        assert!(
            serial.save() == parallel.save(),
            "tick {tick}: fauna differs at 1 and 4 threads"
        );
        assert!(
            cubarium_voxel_flora::snapshot::encode(&flora_serial)
                == cubarium_voxel_flora::snapshot::encode(&flora_parallel),
            "tick {tick}: flora differs"
        );
        // Equality alone could pass with hunger ignored on both paths.
        assert!(animal(&serial, 0).emergency && animal(&serial, 0).eating);
        assert!(animal(&serial, 3).emergency && animal(&serial, 3).eating);
        assert_eq!(animal(&serial, 2).state, State::Asleep);
        assert!(!animal(&serial, 4).emergency);
        assert_eq!(animal(&serial, 4).state, State::Asleep);
    }
}

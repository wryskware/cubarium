use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command, Config, DT, Material, WaterBackend, World};
use cubarium_voxel_colony::{self as colony, Blocked, Phase, Status};
use cubarium_voxel_fauna::{
    Actions, BodySpec, Fauna, FaunaConfig, Food, Founder, Placed, Scripted,
};
use cubarium_voxel_flora::{Flora, FloraConfig, Site, snapshot};
use cubarium_voxel_sim::{Sim, SimConfig, edit::At, saved, staged::Residuals};

const V: f64 = 0.25;
const SITE: Site = Site { x: 8, y: 2, z: 5 };

fn settings(threads: usize) -> SimConfig {
    SimConfig {
        threads,
        overlap: false,
        water_every: 1,
    }
}

fn scene() -> (Sim, u64, u64, u64) {
    let mut world = World::empty(Config {
        width: 18,
        height: 8,
        depth: 10,
        voxel_m: V,
        seed: 19,
        water_backend: WaterBackend::Cpu,
        day: DayClock {
            mode: DayMode::Off,
            ..DayClock::default()
        },
        ..Config::default()
    });
    for x in 0..18 {
        for z in 0..10 {
            for y in 1..=SITE.y {
                world.apply(Command::SetMaterial {
                    x,
                    y,
                    z,
                    material: Material::Soil,
                });
            }
        }
    }
    let mut cfg = FaunaConfig::default();
    cfg.remains.decay_every_s = DT;
    cfg.remains.spent_fraction = 1.0 / 16.0;
    for phys in &mut cfg.founders {
        phys.core.maintenance_per_s = 0.0;
        phys.core.lifespan_median_s = 0.0;
    }
    cfg.founders[Founder::Browser.index()].core.n_tissue = 0.25;
    cfg.founders[Founder::Browser.index()].core.energy_density = 8.0;
    cfg.founders[Founder::Blind.index()].bite_spill_fraction = 0.0;
    let mut fauna = Fauna::new(cfg);
    fauna.set_births_enabled(false);
    let old = fauna
        .lay_remains(SITE, Founder::Browser, 8.0, 0.5, V)
        .unwrap();
    let flora = Flora::new(FloraConfig {
        carrion_decomposition: 0.0,
        initial_mineral: 0.0,
        ..FloraConfig::default()
    });
    let mut sim = Sim::new(world, flora, fauna, settings(1), None);
    let colonist = sim.spawn_colonist(at(SITE), 0.0).unwrap();
    let body = sim.fauna().view().animal(colonist).unwrap().body;
    let s = &mut sim.fauna_mut().config_mut().settlement;
    s.gather.carry_body_fraction = 0.25 / body;
    s.wood_meat.meat_s_per_org = 1.5 * DT / 0.25;
    colony::place_store(sim.fauna_mut(), [7.5 * V, 3.0 * V, 5.5 * V], V, 100.0).unwrap();
    let order = colony::jobs::butcher::designate(sim.fauna_mut(), old).unwrap();
    (sim, colonist, old, order)
}

fn at(site: Site) -> At {
    At::Face {
        x: site.x,
        y: site.y,
        z: site.z,
    }
}

fn place(sim: &mut Sim, founder: Founder, site: Site, fullness: f64) -> u64 {
    match sim
        .edit(|edit| {
            edit.place_animal(
                founder,
                at(site),
                BodySpec {
                    fullness: Some(fullness),
                    ..BodySpec::default()
                },
            )
        })
        .unwrap()
    {
        Placed::Body { id, .. } => id,
        other => panic!("expected a free body, got {other:?}"),
    }
}

fn checkpoint_during_work(sim: &mut Sim, colonist: u64) {
    for _ in 0..12 {
        sim.step();
        let (_, job, _, _) = colony::colonist(sim.fauna(), colonist).unwrap();
        if job.phase == Phase::Work && job.progress > 0.0 {
            assert_eq!(job.progress, DT);
            return;
        }
    }
    panic!("the cutter never reached a partly finished cut");
}

fn bytes(sim: &Sim) -> [Vec<u8>; 3] {
    [
        sim.world().save(),
        snapshot::encode(sim.flora()),
        sim.fauna().save(),
    ]
}

fn restore(bytes: &[Vec<u8>; 3], threads: usize) -> Sim {
    let world = World::load(&bytes[0]).unwrap();
    let flora = snapshot::decode_in_world(&bytes[1], &world).unwrap();
    let fauna = saved::decode_fauna_in_world(&bytes[2], &world).unwrap();
    Sim::new(world, flora, fauna, settings(threads), None)
}

fn close(sim: &Sim) {
    let r = Residuals::of(sim.world(), sim.flora(), sim.fauna());
    assert!(r.out_of(1e-11).is_none(), "{:?}", r.out_of(1e-11));
    assert_eq!(
        sim.fauna().view().ledger.butchered_out,
        colony::ledger(sim.fauna()).from_fauna
    );
}

#[test]
fn the_same_tick_cuts_and_bites_and_overlapping_deaths_survive_a_checkpoint() {
    let (mut uninterrupted, colonist, old, _) = scene();
    checkpoint_during_work(&mut uninterrupted, colonist);
    let checkpoint = bytes(&uninterrupted);
    let mut two = restore(&checkpoint, 2);
    let mut many = restore(&checkpoint, 4);
    for sim in [&mut uninterrupted, &mut two, &mut many] {
        let mut dead = vec![old];
        for x in [SITE.x, SITE.x + 1] {
            let id = place(sim, Founder::Browser, Site { x, ..SITE }, 0.5);
            let mut a = sim.fauna_mut().body_mut(id);
            a.lifespan_ticks = a.age_ticks + 1;
            dead.push(id);
        }
        for _ in 0..2 {
            let id = place(sim, Founder::Blind, SITE, 0.0);
            assert!(sim.fauna_mut().set_controller(
                id,
                Box::new(Scripted::new(vec![Actions {
                    feed: 1.0,
                    ..Actions::REST
                },]))
            ));
            let mut a = sim.fauna_mut().body_mut(id);
            a.eating = true;
            a.age_ticks = Founder::Blind.manifest().cadence_ticks() - 1;
        }
        let before = sim.fauna().view().ledger.bites_by_food[Food::Carrion.index()];
        sim.step();
        let view = sim.fauna().view();
        let cut = colony::ledger(sim.fauna()).from_fauna;
        let left = view.remains.iter().find(|r| r.id == old).unwrap().held;
        assert_eq!(view.remains.iter().map(|r| r.id).collect::<Vec<_>>(), dead);
        assert_eq!(
            view.ledger.bites_by_food[Food::Carrion.index()] - before,
            2,
            "both mouths bit on the cut tick"
        );
        assert!((cut.organic - 0.25).abs() < 1e-13, "cut organic {}", cut.organic);
        let bitten = view.ledger.eaten_remains_organic;
        assert!(bitten > 0.0);
        assert!((left.organic + cut.organic + bitten - 8.0).abs() < 1e-13);
        assert!((left.mineral + cut.mineral + bitten / 4.0 - 2.0).abs() < 1e-13);
        assert!((left.energy + cut.energy + bitten * 8.0 - 64.0).abs() < 1e-12);
        close(sim);
    }
    let expected = bytes(&uninterrupted);
    assert!(
        bytes(&two) == expected,
        "the two-worker checkpoint arm saved different bytes"
    );
    assert!(
        bytes(&many) == expected,
        "the four-worker checkpoint arm saved different bytes"
    );
}

#[test]
fn a_saved_butcher_designation_cannot_take_from_a_replacement_on_the_same_face() {
    let (mut sim, colonist, old, order) = scene();
    checkpoint_during_work(&mut sim, colonist);
    // Leave the job alone while its target rots out. The fauna attends to rot,
    // while the colony reads its stale designation on the following coupled tick.
    sim.with_layers_mut(|world, flora, fauna| {
        let mut config = flora.config().clone();
        config.carrion_decomposition = 1.0 / DT;
        flora.replace_config(config.clone()).unwrap();
        fauna.step(world, flora);
        config.carrion_decomposition = 0.0;
        flora.replace_config(config).unwrap();
    });
    assert!(
        sim.fauna()
            .view()
            .remains
            .iter()
            .find(|r| r.id == old)
            .is_none()
    );
    let mut sim = restore(&bytes(&sim), 1);
    let replacement = sim
        .fauna_mut()
        .lay_remains(SITE, Founder::Browser, 1.0, 0.25, V)
        .unwrap();
    assert!(replacement > old);
    let start = sim
        .fauna()
        .view()
        .remains
        .iter()
        .find(|r| r.id == replacement)
        .unwrap()
        .held;
    sim.step();
    assert_eq!(
        sim.fauna()
            .view()
            .remains
            .iter()
            .find(|r| r.id == replacement)
            .unwrap()
            .held,
        start
    );
    let state = colony::state(sim.fauna());
    let designation = state.designations.get(order).unwrap();
    assert_eq!(
        (designation.status, designation.blocked),
        (Status::Done, Some(Blocked::TargetGone))
    );
    assert_eq!(colony::ledger(sim.fauna()).from_fauna.organic, 0.0);
    close(&sim);
}

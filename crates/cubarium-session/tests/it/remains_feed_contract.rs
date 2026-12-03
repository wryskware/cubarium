use cubarium_session::feed::Frame;
use cubarium_voxel::{Command, Config, DT, Material, World};
use cubarium_voxel_fauna::{Fauna, FaunaConfig, Founder, ecs::colony_lane};
use cubarium_voxel_flora::{Deposit, DepositKind, Flora, FloraConfig, Site};

#[test]
fn feed_distinguishes_tissue_eaten_from_tissue_rotted_on_overlapping_records() {
    let size = 0.25;
    let interval = 4.0 * DT;
    let mut world = World::empty(Config {
        width: 12,
        height: 8,
        depth: 8,
        voxel_m: size,
        seed: 7,
        ..Config::default()
    });
    let site = Site { x: 4, y: 2, z: 4 };
    for y in 1..=site.y {
        world.apply(Command::SetMaterial {
            x: i64::from(site.x),
            y,
            z: site.z,
            material: Material::Soil,
        });
    }
    let mut flora = Flora::new(FloraConfig {
        initial_mineral: 0.0,
        carrion_decomposition: 0.25 / interval,
        ..FloraConfig::default()
    });
    flora.deposit(
        site,
        Deposit {
            kind: DepositKind::Carrion,
            organic: 1.0,
            mineral: 0.0,
            energy: 0.0,
        },
    );
    let mut cfg = FaunaConfig::default();
    cfg.remains.spent_fraction = 0.25;
    cfg.remains.decay_every_s = interval;
    let mut fauna = Fauna::new(cfg);
    let a = fauna
        .lay_remains(site, Founder::Browser, 8.0, 0.25, size)
        .unwrap();

    let tick = |fauna: &mut Fauna, flora: &mut Flora, n| {
        for _ in 0..n {
            fauna.step(&world, flora);
        }
    };
    tick(&mut fauna, &mut flora, 4);
    let b = fauna
        .lay_remains(site, Founder::Blind, 4.0, 0.75, size)
        .unwrap();
    let frames = |fauna: &Fauna, flora: &Flora| Frame::of(&world, flora, fauna).carcasses;
    let before = frames(&fauna, &flora);
    assert_eq!(before.ids, [a as i64, b as i64]);
    assert_eq!(
        before.species,
        [
            Founder::Browser.index() as i32,
            Founder::Blind.index() as i32
        ]
    );
    assert_eq!(before.pos, [1.125, 0.75, 1.125, 1.125, 0.75, 1.125]);
    assert_eq!(before.heading, [0.25, 0.75]);
    assert_eq!(before.organic, [8.0, 4.0]);
    assert_eq!(before.dead_s, [interval as f32, 0.0]);
    assert_eq!(before.remaining, [0.75, 1.0]);
    assert_eq!(before.decay, [1.0 / 3.0, 0.0]);

    let cut = colony_lane(fauna.ecs_mut(), |lane| lane.take_remains(a, 2.0));
    assert_eq!(cut.organic, 2.0);
    let bitten = frames(&fauna, &flora);
    assert_eq!(bitten.remaining, [0.5, 1.0]);
    assert_eq!(
        bitten.decay, before.decay,
        "the cut changes only remaining mass"
    );
    tick(&mut fauna, &mut flora, 4);
    let after = frames(&fauna, &flora);
    assert_eq!(after.ids, before.ids);
    assert_eq!(after.dead_s, [(2.0 * interval) as f32, interval as f32]);
    assert_eq!(after.remaining, [0.375, 0.75]);
    // Two steps keep (3/4)^2 and one step keeps 3/4 of the tissue.
    assert_eq!(after.decay, [7.0 / 12.0, 1.0 / 3.0]);
    for (old, new) in before.decay.into_iter().zip(after.decay) {
        assert!((old..=1.0).contains(&new));
    }
    tick(&mut fauna, &mut flora, 8);
    assert_eq!(frames(&fauna, &flora).ids, [b as i64]);
}

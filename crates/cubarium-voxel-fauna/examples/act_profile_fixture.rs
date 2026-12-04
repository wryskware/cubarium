//! Small on/off fixture; compare the two builds' saved layers, never a pinned hash.
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config, Material, World};
use cubarium_voxel_fauna::{
    Actions, Command, Fauna, FaunaConfig, Founder, Scripted, StartingStores,
};
use cubarium_voxel_flora::{Flora, FloraConfig};
use std::path::PathBuf;

fn main() -> anyhow::Result<()> {
    // FAUNA-TRIM: the act stages it reports are fine clocks, which are opt-in.
    #[cfg(feature = "profile")]
    cubarium_voxel::profile::set_fine(true);
    let out = PathBuf::from(std::env::args().nth(1).expect("output directory"));
    std::fs::create_dir_all(&out)?;
    let mut world = World::empty(Config {
        width: 64,
        height: 24,
        depth: 32,
        voxel_m: 0.25,
        day: DayClock {
            mode: DayMode::Off,
            ..DayClock::default()
        },
        ..Config::default()
    });
    for x in 0..64 {
        for z in 0..32 {
            for y in 1..=2 {
                world.apply(WorldCommand::SetMaterial {
                    x,
                    y,
                    z,
                    material: Material::Soil,
                });
            }
        }
    }
    let mut flora = Flora::new(FloraConfig::default());
    let mut fauna = Fauna::new(FaunaConfig::default());
    for (x, f) in [
        (8, Founder::Blind),
        (24, Founder::Browser),
        (40, Founder::Bellwing),
        (56, Founder::Seedporter),
    ] {
        assert!(fauna.apply(
            &world,
            Command::IntroduceFounder {
                x,
                z: 16,
                founder: f,
                stores: StartingStores::FULL,
                heading_rad: 0.0
            }
        ));
        let id = fauna.animals().last().expect("introduced").id;
        assert!(
            fauna.set_controller(
                id,
                Box::new(
                    Scripted::new(vec![
                        Actions {
                            forward: 0.4,
                            turn: 0.2,
                            feed: 1.0
                        },
                        Actions::REST,
                    ])
                    .lifting(0.25)
                )
            )
        );
    }
    #[cfg(feature = "profile")]
    let mut timings = cubarium_voxel_fauna::act_profile::Window::default();
    // Exercise actual controller sampling, parallel motion, glider and feeding tails.
    // The world remains fixed, as in the fauna's other small motion fixtures.
    for _ in 0..64 {
        fauna.step_with(&world, &mut flora, 2);
    }
    #[cfg(feature = "profile")]
    timings.report(0, 64);
    std::fs::write(out.join("world.bin"), world.save())?;
    std::fs::write(
        out.join("flora.bin"),
        cubarium_voxel_flora::snapshot::encode(&flora),
    )?;
    std::fs::write(out.join("fauna.bin"), fauna.save())?;
    Ok(())
}

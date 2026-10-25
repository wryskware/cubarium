//! The disk envelope changes no layer state and earlier raw saves still read.
use cubarium_voxel::{Config, World, savefile};
use cubarium_voxel_fauna::{Fauna, FaunaConfig};
use cubarium_voxel_flora::{Flora, FloraConfig, snapshot};
use cubarium_voxel_sim::saved;

#[test]
fn raw_and_compressed_saves_load_the_same_three_layers() {
    let world = World::empty(Config {
        width: 8,
        height: 8,
        depth: 4,
        ..Config::default()
    });
    let flora = Flora::new(FloraConfig::default().rescaled_to(world.config().voxel_m));
    let fauna = Fauna::new(FaunaConfig::default());
    let raw = [world.save(), snapshot::encode(&flora), fauna.save()];
    let compressed = raw.each_ref().map(|b| savefile::compress(b));
    for bytes in [&raw, &compressed] {
        let (w, f, a) = saved::decode(&bytes[0], &bytes[1], &bytes[2], &[]).unwrap();
        assert_eq!(w.save(), raw[0]);
        assert_eq!(snapshot::encode(&f), raw[1]);
        assert_eq!(a.save(), raw[2]);
        assert_eq!(
            cubarium_voxel::snapshot::schema_tag(&bytes[0]),
            Some(cubarium_voxel::snapshot::SCHEMA)
        );
    }
    for layer in 0..3 {
        let mut damaged = compressed.clone();
        damaged[layer].pop();
        assert!(saved::decode(&damaged[0], &damaged[1], &damaged[2], &[]).is_err());
    }
}

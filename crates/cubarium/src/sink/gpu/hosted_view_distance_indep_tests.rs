//! VIEW-DISTANCE-TESTS (independent pass, 2026-12-07), through the hosted renderer the app
//! runs. Requirement (Wrysk, 2026-12-07): the view distance is fixed in metres, "96m as the
//! true invariant if voxel size were to change". So the free camera's draw distance in voxels
//! is `light.horizon_distance_m` over the voxel size of the world it draws, whatever voxel
//! size the presentation config's own `[world]` table says (the app opens worlds of their own
//! shape: `Shared::open` sets `cfg.sim.world` to the world shown). Explicit values only.
#![forbid(unsafe_code)]

use super::*;
use cubarium_voxel::config::Topology;

/// **The free camera's haze is full at the configured metres on the drawn world's voxels.**
/// A presentation config with `horizon = "haze"`, 8 m draw distance and a 2 m band, and no
/// `[world]` table (so its own voxel size is the default); a 32 x 8 x 32 torus of 0.5 m
/// voxels shown. The look the free camera draws with must end at 8 / 0.5 = 16 voxels, the band
/// starting at 12; set live to 6 m through the dev panel's path, 12 voxels.
///
/// Catches: the draw distance turned into voxels with the presentation config's voxel size,
/// or a fixed one, instead of the drawn world's (on a world of another voxel size the view
/// would be another number of metres); a live change scaled the same wrong way.
#[test]
fn view_distance_indep_the_free_cameras_distance_is_metres_on_the_drawn_worlds_voxels() {
    let _queues = preview_queues();
    if crate::sink::gpu::open_device().is_err() {
        eprintln!("skipped: no GPU device");
        return;
    }
    let c = Config { width: 32, height: 8, depth: 32, topology: Topology::Torus, voxel_m: 0.5, ..Config::default() };
    let config_voxel_m = crate::voxel::VoxelConfig::default().sim.world.voxel_m;
    assert_ne!(c.voxel_m, config_voxel_m, "fixture: the world's voxels differ from the config's own");
    let host = host_configured("view-distance-voxels", "horizon = 'haze'\nhorizon_distance_m = 8.0\nhorizon_band_m = 2.0\n");
    let mut world = World::empty(c.clone());
    for z in 0..c.depth {
        for x in 0..c.width {
            set(&mut world, x, 0, z, Material::Bedrock);
            set(&mut world, x, 1, z, Material::Soil);
        }
    }
    let (flora, fauna) = bare();
    let prepared = Arc::new(Prepared { world, flora, fauna, label: String::new(), exec: cubarium_session::SimParams::default() });
    host.show_still(move || Some(prepared), 0, false);
    until(&host, Duration::from_secs(60), "the first frame", || host.take_frame().map(|_| ()));
    host.set_free(true);
    until(&host, Duration::from_secs(60), "a free frame", || host.take_frame().filter(|f| f.free).map(|_| ()));
    let look = host.free_look().expect("the free camera is on");
    assert_eq!(
        look.horizon.haze_depths((0.0, 0.0)),
        (12.0, 16.0),
        "8 m (2 m band) on 0.5 m voxels: the haze must start at 12 and be full at 16 voxels; got {:?} \
         (on the config's own {config_voxel_m} m voxels it would be {} voxels)",
        look.horizon.haze_depths((0.0, 0.0)),
        8.0 / config_voxel_m
    );
    host.set_option("light.horizon_distance_m", toml::Value::Float(6.0)).expect("a draw distance of 6 m");
    let look = host.free_look().expect("the free camera is on");
    assert_eq!(look.horizon.distance_vox, 12.0, "6 m on 0.5 m voxels is 12 voxels; got {}", look.horizon.distance_vox);
    assert!(host.error().is_none(), "the renderer failed: {:?}", host.error());
}

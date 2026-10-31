use crate::{Config, Landform, Material, Water, World};
#[test]
fn perched_secondary_bowl_is_not_filled_to_the_principal_head_or_drained() {
    let c = Config {
        width: 16,
        depth: 4,
        height: 12,
        voxel_m: 0.25,
        ..Config::default()
    };
    let mut world = World::empty(c.clone());
    let material = std::sync::Arc::make_mut(&mut world.material);
    for z in 0..c.depth {
        for x in 0..c.width {
            let top = if (2..5).contains(&x) {
                2
            } else if (9..12).contains(&x) {
                4
            } else {
                9
            };
            for y in 1..=top {
                material[c.index(x as i64, y, z)] = Material::Bedrock;
            }
        }
    }
    // The fixture installs only the configuration discriminator, after empty-world
    // validation; the graph is not invoked and these hand-built heights are the test.
    world.config.landform = Landform::Planned(super::Settings::default());
    world.lake_drain = (2..5)
        .flat_map(|x| (0..4).map(move |z| (x, 3, z)))
        .collect();
    world.lake_datum_y = Some(8);
    let water = Water {
        inventory_m: 10.0,
        aquifer_head_m: 0.0,
        atmosphere_fraction: 0.0,
        closed_cycle: true,
        ..Water::DEFAULT
    };
    let hydrated = crate::hydrate::hydrate(&mut world, &water);
    assert!(hydrated.lake_m3 > 0.0);
    for x in 9..12 {
        for z in 0..4 {
            for y in 5..10 {
                assert_eq!(world.free[c.index(x, y, z)], 0.0);
            }
        }
    }
    assert!(
        world
            .lake_drain
            .iter()
            .all(|&(x, _, _)| (2..5).contains(&x))
    );
    // A finite deposit in the perched bowl has no principal drain connection.
    let i = c.index(10, 5, 1);
    world.free.set(i, 0.5);
    world.ledger.user_in += 0.5 * c.voxel_volume();
    world.rebuild_active_sets();
    world.settle(2);
    assert!(world.view().total_residual().abs() < 1e-9);
}

use cubarium_voxel_flora::{FloraConfig, Ground, Site};

fn ground([litter, dead_wood, carrion]: [f64; 3]) -> Ground {
    let mut g = Ground::new(Site { x: 0, y: 1, z: 0 }, 0.0);
    (g.litter, g.dead_wood, g.carrion) = (litter, dead_wood, carrion);
    g
}

#[test]
fn springturf_litter_matches_the_measured_mass_and_bulk_density() {
    let v = 0.125;
    let c = FloraConfig {
        litter_kg_per_unit: 0.0021,
        litter_bulk_density_kg_m3: 29.6,
        ..FloraConfig::for_voxel_size(v)
    };
    // 2.625 g over 156.25 cm² at 29.6 kg/m³ yields 5.6757 mm.
    let sample = ground([1.25, 0.0, 0.0]);
    assert!((c.pile_height_m(&sample, v) - 0.005_675_7).abs() < 0.000_000_1);
    assert_eq!(c.pile_cells(&sample, v), 0);
    // The first voxel needs about 27.53 units.
    for (units, cells) in [(27.5, 0), (27.6, 1)] {
        assert_eq!(c.pile_cells(&ground([units, 0.0, 0.0]), v), cells);
    }
}

fn binary_config() -> FloraConfig {
    // On a 1/8 m cube each unit contributes 1/2, 1/4 or 1/8 of its volume.
    FloraConfig {
        litter_kg_per_unit: 1.0 / 512.0,
        litter_bulk_density_kg_m3: 2.0,
        dead_wood_kg_per_unit: 1.0 / 256.0,
        dead_wood_bulk_density_kg_m3: 8.0,
        carrion_kg_per_unit: 1.0 / 128.0,
        carrion_bulk_density_kg_m3: 32.0,
        ..FloraConfig::for_voxel_size(0.125)
    }
}

#[test]
fn mixed_stock_volumes_add_before_flooring_and_are_monotone() {
    let c = binary_config();
    let v = 0.125;
    for base in [[-0.0; 3], [1.0, 2.0, 0.0], [0.5, 2.0, 3.0], [0.25, 3.0, 1.0]] {
        for kind in 0..3 {
            let mut previous = 0;
            for add in [0.0, 0.25, 1.0, 8.0] {
                let mut stock = base;
                stock[kind] += add;
                let voxels: f64 = stock[0] / 2.0 + stock[1] / 4.0 + stock[2] / 8.0;
                let g = ground(stock);
                assert_eq!(c.pile_height_m(&g, v), voxels * v);
                let cells = c.pile_cells(&g, v);
                assert_eq!(cells, voxels.floor() as u32);
                assert!(cells >= previous);
                previous = cells;
            }
        }
    }
    assert_eq!(c.pile_cells(&ground([-0.0; 3]), v), 0);
    assert_eq!(c.pile_cells(&ground([0.0; 3]), v), 0);
    assert_eq!(c.pile_cells(&ground([f64::MAX; 3]), v), u32::MAX);
}

#[test]
fn a_representable_pile_short_of_one_voxel_blocks_nothing() {
    let c = binary_config();
    let v = 0.125;
    let short = ground([2.0 - 2.0f64.powi(-31), 0.0, 0.0]);
    // Every operation is exact on these inputs, including the division by the voxel size.
    assert_eq!(c.pile_height_m(&short, v), v * (1.0 - 2.0f64.powi(-32)));
    assert_eq!(c.pile_cells(&short, v), 0);
    assert_eq!(c.pile_cells(&ground([2.0, 0.0, 0.0]), v), 1);
}

#[test]
fn a_running_flora_layer_rejects_zero_and_nan_bulk_density() {
    for invalid in [0.0, f64::NAN] {
        let mut c = binary_config();
        c.litter_bulk_density_kg_m3 = invalid;
        assert!(cubarium_voxel_flora::Flora::try_new(c).is_err());
    }
}

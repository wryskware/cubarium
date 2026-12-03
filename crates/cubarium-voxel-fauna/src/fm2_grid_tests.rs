//! Compare every byte and every exposed pool top with a new grid, without bodies.
use super::*;
use crate::{Fauna, FaunaConfig};
use cubarium_voxel::{Topology, World};
use cubarium_voxel_flora::{Deposit, DepositKind, Flora};

fn check(grid: &mut LiveGrid, old: &mut LiveGrid, w: &World, f: &Flora) {
    let mut config = FaunaConfig::default();
    config.maps.plant_clock = true;
    let fauna = Fauna::new(config.clone());
    let (view, fv) = (w.view(), f.view());
    grid.refresh(&view, &fv, &fauna.view(), 1, (false, false));
    config.maps.plant_clock = false;
    let legacy = Fauna::new(config);
    old.refresh(&view, &fv, &legacy.view(), 1, (false, false));
    let mut whole = LiveGrid::default();
    whole.refresh(&view, &fv, &legacy.view(), 1, (false, false));
    assert_eq!(
        grid.cells, whole.cells,
        "clocked bytes differ from fresh recomputation"
    );
    assert_eq!(
        old.cells, whole.cells,
        "off bytes differ from fresh recomputation"
    );
    assert!(super::same_pools(grid, &whole), "the pool runs also stay current");
    for cell in 0..view.config.cells() {
        let expected = whole
            .view(&view, Flavour::Flat)
            .pool_top(cell)
            .map(f64::to_bits);
        assert_eq!(
            grid.view(&view, Flavour::Flat)
                .pool_top(cell)
                .map(f64::to_bits),
            expected,
            "clocked pool top at {cell}"
        );
        assert_eq!(
            old.view(&view, Flavour::Flat)
                .pool_top(cell)
                .map(f64::to_bits),
            expected,
            "off pool top at {cell}"
        );
    }
}

#[test]
fn fm2_grid_two_reads_new_pool_and_carcass_move_match_whole_bytes() {
    for topology in [Topology::Ring, Topology::Torus] {
        let (mut w, mut f) = crate::light::fm2_tests::fixture(topology);
        let (mut grid, mut old) = (LiveGrid::default(), LiveGrid::default());
        let a = f.view().stands[0].site;
        let b = Site { x: 9, y: 2, z: 4 };
        // SIGHT-PUSH: masses in the units that stood one metre over a square metre under the
        // old test density of 1 (a mass `m` then stood `m / V²` tall): the same piles now.
        let fc = f.config().clone();
        let unit = fc.carrion_bulk_density_kg_m3 / fc.carrion_kg_per_unit;
        let put = |f: &mut Flora, site, mass: f64| {
            let mass = mass * unit;
            assert!(f.deposit(
                site,
                Deposit {
                    kind: DepositKind::Carrion,
                    organic: mass,
                    mineral: 0.0,
                    energy: mass
                }
            ))
        };
        // Reserve capacity up front so a new ground entry can keep its address;
        // otherwise the pointer fallback could hide a missed insertion listing.
        f.expose(&[Site { x: 36, y: 2, z: 18 }]);
        put(&mut f, a, 0.02);
        check(&mut grid, &mut old, &w, &f);
        let tick = f.tick();
        assert!(f.take_carrion(a, 0.004 * unit).is_some());
        check(&mut grid, &mut old, &w, &f);
        assert!(f.take_foliage(a, f64::MAX).is_some());
        check(&mut grid, &mut old, &w, &f);
        assert_eq!(f.tick(), tick, "both reads lie within one tick");
        let address = f.view().ground.as_ptr();
        put(&mut f, b, 0.04); // new ground entry with a visible pool
        assert_eq!(
            f.view().ground.as_ptr(),
            address,
            "fixture: insertion preserves the address"
        );
        check(&mut grid, &mut old, &w, &f);
        assert!(f.take_carrion(a, f64::MAX).is_some());
        check(&mut grid, &mut old, &w, &f);
        assert!(f.lay_carcass(
            b,
            cubarium_voxel_flora::Carcass {
                lineage: 1,
                heading_rad: 0.0,
                organic: 0.04 * unit
            }
        ));
        assert!(f.move_carcass(b, a));
        check(&mut grid, &mut old, &w, &f);
        f.step(&mut w);
        check(&mut grid, &mut old, &w, &f);
        assert!(f.take_carrion(a, 0.001 * unit).is_some());
        check(&mut grid, &mut old, &w, &f);
        w.apply(cubarium_voxel::Command::SetMaterial {
            x: a.x as i64,
            y: a.y,
            z: a.z,
            material: cubarium_voxel::Material::Air,
        });
        check(&mut grid, &mut old, &w, &f);
        f.step(&mut w); // the terrain edit prunes its unsupported stand
        check(&mut grid, &mut old, &w, &f);
        assert!(grid.touched > 0, "fixture reaches the incremental path");
        assert_eq!(old.touched, 0, "plant_clock off never reads the feed");
    }
}

#[test]
fn fm2_grid_hand_built_stands_force_a_full_read() {
    let (w, f) = crate::light::fm2_tests::fixture(Topology::Torus);
    let fauna = Fauna::new(FaunaConfig::default());
    let mut grid = LiveGrid::default();
    grid.refresh(&w.view(), &f.view(), &fauna.view(), 1, (false, false));
    let mut stands = f.view().stands.to_vec();
    stands[0].foliage = 0.0;
    stands[0].layer_stock.fill(0.0);
    let fv = FloraView {
        stands: &stands,
        ..f.view()
    };
    grid.refresh(&w.view(), &fv, &fauna.view(), 1, (false, false));
    let mut whole = LiveGrid::default();
    whole.refresh(&w.view(), &fv, &fauna.view(), 1, (false, false));
    assert_eq!(
        grid.cells, whole.cells,
        "a borrowed cache cannot certify another stand list"
    );
}

//! WATER-SPLIT (map editor plan §2): dry terrain holds no water, charging and hydrating it
//! is what a generated world is, and a world that already holds water is not hydrated again.
use cubarium_voxel::{Config, Landform, Recipe, World};

/// A short staged ring: generation in well under a second.
fn ring(seed: u64) -> Config {
    Config {
        width: 32,
        height: 24,
        depth: 4,
        voxel_m: 0.25,
        seed,
        landform: Landform::Staged(Recipe::DEFAULT),
        ..Config::default()
    }
}

#[test]
fn dry_terrain_holds_no_water_in_any_store() {
    let dry = World::dry(ring(3)).expect("a valid ring");
    let v = dry.view();
    assert_eq!(v.total_water_m3(), 0.0);
    assert_eq!((v.aquifer_m3, v.atmosphere_m3), (0.0, 0.0));
}

#[test]
fn a_generated_world_is_dry_terrain_charged_and_hydrated() {
    for seed in [3, 6] {
        let generated = World::new(ring(seed));
        let mut staged = World::dry(ring(seed)).expect("a valid ring");
        assert_eq!(staged.terrain_hash(), generated.terrain_hash());
        staged.charge_and_hydrate().expect("dry terrain charges");
        let (a, b) = (generated.view(), staged.view());
        assert!(a.total_water_m3() > 0.0, "the recipe has an inventory");
        let tol = 1e-9 * a.total_water_m3();
        assert!((a.total_water_m3() - b.total_water_m3()).abs() <= tol);
        assert!((a.stored_m3() - b.stored_m3()).abs() <= tol);
        assert!((a.aquifer_m3 - b.aquifer_m3).abs() <= tol);
        assert!((a.atmosphere_m3 - b.atmosphere_m3).abs() <= tol);
        assert!(
            (generated.pooled_m3() - staged.pooled_m3()).abs() <= tol,
            "free water"
        );
        assert!(
            (generated.pore_m3() - staged.pore_m3()).abs() <= tol,
            "pore water"
        );
        assert_eq!(
            generated.wet_cells(),
            staged.wet_cells(),
            "the same cells stand wet"
        );
        assert!((a.ledger.initial_stored - b.ledger.initial_stored).abs() <= tol);
        assert_eq!(
            a.ledger.user_in, b.ledger.user_in,
            "hydrate's booking is dropped in both"
        );
        assert_eq!(generated.config(), staged.config());
    }
}

#[test]
fn charging_refuses_a_world_that_holds_water() {
    let mut wet = World::new(ring(3));
    let before = wet.view().total_water_m3();
    let err = wet
        .charge_and_hydrate()
        .expect_err("hydrate is not idempotent");
    assert!(err.to_string().contains("dry terrain"), "{err}");
    assert_eq!(wet.view().total_water_m3(), before, "nothing was added");
}

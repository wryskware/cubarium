//! The dead pools a glowcap feeds on — logs, carrion and litter: deposits, their decay and
//! their booking at the world's edge — and the glowcap row's crown shape. The stand's own
//! income, gates and spores went with the glowcap stands (MYC-CLEAN); the glowcap is its
//! mycelium networks (`mycelium.rs`). Short function tests; no population claim.
//!
//! Conventions are `round5a.rs`'s, so a fixture here reads the same way: `voxel_m` is 1 m,
//! so a soil voxel holds `cubarium_voxel::Materials::DEFAULT.pore_capacity(Material::Soil)` = 0.35 m³ of pore water; soil is
//! wetted by adding free water to an air cell and turning the cell to soil; and the world
//! is **never stepped**, so the only thing that moves water is the plant layer's own
//! bounded withdrawal and a fixture's pore fraction is the condition it says it is.
//!
//! A **log** is a `DepositKind::DeadWood` deposit carrying the mineral and the energy a
//! dead trunk holds — `n_tissue · organic` and `e_v · organic` — because a log laid without
//! its energy is a log with nothing in it to eat (`DepositKind::DeadWood`'s own doc), and a
//! fixture that wants to say something about income must not accidentally say that.

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::{
    Command, DT, Deposit, DepositKind, Flora, FloraConfig, Site, Species,
};

// ------------------------------------------------------------------- fixtures

/// `round5a.rs`'s `fill`: turn one air voxel into `material` holding exactly `pore` of that
/// material's own pore capacity, by adding the water first and converting after.
fn fill(w: &mut World, x: i64, y: u32, z: u32, material: Material, pore: f64) {
    let want = pore
        * cubarium_voxel::Materials::DEFAULT.pore_capacity(material)
        * w.config().voxel_volume();
    if want > 0.0 {
        let got = w.apply(WorldCommand::AddWater {
            x,
            y,
            z,
            volume_m3: want,
        });
        assert!((got - want).abs() < 1e-12, "the void took {got} of {want}");
    }
    w.apply(WorldCommand::SetMaterial { x, y, z, material });
}

fn empty_world(width: u32, depth: u32) -> World {
    World::empty(VoxelConfig {
        width,
        height: 10,
        depth,
        voxel_m: 1.0,
        seed: 5,
        ..VoxelConfig::default()
    })
}

/// `round5a.rs`'s strip: only the columns of `keep` are solid at all — bedrock at `y = 0`,
/// soil at `y = 1..=2` holding `pore` of soil's capacity — so every kept column's support
/// face is `y = 2` in open sky and every other column has none.
fn pillars(width: u32, keep: &[i64], pore: f64) -> World {
    let mut w = empty_world(width, 1);
    for x in 0..width as i64 {
        if keep.contains(&x) {
            for y in 1..=2 {
                fill(&mut w, x, y, 0, Material::Soil, pore);
            }
        } else {
            w.apply(WorldCommand::SetMaterial {
                x,
                y: 0,
                z: 0,
                material: Material::Air,
            });
            assert!(
                cubarium_voxel_flora::highest_support(&w.view(), x, 0).is_none(),
                "({x},0) must be void"
            );
        }
    }
    w
}

/// The support face of a kept column of [`pillars`].
fn at(x: u32) -> Site {
    Site { x, y: 2, z: 0 }
}

fn run(flora: &mut Flora, world: &mut World, ticks: u32) {
    for _ in 0..ticks {
        flora.step(world);
    }
}

/// The three residuals, as `life_cycle.rs`, `small_plant_births.rs` and `round5a.rs` compute them. A
/// saprotroph's uptake is an internal transfer and adds no term to any of the three, which
/// is the whole reason these still close with a fungus digesting.
fn assert_residuals(flora: &Flora, when: &str) {
    let v = flora.view();
    let (o, n, e) = (
        v.organic() - v.ledger.expected_organic(),
        v.mineral() - v.ledger.expected_mineral(),
        v.energy() - v.ledger.expected_energy(),
    );
    assert!(
        o.abs() <= 1e-9 * v.organic().abs().max(1.0),
        "{when}: organic residual {o}"
    );
    assert!(
        n.abs() <= 1e-9 * v.mineral().abs().max(1.0),
        "{when}: mineral residual {n}"
    );
    assert!(
        e.abs() <= 1e-9 * v.energy().abs().max(1.0),
        "{when}: energy residual {e}"
    );
}

/// A config whose glowcap preset is the shipped one unless a test says otherwise, with the
/// five plants left exactly as they ship — but the sun's cost off: these fixtures lay logs
/// under open sky, and the sun is `glowcap_sun_tests`' subject (GLOWCAP-2).
fn config() -> FloraConfig {
    FloraConfig::default()
}

/// Lay a declared log on `site`: `organic` units of dead wood with the mineral and the
/// energy a dead trunk of that size holds, through 5b's new `DepositKind::DeadWood`.
/// Returns the three numbers it deposited.
fn log_on(flora: &mut Flora, site: Site, organic: f64) -> (f64, f64, f64) {
    let sc = flora.config().species(Species::Glowcap).clone();
    let (mineral, energy) = (sc.n_tissue * organic, sc.energy_density * organic);
    assert!(
        flora.deposit(
            site,
            Deposit {
                kind: DepositKind::DeadWood,
                organic,
                mineral,
                energy
            }
        ),
        "the log was refused at {site:?}"
    );
    (organic, mineral, energy)
}

// ------------------------------------------------------------- the deposit kind

/// **`DepositKind::DeadWood`**: the log lands in the pool a dieback fills, with its mineral
/// and its energy, booked as `deposited_*_in`, and it decomposes at `wood_decomposition`
/// from the tick after the inter-tick it arrived in — the snapshot rule, unchanged.
#[test]
fn a_dead_wood_deposit_joins_the_pool_and_decomposes_at_the_wood_rate() {
    let mut world = pillars(4, &[1], 0.5);
    let mut config = config();
    // A readable wood rate: the placeholder 1e-4 /s would move 2e-6 of the pool per tick.
    config.wood_decomposition = 1.0;
    config.decomposition = 0.0;
    let mut flora = Flora::new(config);
    let site = at(1);
    let (organic, mineral, energy) = log_on(&mut flora, site, 0.4);

    let v = flora.view();
    let g = v
        .ground_at(site)
        .expect("the deposit provisioned no ground")
        .clone();
    assert_eq!(
        (g.dead_wood, g.dead_wood_mineral, g.dead_wood_energy),
        (organic, mineral, energy)
    );
    assert_eq!(
        (g.litter, g.carrion),
        (0.0, 0.0),
        "a log is neither litter nor a corpse"
    );
    assert_eq!(v.ledger.deposited_organic_in, organic);
    assert_eq!(v.ledger.deposited_mineral_in, mineral);
    assert_eq!(v.ledger.deposited_energy_in, energy);
    // The lazy provisioning is `seeded_mineral_in`, as it is for a founder.
    assert_eq!(v.ledger.seeded_mineral_in, flora.config().initial_mineral);
    assert_residuals(&flora, "after a log was laid");

    flora.step(&mut world);
    let v = flora.view();
    let g = v.ground_at(site).expect("ground").clone();
    let gone = organic - g.dead_wood;
    assert!(
        (gone - 1.0 * DT * organic).abs() < 1e-15,
        "{gone} of {organic} in one tick"
    );
    assert!(
        (v.ledger.respired_out - gone).abs() < 1e-15,
        "the wood was not respired"
    );
    // Mineral to the soil at the stock's own fraction, energy to heat at its own density.
    assert!((g.mineral - flora.config().initial_mineral - mineral * DT).abs() < 1e-15);
    assert!((v.ledger.heat_out - energy * DT).abs() < 1e-15);
    assert_residuals(&flora, "after one tick of log decomposition");
}

// ---------------------------------------------------------------------- validity

/// The glowcap's own shape, in the model rather than in the picture: **one crown cell at
/// every size** on the 0.25 m grid. Package L put its crown on the ladder, 0.125–0.25 m
/// tall and 0.0625 m in radius, so it is no longer the lowest crown of the six — a
/// full-grown cap stands over a velvetpad's 0.125 m pad — and that old half of this
/// test went with the old size.
#[test]
fn a_glowcap_crown_is_one_cell_high_at_every_size() {
    let config = config();
    let sc = &config.glowcap;
    for wood in [sc.alive_min, 0.5 * sc.wood_max, sc.wood_max] {
        let t = wood / sc.wood_max;
        assert_eq!(sc.crown_voxels(wood, 0.25), 1, "at wood {wood}");
        assert!(
            (sc.crown_height_m_at(wood) - (0.125 + t * 0.125)).abs() < 1e-12,
            "at wood {wood}"
        );
        assert_eq!(sc.crown_radius_m_at(wood), 0.0625, "at wood {wood}");
    }
}

// -------------------------------------------- Astra's round 8: the deposit boundary

/// **R8.1: pruning a site books out its carrion too.** A carrion deposit of
/// `(0.4, 0.012, 0.9)` on a support face, the support taken away, one step: the three
/// stocks leave through `removed_*_out` and the residuals stay at noise. Before the repair
/// they were −0.4, −0.012 and −0.9 — an actual residual, because `FloraView`'s totals count
/// the carrion pool.
#[test]
fn pruning_an_unsupported_site_books_out_its_carrion() {
    let mut world = pillars(4, &[1], 0.5);
    let mut flora = Flora::new(config());
    let site = at(1);
    let (organic, mineral, energy) = (0.4, 0.012, 0.9);
    assert!(flora.deposit(
        site,
        Deposit {
            kind: DepositKind::Carrion,
            organic,
            mineral,
            energy
        }
    ));
    let pool = flora.view().ground_at(site).expect("provisioned").mineral;
    assert_residuals(&flora, "after a carrion deposit");

    // Take the support away: the face at `y = 2` is no longer a support, so the site is
    // gone with it. (The column's bedrock is still there, so the *column* has a support
    // face lower down; what the site lost is its own.)
    for y in 1..=2 {
        world.apply(WorldCommand::SetMaterial {
            x: 1,
            y,
            z: 0,
            material: Material::Air,
        });
    }
    assert!(
        !world.view().is_support(1, 2, 0),
        "the face is still a support"
    );
    flora.step(&mut world);

    let v = flora.view();
    assert!(
        v.ground_at(site).is_none(),
        "the site survived losing its support"
    );
    assert_eq!(
        v.ledger.removed_organic_out, organic,
        "the carrion was not booked out"
    );
    assert_eq!(
        v.ledger.removed_mineral_out,
        mineral + pool,
        "with the soluble pool"
    );
    assert_eq!(v.ledger.removed_energy_out, energy);
    assert_eq!(
        v.organic(),
        0.0,
        "something is still standing: {:?}",
        v.stands
    );
    assert_residuals(&flora, "after the support was taken away");
}

/// **R8.1, the other half**: a deposit made **directly** on a site that is not a support
/// face is accepted — `deposit` reads no world — and booked out by the next tick's step 1,
/// which is what its own doc promises. All three kinds, and all three residuals.
#[test]
fn a_deposit_on_a_site_with_no_support_is_booked_out_by_the_next_tick() {
    for kind in [
        DepositKind::Carrion,
        DepositKind::Litter,
        DepositKind::DeadWood,
    ] {
        let mut world = pillars(4, &[1], 0.5);
        let mut flora = Flora::new(config());
        // A site in the void: `pillars` left column 2 with nothing solid at all.
        let nowhere = Site { x: 2, y: 2, z: 0 };
        assert!(cubarium_voxel_flora::highest_support(&world.view(), 2, 0).is_none());
        let (organic, mineral, energy) = (0.4, 0.012, 0.9);
        assert!(
            flora.deposit(
                nowhere,
                Deposit {
                    kind,
                    organic,
                    mineral,
                    energy
                }
            ),
            "{kind:?}"
        );
        assert_residuals(&flora, "after a deposit into the void");

        flora.step(&mut world);
        let v = flora.view();
        assert!(
            v.ground_at(nowhere).is_none(),
            "{kind:?}: the void site survived"
        );
        assert_eq!(v.ledger.removed_organic_out, organic, "{kind:?}");
        assert_eq!(
            v.ledger.removed_mineral_out,
            mineral + flora.config().initial_mineral,
            "{kind:?}"
        );
        // Litter is the one kind with an energy cap: `e_d_max · D` is 0.8 of the 0.9
        // offered, and the 0.1 it cannot hold left as heat when the deposit landed, which
        // is the rule round 5a already had.
        let held = if kind == DepositKind::Litter {
            flora.config().litter_energy_cap * organic
        } else {
            energy
        };
        assert_eq!(v.ledger.removed_energy_out, held, "{kind:?}");
        assert_eq!(v.ledger.heat_out, energy - held, "{kind:?}");
        assert_residuals(&flora, "after an unsupported deposit was pruned");
    }
}

/// **R8.2: a deposit with no organic matter in it settles at once.** A dead pool
/// decomposes `rate · dt · organic`, so `(0, 0.02, 0.4)` in a pool would have held its
/// mineral for ever and never released its energy. It is still accepted and still booked
/// `deposited_*_in` in full — an exhausted consumer has to have somewhere to put the
/// mineral its respiration left behind — but the mineral goes straight to the site's
/// soluble pool and the energy leaves as heat, which is where decomposition would have sent
/// them. Both for all three kinds, with the pools left empty.
#[test]
fn a_zero_organic_deposit_credits_the_pool_and_the_heat_at_once() {
    for kind in [
        DepositKind::Carrion,
        DepositKind::Litter,
        DepositKind::DeadWood,
    ] {
        let mut world = pillars(4, &[1], 0.5);
        let mut flora = Flora::new(config());
        let site = at(1);
        let (mineral, energy) = (0.02, 0.4);
        assert!(
            flora.deposit(
                site,
                Deposit {
                    kind,
                    organic: 0.0,
                    mineral,
                    energy
                }
            ),
            "{kind:?}: a consumer with only mineral left was refused"
        );
        let v = flora.view();
        let g = v.ground_at(site).expect("provisioned").clone();
        assert_eq!(
            (g.litter, g.dead_wood, g.carrion),
            (0.0, 0.0, 0.0),
            "{kind:?}: a pool"
        );
        assert_eq!(
            (g.litter_mineral, g.dead_wood_mineral, g.carrion_mineral),
            (0.0, 0.0, 0.0),
            "{kind:?}: mineral stranded in a pool that can never release it"
        );
        assert_eq!(
            g.mineral,
            flora.config().initial_mineral + mineral,
            "{kind:?}"
        );
        assert_eq!(v.ledger.heat_out, energy, "{kind:?}");
        assert_eq!(v.ledger.deposited_mineral_in, mineral, "{kind:?}");
        assert_eq!(v.ledger.deposited_energy_in, energy, "{kind:?}");
        assert_eq!(v.ledger.deposited_organic_in, 0.0, "{kind:?}");
        assert_residuals(&flora, "after a zero-organic deposit");

        // And it stays settled: nothing about it moves again.
        run(&mut flora, &mut world, 5);
        let v = flora.view();
        assert_eq!(
            v.ground_at(site).expect("ground").mineral,
            flora.config().initial_mineral + mineral
        );
        assert_eq!(v.ledger.heat_out, energy, "{kind:?}");
        assert_residuals(&flora, "five ticks after a zero-organic deposit");
    }
}

/// **R8.5: what waits for the next tick is the organic throughput, and not every
/// currency.** `decompose` sizes its draw on the **tick-start** organic stock but takes the
/// mineral and the energy at the pool's **current** density, so material parcels are not
/// age-isolated: mineral that arrived inside this tick can leave inside this tick.
///
/// Astra's own case, built out of the model: one old unit of litter holding **no** mineral
/// in the tick-start snapshot, one fresh unit shed inside the tick carrying **one** mineral,
/// and a decomposition step of half the old stock — `dec = 0.5`, pool now 2.0, so
/// `f = 0.25` and **0.25 of mineral reaches the soluble pool immediately**. That is the
/// inherited well-mixed-pool rule and it conserves every currency; it is documented rather
/// than changed, and this pins it before a consumer relies on a stronger claim.
#[test]
fn decomposition_delays_organic_matter_and_not_the_mineral_of_a_mixed_pool() {
    let mut config = config();
    // A stand that sheds its whole canopy in one tick and does nothing else: no income, no
    // maintenance, so no growth, no dieback and no mineral draw.
    let sc = &mut config.bloomcrown;
    sc.assimilation = 0.0;
    sc.maintenance = 0.0;
    sc.senescence = 1e9;
    sc.alpha = 2.0;
    sc.n_tissue = 1.0;
    sc.wood_max = 1.0;
    // Half of the tick-start stock per tick: `rate · DT` = 0.5.
    config.decomposition = 0.5 / DT;
    config.wood_decomposition = 0.0;
    let initial_mineral = config.initial_mineral;
    let mut world = pillars(4, &[1], 0.5);
    let mut flora = Flora::new(config);
    let site = at(1);

    // The old unit: one of organic matter with no mineral and no energy in it, laid in the
    // inter-tick so that it is in the next tick's snapshot.
    assert!(flora.deposit(
        site,
        Deposit {
            kind: DepositKind::Litter,
            organic: 1.0,
            mineral: 0.0,
            energy: 0.0
        }
    ));
    // The fresh unit: a founder at wood 0.5 sheds `alpha · W` = 1.0 of foliage this tick,
    // and the fraction rule sends `n_tissue · 1.0` = 1.0 of mineral with it.
    assert!(flora.apply(
        &world,
        Command::Seed {
            x: 1,
            z: 0,
            species: Species::Bloomcrown,
            wood: 0.5
        }
    ));
    let pool0 = flora.view().ground_at(site).expect("ground").mineral;
    assert_eq!(pool0, initial_mineral, "the fixture's premise");
    assert_residuals(&flora, "before the mixed tick");

    flora.step(&mut world);

    let v = flora.view();
    let g = v.ground_at(site).expect("ground").clone();
    // 1.0 old + 1.0 shed = 2.0, less `dec` = 0.5 of it.
    assert!((g.litter - 1.5).abs() < 1e-12, "litter {}", g.litter);
    // And the mineral: 1.0 arrived this tick, 0.25 of it is already in the soluble pool.
    assert!(
        (g.mineral - (pool0 + 0.25)).abs() < 1e-12,
        "the soluble pool is {} and not {}: the mixed-density release",
        g.mineral,
        pool0 + 0.25
    );
    assert!(
        (g.litter_mineral - 0.75).abs() < 1e-12,
        "litter mineral {}",
        g.litter_mineral
    );
    assert_residuals(&flora, "after one mixed-density decomposition step");
}


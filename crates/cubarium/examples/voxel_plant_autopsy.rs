//! Voxel plant autopsy: what kills every seeded stand in the authored habitat.
//!
//! ```text
//! cargo run --release -p cubarium --example voxel_plant_autopsy -- 6 > runs/voxel-plant-autopsy.csv
//! ```
//!
//! Read-only diagnosis for `design/handoffs/voxel-collapse-diagnosis-2026-09-20.md` D1.
//! Nothing here changes a rule, a constant, a seeder line or the terrain: it seeds the
//! authored habitat exactly as `habitat::seed` does and then reports, per stand, the
//! quantities the stand's own rules read.
//!
//! **Plant only.** The world and the plant layer are stepped, and the fauna the seeder
//! introduces is left standing but never stepped, so nothing grazes. That is the control
//! the census (`design/7_Research/voxel-census-2026-09-20.md`) says is worth having: run A
//! (legacy grazers) and run B (live founders) collapse to the same minute, so if this
//! plant-only run reproduces those minutes the cause is not consumption. The coupled form
//! is `Sim::new(world, flora, fauna, SimConfig::experiment(), None)`; it is not used here
//! because a grazed stand would confound the income arithmetic below.
//!
//! Output:
//!
//! - stdout, one CSV row per living stand per simulated minute: site, the water depth and
//!   root-box wetness its predicate reads, sky visibility, its light response, `μ`,
//!   aeration stress, `W/P/Q`, the site's mineral pool, this tick's income against this
//!   tick's maintenance, and which clause of its own survival rule is failing;
//! - stderr, the seeding report (with each founder's own establishment gates at the site
//!   the seeder chose), one line per death with the readings it died on, and a closing
//!   summary of the reproduction path — requested, funded and landed propagules, the
//!   largest parcel each species ever saved against its package size, the banks, and the
//!   skyline's gate-by-gate eligibility at the start and at the end.
//!
//! `--wet` runs the **counterfactual probe**, and it changes nothing in the repository:
//! the same authored terrain and the same seeder, under the study arena's own water
//! supply — `rain_m_per_s` 2e-4 (retired `cubarium-voxel-flora/examples/harness`'s
//! `HARNESS_RAIN_M_PER_S`) and an aquifer charged to a metre above the lowest support
//! face. It is the experiment condition that tells a dry world from a dry plant model,
//! and it is here so the proposal at the end of the diagnosis has a measurement under it.

use cubarium::voxel::VoxelConfig;
use cubarium::voxel::habitat;
use cubarium::voxel::install_default_founders;
use cubarium::voxel::scene;
use cubarium_voxel::{Command as WorldCommand, VoxelView, World};
use cubarium_voxel_fauna::{Fauna, FaunaConfig, Senses, TICK_HZ};
use cubarium_voxel_flora::{
    DT, Flora, FloraConfig, Gates, Site, SkyCache, Species, SpeciesConfig, Stand, Trophic,
    highest_support,
};
use cubarium_voxel_sim::{Sim, SimConfig};

/// One simulated minute, in ticks.
const TICKS_PER_MIN: u64 = 60 * TICK_HZ as u64;

/// The reporting period of the per-species table, in simulated minutes.
const REPORT_MIN: u64 = 30;

/// The study arena's rain tap, for the `--wet` probe: `HARNESS_RAIN_M_PER_S` of
/// retired `crates/cubarium-voxel-flora/examples/harness`, restated rather than depended on.
const PROBE_RAIN_M_PER_S: f64 = 0.0002;

/// First seed a `preset=` arm offers the host's lake gate, exactly as
/// `examples/voxel_founder_autopsy.rs` does: the host draws random seeds, an arm has to
/// be re-runnable, so the draws are `base`, `base + 1`, … Any other base is `seed=N`.
const PRESET_SEED_BASE: u64 = 1;

/// The world and the layers, stepped either way the brief asks for.
///
/// **`plants-only`** steps the world and the plant layer by hand and never steps the
/// fauna the seeder introduced, which is the control the census asks for: if a
/// plants-only arm reproduces a coupled arm's collapse, consumption is not the cause.
/// **`coupled`** is the host's own schedule — `Sim` with the settled [`Senses`] field and
/// the default heuristic founders — so the same world is read with grazing on.
enum Engine {
    Plants(Box<World>, Box<Flora>),
    Coupled(Box<Sim>),
}

impl Engine {
    fn step(&mut self) {
        match self {
            Engine::Plants(world, flora) => {
                world.step();
                flora.step(world);
            }
            Engine::Coupled(sim) => sim.step(),
        }
    }

    fn world(&self) -> &World {
        match self {
            Engine::Plants(world, _) => world,
            Engine::Coupled(sim) => sim.world(),
        }
    }

    fn flora(&self) -> &Flora {
        match self {
            Engine::Plants(_, flora) => flora,
            Engine::Coupled(sim) => sim.flora(),
        }
    }
}

/// Deaths sorted by the clause of the stand's own survival rule that was failing on its
/// last tick alive. **The flora ledger books `deaths` without a cause** (`FloraLedger`
/// has one counter), so every cause here is *inferred* from the readings at the tick of
/// death and named by the same `clause` the CSV prints.
#[derive(Clone, Copy, Default)]
struct Causes {
    drowned: u32,
    thirst: u32,
    light: u32,
    foliage: u32,
    substrate: u32,
    deficit: u32,
    solvent: u32,
}

impl Causes {
    fn record(&mut self, clause: &str) {
        let slot = match clause.split(':').next().unwrap_or("") {
            "drowning" => &mut self.drowned,
            "moisture" => &mut self.thirst,
            "light" => &mut self.light,
            "foliage" => &mut self.foliage,
            "substrate" => &mut self.substrate,
            "deficit" => &mut self.deficit,
            _ => &mut self.solvent,
        };
        *slot += 1;
    }

    fn total(&self) -> u32 {
        self.drowned
            + self.thirst
            + self.light
            + self.foliage
            + self.substrate
            + self.deficit
            + self.solvent
    }

    /// Only the causes that actually happened, so a row is readable.
    fn label(&self) -> String {
        let parts = [
            ("drown", self.drowned),
            ("thirst", self.thirst),
            ("light", self.light),
            ("nofoliage", self.foliage),
            ("substrate", self.substrate),
            ("deficit", self.deficit),
            ("solvent", self.solvent),
        ];
        let out: Vec<String> = parts
            .iter()
            .filter(|(_, n)| *n > 0)
            .map(|(name, n)| format!("{name} {n}"))
            .collect();
        if out.is_empty() {
            "-".to_string()
        } else {
            out.join(" ")
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // Training, search and experiment runs take the coarse water (`water_every=`).
    cubarium_voxel_sim::experiment_args(&args);
    // `threads=N`: this run's share of the machine. The gate runs many of these side by
    // side; without it each takes every core (`cubarium_voxel::set_thread_override`).
    if let Some(n) = args
        .iter()
        .find_map(|a| a.strip_prefix("threads=").and_then(|s| s.parse().ok()))
    {
        cubarium_voxel::set_thread_override(n);
    }
    let wet = args.iter().any(|a| a == "--wet");
    let hours: f64 = args
        .iter()
        .find_map(|a| a.parse::<f64>().ok())
        .unwrap_or(6.0);
    // `preset=<small|default|wide>` is the **landscape arm**: the world `cubarium voxel`
    // builds with no TOML for that preset, through `voxel::found`, instead of the
    // authored fixture this file used to be the only reader of.
    let preset: Option<&'static cubarium_voxel::Preset> = args
        .iter()
        .find_map(|a| a.strip_prefix("preset="))
        .map(|name| {
            cubarium_voxel::Preset::find(name).unwrap_or_else(|| {
                let known: Vec<&str> = cubarium_voxel::PRESETS.iter().map(|p| p.name).collect();
                panic!("no landform preset is called {name:?}; the shipped ones are {known:?}")
            })
        });
    let seed_base: u64 = args
        .iter()
        .find_map(|a| a.strip_prefix("seed=").and_then(|s| s.parse().ok()))
        .unwrap_or(PRESET_SEED_BASE);
    // The arms. `plants-only` is the default and what this file always did; `coupled`
    // runs the host's schedule with the built-in founders so the two can be read side by
    // side on one world.
    let coupled = args.iter().any(|a| a == "coupled");
    assert!(
        !(coupled && args.iter().any(|a| a == "plants-only")),
        "pick one arm: `plants-only` (the default) or `coupled`"
    );
    assert!(
        !wet || preset.is_none(),
        "--wet is the authored fixture's counterfactual; a preset arm carries its recipe's own water"
    );

    if let Some(preset) = preset {
        run_preset(preset, seed_base, coupled, hours);
        return;
    }

    let cfg = VoxelConfig::default();
    let mut world_cfg = cfg.sim.world.clone();
    if wet {
        // A metre of head above the lowest support face of this very terrain, which is
        // how the arena charges its own aquifer.
        let probe = scene::authored(cfg.sim.world.clone());
        let low = skyline_of(&probe).first().map_or(0, |s| s.y);
        world_cfg.rain_m_per_s = PROBE_RAIN_M_PER_S;
        world_cfg.initial_aquifer_head_m = f64::from(low) * cfg.sim.world.voxel_m + 1.0;
        eprintln!(
            "--wet: the counterfactual probe — rain {} m/s, aquifer head {:.3} m. \
             The terrain, the seeder and every preset are untouched.",
            world_cfg.rain_m_per_s, world_cfg.initial_aquifer_head_m
        );
    }
    let world = scene::authored(world_cfg.clone());
    let flora = Flora::new(FloraConfig::default());
    let fauna = Fauna::new(FaunaConfig::default());
    run(
        world,
        flora,
        fauna,
        None,
        coupled,
        hours,
        &format!("authored fixture{}", if wet { ", --wet probe" } else { "" }),
    );
}

/// The `preset=` arm: exactly what `cubarium voxel` does with no TOML for this preset —
/// the recipe's own extents and cell size, the recipe's own water (`World::new` writes
/// the cycle onto the config), the lake gate over `LAKE_SEED_TRIES` draws through
/// [`cubarium::voxel::found`], and the plant layer scaled to the cell size the
/// way the host scales it. Read-only: nothing here changes a rule or a constant.
fn run_preset(preset: &cubarium_voxel::Preset, seed_base: u64, coupled: bool, hours: f64) {
    let world_cfg = preset.config();
    // The host's founding loop: lake gate, pre-roll with the opening shower, seeding and
    // the acceptance check. The world comes back **already seeded**.
    let founded = cubarium::voxel::found(
        &world_cfg,
        &cubarium::voxel::LayerConfig::new(&cubarium_voxel_sim::params::Params::defaults(), world_cfg.voxel_m),
        cubarium_voxel_fauna::FaunaConfig::default().founder_counts(),
        cubarium::voxel::Seeds::from(seed_base),
        false,
    );
    let world = founded.world;
    let lake = cubarium_voxel::hydrate::lake(&world);
    eprintln!(
        "scene: preset {} ({}x{}x{} at {} m, seed {}, {} lake / {} habitat rejected, {}), \
         lake {:.3} m3 over {:.2} m2 visible; flora scaled for {} m cells",
        preset.name,
        world.config().width,
        world.config().height,
        world.config().depth,
        world.config().voxel_m,
        founded.seed,
        founded.lake_rejected,
        founded.habitat_rejected,
        if founded.accepted { "accepted" } else { "NOT accepted" },
        lake.volume_m3,
        lake.visible_m2,
        world.config().voxel_m,
    );
    run(
        world,
        founded.flora,
        founded.fauna,
        Some(founded.seeded),
        coupled,
        hours,
        &format!("preset {} seed {}", preset.name, founded.seed),
    );
}

/// Seed the habitat, report the gates, step the arm and write the autopsy. The only
/// difference between the arms is which engine steps the world.
fn run(
    mut world: World,
    mut flora: Flora,
    mut fauna: Fauna,
    seeded: Option<habitat::Seeded>,
    coupled: bool,
    hours: f64,
    label: &str,
) {
    let world_cfg = world.config().clone();
    // A preset arm arrives seeded by the founding loop; the authored fixture is seeded
    // here, once.
    let seeded = match seeded {
        Some(seeded) => seeded,
        None => habitat::seed(&mut world, &mut flora, &mut fauna),
    };
    eprintln!(
        "arm: {} ({})",
        if coupled {
            "coupled (the host's schedule, built-in founders, grazing on)"
        } else {
            "plants-only (the fauna the seeder introduced is never stepped)"
        },
        label,
    );
    eprintln!(
        "seeded: stands={} logs={} litter_tiles={} founders={:?}",
        seeded.stands, seeded.logs, seeded.litter_tiles, seeded.founders
    );
    eprintln!(
        "world: {}x{}x{} voxel_m {} closed_budget {} rain_m_per_s {} evaporation_m_per_s {} \
         climate {} dry_gap_s {}..{} aquifer_head_m {:.3} outlet_m3_per_s {}",
        world_cfg.width,
        world_cfg.height,
        world_cfg.depth,
        world_cfg.voxel_m,
        world_cfg.closed_water_budget,
        world_cfg.rain_m_per_s,
        world_cfg.evaporation_m_per_s,
        world_cfg.climate.preset.name(),
        world_cfg.climate.dry_gap_min_s,
        world_cfg.climate.dry_gap_max_s,
        world.aquifer_head_m(),
        world_cfg.outlet_m3_per_s,
    );

    // ---- at seeding: every founder, and its own establishment predicate at the site the
    // seeder's environment proxy gave it. The predicate is germination's test and a
    // founder is not held to it; a founder standing where its own seeds could never start
    // is still a fact about the placement.
    eprintln!("\n--- at seeding: every founder against its own establishment predicate ---");
    {
        let fv = flora.view();
        let view = world.view();
        for stand in fv.stands.iter() {
            let sc = fv.config.species(stand.species);
            let g = fv.establishment_gates(&view, stand.site, stand.species);
            eprintln!(
                "seed id={:<3} {:<14} site=({:>3},{:>2},{:>2}) water={:.4} m soil_vox={} \
                 mean_water={} sat_frac={:.3} sky={:.3} | mu={:.3} | gates {} [{}]",
                stand.id,
                stand.species.name(),
                stand.site.x,
                stand.site.y,
                stand.site.z,
                g.water_depth_m,
                g.soil_voxels,
                g.mean_water
                    .map_or("none".to_string(), |p| format!("{p:.4}")),
                g.saturated_fraction,
                g.sky_visibility,
                mu_of(g.mean_water, sc),
                if g.passes() { "pass" } else { "REFUSE" },
                failed_gates(&g, sc),
            );
        }
    }

    // ---- the one tally the brief asks for at t = 0: per species, how many seeded
    // stands pass their **own** establishment predicate where the seeder put them.
    eprintln!("\n--- t = 0: seeded stands passing their own establishment predicate ---");
    {
        let fv = flora.view();
        let view = world.view();
        let mut pass = [0u32; Species::COUNT];
        let mut total = [0u32; Species::COUNT];
        let mut shut: [Vec<String>; Species::COUNT] = Default::default();
        for stand in fv.stands.iter() {
            let i = stand.species.index();
            let sc = fv.config.species(stand.species);
            let g = fv.establishment_gates(&view, stand.site, stand.species);
            total[i] += 1;
            if g.passes() {
                pass[i] += 1;
            } else {
                shut[i].push(failed_gates(&g, sc));
            }
        }
        for species in Species::ALL {
            let i = species.index();
            if total[i] == 0 {
                continue;
            }
            let sc = fv.config.species(species);
            eprintln!(
                "{:<14} {:>2}/{:<2} pass | bands: wilt {:.2} sat {:.2} establish_pore {:.2} \
                 drown {:.2} m light {:.2} | shut: {}",
                species.name(),
                pass[i],
                total[i],
                sc.wilt_water,
                sc.full_water,
                sc.establish_water_min,
                sc.drown_depth_m,
                sc.establish_light_min,
                if shut[i].is_empty() {
                    "-".to_string()
                } else {
                    shut[i].join(" | ")
                },
            );
        }
    }

    // ---- the skyline's eligibility at the start, per species.
    let skyline = skyline_of(&world);
    let mut sky = SkyCache::default();
    eprintln!(
        "\n--- skyline eligibility at t = 0 ({} columns) ---",
        skyline.len()
    );
    report_eligibility(0, &flora, &world, &skyline, &mut sky);

    // ---- the engine. The coupled arm is the host's: the settled sense field, the
    // default heuristic founders, and the outlet opened as the closed budget's return
    // flow after the layers are built, exactly as `voxel/mod.rs` and
    // `examples/voxel_founder_autopsy.rs` do it.
    let mut engine = if coupled {
        install_default_founders(&mut fauna).expect("the default heuristic controllers install");
        let mut senses = Senses::with_cue(fauna.config().cue);
        senses.settle(&world.view(), &flora.view());
        let mut sim = Sim::new(world, flora, fauna, SimConfig::experiment(), Some(senses));
        if sim.world().config().closed_water_budget && !sim.world().outlet_open() {
            sim.world_mut()
                .apply(WorldCommand::SetOutlet { open: true });
            eprintln!("scene: closed water budget — the outlet is open as the return flow");
        }
        Engine::Coupled(Box::new(sim))
    } else {
        if world.config().closed_water_budget && !world.outlet_open() {
            world.apply(WorldCommand::SetOutlet { open: true });
            eprintln!("scene: closed water budget — the outlet is open as the return flow");
        }
        Engine::Plants(Box::new(world), Box::new(flora))
    };

    // ---- the run.
    print_header();
    let total_ticks = (hours * 3600.0 * f64::from(TICK_HZ)) as u64;
    let mut prev: Vec<(u64, Stand)> = sorted_by_id(engine.flora());
    let mut max_parcel = [0.0f64; Species::COUNT];
    let mut max_bank = [0.0f64; Species::COUNT];
    // Per species, inferred causes of death and establishments, cumulative.
    let mut causes = [Causes::default(); Species::COUNT];
    let mut establishments = [0u32; Species::COUNT];

    print_minute(0, 0, engine.flora(), engine.world());
    eprintln!("\n--- per species, every {REPORT_MIN} simulated minutes ---");
    report_species(0, engine.flora(), engine.world(), &causes, &establishments);
    report_water(0, engine.world(), engine.flora());
    for tick in 1..=total_ticks {
        engine.step();

        {
            let fv = engine.flora().view();
            for s in fv.stands.iter() {
                let i = s.species.index();
                max_parcel[i] = max_parcel[i].max(s.parcel);
            }
            for g in fv.ground.iter() {
                for species in Species::ALL {
                    let o = g.seed_organic(species);
                    let i = species.index();
                    max_bank[i] = max_bank[i].max(o);
                }
            }
        }

        // The merge runs every tick and both ways: a birth and a death in the same tick
        // leave the count unchanged, and the old length test would have missed both.
        let now = sorted_by_id(engine.flora());
        if now != prev {
            report_deaths(
                tick,
                &prev,
                &now,
                engine.flora(),
                engine.world(),
                &mut causes,
            );
            for (id, stand) in &now {
                if prev.binary_search_by_key(id, |e| e.0).is_err() {
                    establishments[stand.species.index()] += 1;
                }
            }
        }
        prev = now;

        if tick % TICKS_PER_MIN == 0 {
            print_minute(tick / TICKS_PER_MIN, tick, engine.flora(), engine.world());
        }
        if tick % (REPORT_MIN * TICKS_PER_MIN) == 0 {
            let minute = tick / TICKS_PER_MIN;
            report_species(
                minute,
                engine.flora(),
                engine.world(),
                &causes,
                &establishments,
            );
            report_water(minute, engine.world(), engine.flora());
            let mut sky = SkyCache::default();
            report_eligibility(minute, engine.flora(), engine.world(), &skyline, &mut sky);
        }
    }
    let world = engine.world();
    let flora = engine.flora();

    // ---- the reproduction path, which is the germination question.
    eprintln!("\n--- reproduction, whole run ---");
    {
        let fv = flora.view();
        eprintln!(
            "establishments={} deaths={} births={} (births includes the {} seeded founders)",
            fv.ledger.establishments, fv.ledger.deaths, fv.ledger.births, seeded.stands
        );
        for species in Species::ALL {
            let sc = fv.config.species(species);
            let i = species.index();
            let package = sc.alive_min / sc.propagule_split[0];
            // What a founder can ever pay: its reserve above its own donor floor, net of
            // construction. A founder is seeded at `reserve_cap · W` with `W = donor_min`.
            let w = 0.5 * sc.wood_max;
            let spendable = (sc.reserve_cap * w - sc.donor_reserve_floor * sc.reserve_cap * w)
                / (1.0 + sc.build);
            eprintln!(
                "{:<14} package={:.5} | requested={:.5} funded={:.5} landed={:.5} \
                 | max parcel seen={:.5} ({:>5.1}% of a package) | max bank seen={:.5} \
                 | a founder's whole spendable reserve buys {:.1}% of a package",
                species.name(),
                package,
                fv.ledger.propagule_requested[i],
                fv.ledger.propagule_funded[i],
                fv.ledger.propagule_landed[i],
                max_parcel[i],
                100.0 * max_parcel[i] / package,
                max_bank[i],
                100.0 * spendable / package,
            );
        }
    }

    eprintln!("\n--- skyline eligibility at the end ---");
    let mut sky = SkyCache::default();
    report_eligibility((hours * 60.0) as u64, flora, world, &skyline, &mut sky);
}

// ------------------------------------------------------------------ the readings

/// `μ`, the species' moisture ramp over its root box's mean available water (package F).
/// An empty box wilts, which is `moisture_of`'s own rule.
fn mu_of(mean_water: Option<f64>, sc: &SpeciesConfig) -> f64 {
    mean_water.map_or(0.0, |a| sc.moisture_at(a))
}

/// This tick's income and maintenance for one stand, in organic-matter units: the
/// arithmetic of `step::grow`'s §4.1–4.3, read rather than run.
fn income_and_maintenance(
    fv: &cubarium_voxel_flora::FloraView<'_>,
    view: &VoxelView<'_>,
    stand: &Stand,
) -> (f64, f64, f64) {
    let sc = fv.config.species(stand.species);
    let n0 = fv.ground_at(stand.site).map_or(0.0, |g| g.mineral);
    let maintenance = sc.maintenance * stand.wood * DT;
    // Substrate is dead wood plus litter since S2 (3d1841b): the sum the gate and income read.
    let substrate = fv.substrate_in_box(view, stand.site, sc);
    let income = match sc.trophic {
        Trophic::Photo => {
            let monod = if n0 + sc.nutrient_half > 0.0 {
                n0 / (n0 + sc.nutrient_half)
            } else {
                0.0
            };
            let mineral_cap = if sc.n_tissue > 0.0 {
                n0 / sc.n_tissue
            } else {
                f64::INFINITY
            };
            (sc.assimilation
                * stand.light
                * stand.moisture
                * (1.0 - stand.aeration_stress)
                * stand.foliage
                * monod
                * DT)
                .min(sc.nutrient_draw_max * n0 * DT)
                .min(mineral_cap)
                .max(0.0)
        }
        Trophic::Saprotroph => {
            let demand = sc.substrate_uptake_per_s * stand.wood * stand.moisture * DT;
            sc.substrate_yield * demand.min(substrate).max(0.0)
        }
    };
    (income, maintenance, substrate)
}

/// Which clause of the stand's own survival rule is failing, named by the quantity that
/// is zero or short. The rule itself: income has to cover `maintenance · W · dt`, or the
/// shortfall comes out of the reserve and then diebacks `κ` of itself out of the wood,
/// and the stand dies when `W < alive_min`.
fn clause(
    sc: &SpeciesConfig,
    stand: &Stand,
    g: &Gates,
    income: f64,
    maintenance: f64,
    substrate: f64,
) -> String {
    if g.water_depth_m > sc.drown_depth_m {
        return format!(
            "drowning: water {:.4} m > drown_depth_m {:.2}",
            g.water_depth_m, sc.drown_depth_m
        );
    }
    if stand.moisture <= 0.0 {
        return match g.mean_water {
            None => format!(
                "moisture: no soil voxel in the root box ({} of them), mu = 0",
                g.soil_voxels
            ),
            Some(p) => format!(
                "moisture: mean_water {:.4} <= wilt_water {:.2}, mu = 0",
                p, sc.wilt_water
            ),
        };
    }
    if sc.trophic == Trophic::Saprotroph && substrate <= 0.0 {
        return "substrate: no dead wood left in the mycelium box".to_string();
    }
    if stand.light <= 0.0 && sc.trophic == Trophic::Photo {
        return format!("light: sky visibility {:.3}, response 0", g.sky_visibility);
    }
    if stand.foliage <= 0.0 && sc.trophic == Trophic::Photo {
        return "foliage: P = 0, nothing to fix with".to_string();
    }
    if income < maintenance {
        return format!(
            "deficit: income {income:.3e} < maintenance {maintenance:.3e} ({:.1}% covered)",
            100.0 * income / maintenance.max(f64::MIN_POSITIVE)
        );
    }
    "solvent".to_string()
}

/// Which establishment gates are shut, with the numbers they shut on.
fn failed_gates(g: &Gates, sc: &SpeciesConfig) -> String {
    let mut out: Vec<String> = Vec::new();
    if !g.pore_ok {
        out.push(format!(
            "pore {} < {:.2}",
            g.mean_water
                .map_or("none".to_string(), |p| format!("{p:.4}")),
            sc.establish_water_min
        ));
    }
    if !g.aeration_ok {
        out.push(format!(
            "saturated {:.3} > {:.2}",
            g.saturated_fraction, sc.establish_saturated_max
        ));
    }
    if !g.depth_ok {
        out.push(format!(
            "water {:.4} m > {:.2}",
            g.water_depth_m, sc.drown_depth_m
        ));
    }
    if !g.light_ok {
        out.push(format!(
            "sky {:.3} < {:.2}",
            g.sky_visibility, sc.establish_light_min
        ));
    }
    if !g.substrate_ok {
        out.push(format!(
            "substrate (dead wood {:.4} + litter {:.4}) < {:.3}",
            g.dead_wood, g.litter, sc.establish_substrate_min
        ));
    }
    if out.is_empty() {
        "all gates open".to_string()
    } else {
        out.join("; ")
    }
}

// ------------------------------------------------------------------ the reports

fn print_header() {
    println!(
        "sim_min,tick,id,species,x,y,z,water_m,soil_voxels,mean_water,saturated_fraction,\
         sky,light_response,mu,aeration_stress,wood,foliage,reserve,parcel,site_mineral,\
         litter,substrate_in_box,income,maintenance,covered,clause"
    );
}

fn print_minute(minute: u64, tick: u64, flora: &Flora, world: &World) {
    let fv = flora.view();
    let view = world.view();
    for stand in fv.stands.iter() {
        let sc = fv.config.species(stand.species);
        let g = fv.establishment_gates(&view, stand.site, stand.species);
        let (income, maintenance, substrate) = income_and_maintenance(&fv, &view, stand);
        let ground = fv.ground_at(stand.site);
        println!(
            "{minute},{tick},{},{},{},{},{},{:.5},{},{},{:.4},{:.4},{:.4},{:.4},{:.4},\
             {:.6},{:.6},{:.6},{:.6},{:.5},{:.5},{:.5},{:.4e},{:.4e},{:.4},\"{}\"",
            stand.id,
            stand.species.name(),
            stand.site.x,
            stand.site.y,
            stand.site.z,
            g.water_depth_m,
            g.soil_voxels,
            g.mean_water.map_or("".to_string(), |p| format!("{p:.5}")),
            g.saturated_fraction,
            g.sky_visibility,
            stand.light,
            stand.moisture,
            stand.aeration_stress,
            stand.wood,
            stand.foliage,
            stand.reserve,
            stand.parcel,
            ground.map_or(0.0, |x| x.mineral),
            ground.map_or(0.0, |x| x.litter),
            substrate,
            income,
            maintenance,
            income / maintenance.max(f64::MIN_POSITIVE),
            clause(sc, stand, &g, income, maintenance, substrate),
        );
    }
}

/// Every stand that vanished between the two snapshots, with the readings it held on its
/// last tick alive and the reading of the site it died on.
fn report_deaths(
    tick: u64,
    prev: &[(u64, Stand)],
    now: &[(u64, Stand)],
    flora: &Flora,
    world: &World,
    causes: &mut [Causes; Species::COUNT],
) {
    let fv = flora.view();
    let view = world.view();
    for (id, stand) in prev {
        if now.binary_search_by_key(id, |e| e.0).is_ok() {
            continue;
        }
        let sc = fv.config.species(stand.species);
        let g = fv.establishment_gates(&view, stand.site, stand.species);
        let (income, maintenance, substrate) = income_and_maintenance(&fv, &view, stand);
        let cause = if g.water_depth_m > sc.drown_depth_m {
            format!(
                "DROWNED (water {:.4} m > drown_depth_m {:.2})",
                g.water_depth_m, sc.drown_depth_m
            )
        } else {
            format!(
                "wood {:.6} fell below alive_min {:.4} on unpaid maintenance",
                stand.wood, sc.alive_min
            )
        };
        let clause = clause(sc, stand, &g, income, maintenance, substrate);
        causes[stand.species.index()].record(&clause);
        eprintln!(
            "DEATH min={:>4} tick={:<7} id={:<3} {:<14} site=({:>3},{:>2},{:>2}) {} | \
             last W={:.6} P={:.6} Q={:.6} parcel={:.6} | mean_water={} mu={:.3} sky={:.3} \
             L={:.3} stress={:.3} | income={:.3e} maintenance={:.3e} | {}",
            tick / TICKS_PER_MIN,
            tick,
            id,
            stand.species.name(),
            stand.site.x,
            stand.site.y,
            stand.site.z,
            cause,
            stand.wood,
            stand.foliage,
            stand.reserve,
            stand.parcel,
            g.mean_water
                .map_or("none".to_string(), |p| format!("{p:.5}")),
            stand.moisture,
            g.sky_visibility,
            stand.light,
            stand.aeration_stress,
            income,
            maintenance,
            clause,
        );
    }
}

/// The brief's per-species table, one block every [`REPORT_MIN`] simulated minutes:
/// stands, standing foliage and wood, establishments and deaths **by inferred cause**,
/// the mean available water in the species' own root boxes against its band, the mean
/// moisture ramp it turns into, the mean light response, and how much of this tick's
/// maintenance this tick's income covers.
fn report_species(
    minute: u64,
    flora: &Flora,
    world: &World,
    causes: &[Causes; Species::COUNT],
    establishments: &[u32; Species::COUNT],
) {
    let fv = flora.view();
    let view = world.view();
    let mut stands = [0u32; Species::COUNT];
    let mut foliage = [0.0f64; Species::COUNT];
    let mut wood = [0.0f64; Species::COUNT];
    let mut reserve = [0.0f64; Species::COUNT];
    let mut pore = [0.0f64; Species::COUNT];
    let mut pore_seen = [0u32; Species::COUNT];
    let mut mu = [0.0f64; Species::COUNT];
    let mut light = [0.0f64; Species::COUNT];
    let mut covered = [0.0f64; Species::COUNT];
    let mut in_band = [0u32; Species::COUNT];
    for stand in fv.stands.iter() {
        let i = stand.species.index();
        let sc = fv.config.species(stand.species);
        let g = fv.establishment_gates(&view, stand.site, stand.species);
        let (income, maintenance, _) = income_and_maintenance(&fv, &view, stand);
        stands[i] += 1;
        foliage[i] += stand.foliage;
        wood[i] += stand.wood;
        reserve[i] += stand.reserve;
        if let Some(p) = g.mean_water {
            pore[i] += p;
            pore_seen[i] += 1;
            if p > sc.wilt_water {
                in_band[i] += 1;
            }
        }
        mu[i] += stand.moisture;
        light[i] += stand.light;
        covered[i] += income / maintenance.max(f64::MIN_POSITIVE);
    }
    for species in Species::ALL {
        let i = species.index();
        let sc = fv.config.species(species);
        let n = f64::from(stands[i].max(1));
        let mean_water = if pore_seen[i] == 0 {
            "none".to_string()
        } else {
            format!("{:.4}", pore[i] / f64::from(pore_seen[i]))
        };
        eprintln!(
            "SPECIES min={minute:>4} {:<14} stands={:<3} foliage={:<9.5} wood={:<9.5} \
             reserve={:<9.5} | establishments={:<3} deaths={:<3} [{}] | mean_water={} \
             (wilt {:.2}, full {:.2}; above wilt {}/{}) mu={:.3} light={:.3} covered={:.3}",
            species.name(),
            stands[i],
            foliage[i],
            wood[i],
            reserve[i],
            establishments[i],
            causes[i].total(),
            causes[i].label(),
            mean_water,
            sc.wilt_water,
            sc.full_water,
            in_band[i],
            stands[i],
            mu[i] / n,
            light[i] / n,
            covered[i] / n,
        );
    }
}

/// The water ledger every [`REPORT_MIN`] minutes: where the inventory is standing, how
/// many showers have fallen, and the conservation residual that says whether any of it
/// can be believed.
fn report_water(minute: u64, world: &World, flora: &Flora) {
    let view = world.view();
    let fl = flora.view();
    let l = view.ledger;
    eprintln!(
        "WATER min={minute:>4} stored={:.5} pore={:.5} pooled={:.5} aquifer_head={:.3} \
         atmosphere={:.5} total={:.5} showers={} residual={:.3e} | cumulative rain_in={:.5} \
         reentry_in={:.5} evaporation_out={:.5} transpiration_out={:.5} outlet_out={:.5} \
         | flora transpired={:.5} consumed_organic={:.5}",
        view.stored_m3(),
        world.pore_m3(),
        world.pooled_m3(),
        world.aquifer_head_m(),
        view.atmosphere_m3,
        view.total_water_m3(),
        l.rain_events,
        view.total_residual(),
        l.rain_in,
        l.reentry_in,
        l.evaporation_out,
        l.transpiration_out,
        l.outlet_out,
        fl.ledger.transpired_m3,
        fl.ledger.consumed_organic_out,
    );
}

/// How many skyline columns each species' establishment predicate admits, and which gate
/// refuses the rest — the germination question, read off the one predicate the tick runs.
fn report_eligibility(
    minute: u64,
    flora: &Flora,
    world: &World,
    skyline: &[Site],
    sky: &mut SkyCache,
) {
    let fv = flora.view();
    let view = world.view();
    for species in Species::ALL {
        let sc = fv.config.species(species);
        let gates = fv.establishment_gates_over(&view, skyline, species, sky);
        let mut eligible = 0usize;
        let (mut pore, mut aer, mut depth, mut light, mut sub) = (0usize, 0, 0, 0, 0);
        for g in &gates {
            if g.passes() {
                eligible += 1;
            }
            if !g.pore_ok {
                pore += 1;
            }
            if !g.aeration_ok {
                aer += 1;
            }
            if !g.depth_ok {
                depth += 1;
            }
            if !g.light_ok {
                light += 1;
            }
            if !g.substrate_ok {
                sub += 1;
            }
        }
        eprintln!(
            "ELIG min={minute:>4} {:<14} eligible {:>5} of {:>5} | shut: pore<{:.2} {:>5}, saturated>{:.2} {:>5}, \
             water>{:.2} m {:>5}, sky<{:.2} {:>5}, dead wood<{:.3} {:>5}",
            species.name(),
            eligible,
            skyline.len(),
            sc.establish_water_min,
            pore,
            sc.establish_saturated_max,
            aer,
            sc.drown_depth_m,
            depth,
            sc.establish_light_min,
            light,
            sc.establish_substrate_min,
            sub,
        );
    }
}

// ------------------------------------------------------------------ small helpers

/// The stands by identity, sorted, so a disappearance is a merge and not a scan.
fn sorted_by_id(flora: &Flora) -> Vec<(u64, Stand)> {
    let mut out: Vec<(u64, Stand)> = flora.view().stands.iter().map(|s| (s.id, *s)).collect();
    out.sort_unstable_by_key(|e| e.0);
    out
}

/// Every column's highest support face, the seeder's own pool.
fn skyline_of(world: &World) -> Vec<Site> {
    let view = world.view();
    let (width, depth) = (world.config().width, world.config().depth);
    let mut out: Vec<Site> = Vec::new();
    for z in 0..depth {
        for x in 0..width as i64 {
            if let Some(site) = highest_support(&view, x, z) {
                out.push(site);
            }
        }
    }
    out.sort_by_key(|s| (s.y, s.x, s.z));
    out
}

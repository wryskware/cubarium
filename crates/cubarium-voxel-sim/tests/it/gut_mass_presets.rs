//! **GUT-MASS** (Wrysk 2026-10-09, training plan Q10; shipped 2026-10-10): each lineage is
//! heavier against the plants by its own factor. Since SIZE-NOT-MASS every size comparison
//! reads body / `mass_scale` ([`FounderPhysiology::size`]), so the masses no longer move the
//! predation windows; every shipped preset must still load and keep the windows the roles
//! were built on (GUT-MASS-2's confirmations):
//! - a lone Veilhound takes an adult frondgrazer, but not an adult loftstrider, which a
//!   pack of three can (roster R3);
//! - a grown lanternjaw takes frondgrazer juveniles, capgnawers and bellwings (role call
//!   7 B), and is out of a lone Veilhound's window (LANTERNJAW-LIFE);
//! - a grown seedporter takes a grown littershredder (Wrysk's decision A) and bellwings;
//! - a lanternjaw larva's hosts are the lineages that would host it were every lineage at
//!   one mass (main's relation): its host test is energy, and the masses move no lineage
//!   in or out of it.
//!
//! These are role relations, read off each preset's resolved config; no mass or ratio is
//! pinned.

use cubarium_voxel_fauna::{FaunaConfig, Food, Founder, FounderPhysiology};
use cubarium_voxel_sim::params::{Layers, Params};

/// This crate's directory: the running checkout's when cargo set `CARGO_MANIFEST_DIR` at
/// run time (`cargo test`, `cargo nextest`, `cargo run`), else the one it was built in. A
/// test binary cargo did not rebuild keeps the baked path of an older checkout, which may
/// be gone.
fn manifest_dir() -> std::path::PathBuf {
    std::env::var_os("CARGO_MANIFEST_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")))
}

const PRESETS: [&str; 9] = [
    "config/desktop/terrarium-d72.toml",
    "config/desktop/terrarium-d96.toml",
    "config/desktop/terrarium.toml",
    "config/desktop/terrarium-wide.toml",
    "config/desktop/voxel.toml",
    "config/tachyon/voxel.toml",
    "config/voidrunner/terrarium-d72.toml",
    "config/voidrunner/terrarium-d96.toml",
    "config/voidrunner/terrarium.toml",
];

fn resolved(path: &str) -> Params {
    let full = format!("{}/../../{path}", manifest_dir().display());
    let text = std::fs::read_to_string(&full).unwrap_or_else(|e| panic!("{full}: {e}"));
    let file: toml::Table = text.parse().unwrap_or_else(|e| panic!("{path}: {e}"));
    Params::resolve(&Layers { file: Some(file), ..Layers::default() })
        .unwrap_or_else(|e| panic!("{path}: {e}"))
}

/// A full-grown `hunter`'s reach (alone, or summed over `n` packmates): the largest prey
/// size its window admits (`predation::is_prey_of` on physical sizes).
fn reach(fauna: &FaunaConfig, hunter: Founder, n: f64) -> f64 {
    let p = fauna.founder(hunter);
    let h = p.hunter.as_ref().unwrap_or_else(|| panic!("{hunter:?} hunts"));
    h.prey_max_ratio * n * p.size(p.core.body_max)
}

/// The size a full-grown body of `prey` counts as in a hunter's window
/// (`predation::window_size`: a grown body's size times its lineage's adult factor).
fn grown(fauna: &FaunaConfig, prey: Founder) -> f64 {
    let p = fauna.founder(prey);
    p.size(p.core.body_max) * p.adult_size_window_factor.max(1.0)
}

/// The size an adult (just at `birth_body`) of `prey` counts as.
fn adult(fauna: &FaunaConfig, prey: Founder) -> f64 {
    let p = fauna.founder(prey);
    p.size(p.core.birth_body) * p.adult_size_window_factor.max(1.0)
}

/// The size a newborn (`body_min`, a juvenile) of `prey` counts as.
fn newborn(fauna: &FaunaConfig, prey: Founder) -> f64 {
    let p = fauna.founder(prey);
    p.size(p.core.body_min)
}

#[test]
fn every_shipped_preset_loads_and_keeps_the_predation_windows() {
    for path in PRESETS {
        let fauna = resolved(path).fauna;
        let vh = reach(&fauna, Founder::Chorister, 1.0);
        assert!(vh >= adult(&fauna, Founder::Browser), "{path}: a lone Veilhound takes an adult frondgrazer");
        assert!(vh >= grown(&fauna, Founder::Browser), "{path}: and a grown one");
        assert!(vh < grown(&fauna, Founder::Loftstrider), "{path}: a lone Veilhound does not take a grown loftstrider");
        assert!(
            reach(&fauna, Founder::Chorister, 3.0) >= grown(&fauna, Founder::Loftstrider),
            "{path}: a pack of three does"
        );
        assert!(vh < adult(&fauna, Founder::Lanternjaw), "{path}: a grown lanternjaw is out of a lone Veilhound's window");
        let lj = reach(&fauna, Founder::Lanternjaw, 1.0);
        assert!(lj >= newborn(&fauna, Founder::Browser), "{path}: a grown lanternjaw takes frondgrazer juveniles");
        for prey in [Founder::Capgnawer, Founder::Bellwing] {
            assert!(lj >= grown(&fauna, prey), "{path}: a grown lanternjaw takes a grown {prey:?}");
        }
        let sp = reach(&fauna, Founder::Seedporter, 1.0);
        for prey in [Founder::Blind, Founder::Bellwing] {
            assert!(sp >= grown(&fauna, prey), "{path}: a grown seedporter takes a grown {prey:?}");
        }
    }
}

/// `fauna` with every lineage rebuilt at the lanternjaw's mass: main's relation, where
/// every lineage shared one `mass_scale`.
fn at_one_mass(fauna: &FaunaConfig) -> FaunaConfig {
    let mut one = fauna.clone();
    let m = fauna.founder(Founder::Lanternjaw).mass_scale;
    for f in Founder::ALL {
        let p: &mut FounderPhysiology = &mut one.founders[f.index()];
        let k = m / p.mass_scale;
        p.scale_mass(k);
    }
    one
}

/// Whether a grown `host` bears a lanternjaw rider at `share` of the way from a hatchling
/// (`body_min`, 0) to its drop-off size (`parasite_detach_body_fraction` x `body_max`, 1).
fn bears(fauna: &FaunaConfig, host: Founder, share: f64) -> bool {
    let lj = &fauna.founder(Founder::Lanternjaw).core;
    let line = fauna.parasite_detach_body_fraction * lj.body_max;
    let rider = lj.body_min + share * (line - lj.body_min);
    cubarium_voxel_fauna::host_bears(fauna, rider, fauna.founder(host).core.body_max)
}

#[test]
fn a_lanternjaw_larvas_hosts_are_the_lineages_that_host_it_at_one_mass() {
    for path in PRESETS {
        let fauna = resolved(path).fauna;
        let one = at_one_mass(&fauna);
        // COLONY C1: an anchored colony is no host at any mass (`step::bearing_host`).
        // RS-SEAMS: the rimling is counted (never a body, so never a host), and the skewgaze
        // never had a one-mass form: it is built at its own measured weight (24 g dry,
        // `SKEWGAZE_MASS_RATIO`), so main's shared-scale relation says nothing about it.
        for host in Founder::ALL.into_iter().filter(|&f| {
            f != Founder::Lanternjaw && f != Founder::Colony && f != Founder::Skewgaze && !FounderPhysiology::frozen(f).counted()
        }) {
            for share in [0.0, 0.5, 1.0] {
                assert_eq!(
                    bears(&fauna, host, share),
                    bears(&one, host, share),
                    "{path}: a grown {host:?} bears a rider {share} of the way to drop-off as at one mass"
                );
            }
        }
    }
}

/// Every lineage of every preset digests at a gut ceiling (`yield · k / τ` of its first
/// diet food, over its maintenance) that is the same multiple of upkeep at whatever mass
/// it was built: the ceiling is per unit body on both sides.
#[test]
fn a_presets_gut_ceiling_over_upkeep_does_not_depend_on_its_mass() {
    let ceiling = |fauna: &FaunaConfig, f: Founder| {
        let p = fauna.founder(f);
        let food = p.diet.foods().next().expect("a diet");
        p.yield_for(food) * p.gut.stomach_k / p.gut.digestion_s[food.index()] / p.core.maintenance_per_s
    };
    for path in PRESETS {
        let fauna = resolved(path).fauna;
        for f in Founder::ALL {
            let mut heavy = fauna.clone();
            heavy.founders[f.index()].scale_mass(7.0);
            let (a, b) = (ceiling(&fauna, f), ceiling(&heavy, f));
            assert!((a - b).abs() <= 1e-12 * a.abs(), "{path} {f:?}: {a} against {b}");
            assert!(heavy.founder(f).core.body_max > fauna.founder(f).core.body_max, "{path} {f:?}: heavier");
        }
    }
}

/// **SP-PROTEIN: a preset that sets a lineage's digestion time sets it for every food the
/// lineage eats.** A food left out keeps the code's default beside the preset's rescaled
/// times (the seedporter's larvae, added after GUT-MASS rescaled the rest, digested at the
/// default 60 s beside 386 s for every other food). No time or ratio is asserted, only that
/// none of a lineage's foods is left out.
#[test]
fn a_preset_that_sets_a_lineages_digestion_sets_it_for_every_food_it_eats() {
    for path in PRESETS {
        let full = format!("{}/../../{path}", manifest_dir().display());
        let text = std::fs::read_to_string(&full).unwrap_or_else(|e| panic!("{full}: {e}"));
        let file: toml::Table = text.parse().unwrap_or_else(|e| panic!("{path}: {e}"));
        let fauna = resolved(path).fauna;
        let Some(founders) = file.get("fauna").and_then(|f| f.get("founders")).and_then(|f| f.as_table()) else {
            continue;
        };
        for (name, section) in founders {
            let Some(set) = section.get("gut").and_then(|g| g.get("digestion_s")).and_then(|d| d.as_table()) else {
                continue;
            };
            let founder = *Founder::ALL.iter().find(|f| f.name() == name).unwrap_or_else(|| panic!("{path}: no lineage is called {name}"));
            let diet = fauna.founder(founder).eating_diet();
            for food in Food::ALL.into_iter().filter(|&food| diet.eats(food)) {
                assert!(set.contains_key(food.name()), "{path}: {name} sets digestion_s for some foods but not for {}, which it eats", food.name());
            }
        }
    }
}

/// The seven absolute quantities a lineage's mass scale carries
/// ([`cubarium_voxel_fauna::SpeciesConfig::scale_mass`]), by their registry names.
fn mass_scaled(c: &cubarium_voxel_fauna::SpeciesConfig) -> [(&'static str, f64); 7] {
    [
        ("body_max", c.body_max),
        ("body_min", c.body_min),
        ("birth_body", c.birth_body),
        ("birth_cost", c.birth_cost),
        ("reproduction.surplus_floor", c.reproduction.surplus_floor),
        ("reproduction.egg_organic", c.reproduction.egg_organic),
        ("growth_max_per_s", c.growth_max_per_s),
    ]
}

/// Whether the preset's own TOML sets `path` (dotted, under the file's root tables).
fn sets(file: &toml::Table, path: &str) -> bool {
    let mut parts = path.split('.').peekable();
    let mut table = file;
    // Keys may be written dotted (`core.body_max = …` under `[fauna.founders.x]`) or as
    // nested tables; either way the parsed TOML is nested.
    while let Some(part) = parts.next() {
        match table.get(part) {
            Some(toml::Value::Table(t)) if parts.peek().is_some() => table = t,
            Some(_) if parts.peek().is_none() => return true,
            _ => return false,
        }
    }
    false
}

/// **MASS-DEFAULT: every shipped preset builds its animals on the code's default bodies.**
/// GUT-MASS shipped only as preset lines, so the code default (what the brain's manifest
/// and the training worlds read) was a different animal from the shipped one. Each preset's
/// resolved `mass_scale` and GUT-MASS gut (bite and digestion times) are the code
/// default's, and so is each of the seven mass-scaled quantities, unless the preset sets
/// that quantity itself (an ecology number of its own, on top of the mass). The
/// placeholder species follows the frondgrazer's mass. No value is pinned.
#[test]
fn every_shipped_preset_has_the_code_default_bodies() {
    let code = FaunaConfig::default();
    let mut wrong = Vec::new();
    for path in PRESETS {
        let full = format!("{}/../../{path}", manifest_dir().display());
        let text = std::fs::read_to_string(&full).unwrap_or_else(|e| panic!("{full}: {e}"));
        let file: toml::Table = text.parse().unwrap_or_else(|e| panic!("{path}: {e}"));
        let fauna = resolved(path).fauna;
        for f in Founder::ALL {
            let (p, d) = (fauna.founder(f), code.founder(f));
            let name = f.name();
            if p.mass_scale != d.mass_scale {
                wrong.push(format!("{path} {name}: mass_scale {} against the code's {}", p.mass_scale, d.mass_scale));
            }
            if p.gut.bite_per_body_s != d.gut.bite_per_body_s {
                wrong.push(format!(
                    "{path} {name}: gut.bite_per_body_s {} against the code's {}",
                    p.gut.bite_per_body_s, d.gut.bite_per_body_s
                ));
            }
            for food in Food::ALL {
                let (a, b) = (p.gut.digestion_s[food.index()], d.gut.digestion_s[food.index()]);
                if a != b {
                    wrong.push(format!("{path} {name}: gut.digestion_s.{} {a} against the code's {b}", food.name()));
                }
            }
            for ((q, a), (_, b)) in mass_scaled(&p.core).into_iter().zip(mass_scaled(&d.core)) {
                if a != b && !sets(&file, &format!("fauna.founders.{name}.core.{q}")) {
                    wrong.push(format!("{path} {name}: core.{q} {a} against the code's {b}"));
                }
            }
        }
        for ((q, a), (_, b)) in mass_scaled(&fauna.frondgrazer).into_iter().zip(mass_scaled(&code.frondgrazer)) {
            if a != b {
                wrong.push(format!("{path} placeholder species: {q} {a} against the code's {b}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{} fields differ from the code's default bodies:\n{}", wrong.len(), wrong.join("\n"));
}

/// At the last viable dusk the dormant parcel still pays for the young's structure.
#[test]
fn a_dormant_lanternjaw_egg_covers_the_whole_viability_spread() {
    use cubarium_voxel_fauna::DT;
    let covers = |label: &str, fauna: &FaunaConfig| {
        let core = &fauna.founder(Founder::Lanternjaw).core;
        let p = &fauna.predation;
        let ticks = (p.egg_viability_median_s * p.egg_viability_spread / DT).ceil();
        let remaining = core.reproduction.egg_organic * (1.0 - DT * p.egg_upkeep_per_s).powf(ticks);
        assert!(remaining >= core.body_min, "{label}: {remaining} left for {} structure", core.body_min);
    };
    covers("code defaults", &FaunaConfig::default());
    for path in PRESETS.into_iter().chain(["config/desktop/terrarium-512.toml"]) {
        covers(path, &resolved(path).fauna);
    }
}

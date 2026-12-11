//! The animal layer's parameter table (`fauna.*`, package R1): one row per numeric field of
//! [`crate::FaunaConfig`], mounted where its struct sits — the placeholder species
//! (`fauna.frondgrazer`) and each founder's core (`fauna.founders.<lineage>.core`) carry
//! the same [`crate::SpeciesConfig`] rows. Units, grades, provenance and search ranges are
//! the audit's `parameters.tsv` where it has a row; P1's predation numbers have none and
//! are `placeholder`. The generic code is [`cubarium_voxel::registry`].

use cubarium_voxel::registry::{Alias, Group, GroupKind, Range, Registry, Row, Tie};

use crate::{BirthMode, FaunaConfig, Food, Founder, SpeciesConfig};

/// The animal layer's table.
pub fn registry() -> &'static Registry {
    static TABLE: std::sync::OnceLock<Registry> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| {
        let founders: Vec<&'static str> = Founder::ALL.iter().map(|f| f.name()).collect();
        let foods: Vec<&'static str> = Food::ALL.iter().map(|f| f.name()).collect();
        Registry::new(
            "fauna",
            rows(),
            vec![
                Alias { pattern: "fauna.founders".into(), names: founders.clone() },
                Alias { pattern: "fauna.founders.*.yield_by_food".into(), names: foods.clone() },
                Alias { pattern: "fauna.founders.*.protein_digestibility".into(), names: foods.clone() },
                Alias { pattern: "fauna.founders.*.gut.digestion_s".into(), names: foods },
                Alias { pattern: "fauna.founders.*.hunter.prey".into(), names: founders.clone() },
                Alias { pattern: "fauna.founders.*.hunter.prey_weight".into(), names: founders.clone() },
                Alias { pattern: "fauna.founders.*.hunter.prey_juveniles_only".into(), names: founders.clone() },
                Alias { pattern: "fauna.founders.*.hunter.prey_ashore_only".into(), names: founders },
                Alias { pattern: "fauna.founders.*.calls.loudness".into(), names: vec!["first", "second"] },
                Alias { pattern: "fauna.founders.*.calls.cooldown_s".into(), names: vec!["first", "second"] },
                Alias { pattern: "fauna.founders.*.calls.trigger_m".into(), names: vec!["first", "second"] },
                Alias { pattern: "fauna.founders.*.calls.heed_s".into(), names: vec!["first", "second"] },
                Alias { pattern: "fauna.founders.*.calls.stranger_delay_s".into(), names: vec!["first", "second"] },
                Alias { pattern: "fauna.founders.*.young.excursion_per_h".into(), names: vec!["start", "independence"] },
                Alias { pattern: "fauna.founders.*.young.lost_s".into(), names: vec!["start", "independence"] },
            ],
            Vec::new(),
        )
        .with_ties(ties())
        .with_groups(groups())
    })
}

/// The seven absolute quantities a body's org-unit mass scale carries
/// ([`crate::SpeciesConfig::scale_mass`]), relative to a `SpeciesConfig`. Not
/// `bite_half_stock`: it is in the food's stock units, and the food is not scaled.
pub const MASS_SCALED: [&str; 7] = [
    "body_max",
    "body_min",
    "birth_body",
    "birth_cost",
    "reproduction.surplus_floor",
    "reproduction.egg_organic",
    "growth_max_per_s",
];

/// The animal layer's `derive()` (registry §4): the fields that follow others by ratio
/// when a genome moves the others.
/// - Walking is priced against upkeep (audit §8.1): `motor_respiration_per_s =
///   motor_factor × maintenance_per_s`, the factor today's ratio.
/// - The bite is not tied: the minimal gut's `gut.bite_per_body_s` is its own number, per
///   unit of body, so the mass scale does not carry it either.
/// - The seven absolute quantities follow the lineage's mass scale (audit §1.4); the bite's
///   half-saturation and taste reference, in food units, do not.
/// - The placeholder species is the browser's body: its mass and lifespan follow the
///   browser's.
pub fn ties() -> Vec<Tie> {
    let mut t = vec![
        Tie::new(
            "motor_follows_upkeep",
            "fauna.founders.*.motor_respiration_per_s",
            "fauna.founders.*.core.maintenance_per_s",
        ),
    ];
    for q in MASS_SCALED {
        t.push(Tie::new("mass", format!("fauna.founders.*.core.{q}"), "fauna.founders.*.mass_scale"));
        t.push(Tie::new(
            "placeholder_mass",
            format!("fauna.frondgrazer.{q}"),
            "fauna.founders.frondgrazer.mass_scale",
        ));
    }
    t.push(Tie::new(
        "placeholder_lifespan",
        "fauna.frondgrazer.lifespan_median_s",
        "fauna.founders.frondgrazer.core.lifespan_median_s",
    ));
    t
}

/// The animal layer's share of the biological clock (`K_bio`, registry decision 2):
/// `@bio_rate` runs faster with it, `@bio_time` shorter. Derived fields are left out —
/// they follow their bases.
fn groups() -> Vec<Group> {
    let core = |q: &str| format!("fauna.founders.*.core.{q}");
    vec![
        Group {
            name: "bio_rate",
            kind: GroupKind::Paths(vec![
                core("maintenance_per_s"),
                core("growth_max_per_s"),
                "fauna.predation.wound_heal_per_s".into(),
                "fauna.predation.egg_upkeep_per_s".into(),
            ]),
        },
        Group {
            name: "bio_time",
            kind: GroupKind::Paths(vec![
                core("lifespan_median_s"),
                core("reproduction.surplus_hold_s"),
                core("reproduction.gestation_s"),
                core("reproduction.birth_interval_s"),
                core("reproduction.incubation_s"),
                "fauna.predation.egg_viability_median_s".into(),
            ]),
        },
    ]
}

fn r(path: &str, unit: &'static str, range: Range, what: &'static str) -> Row {
    Row::new(path.to_string(), unit, range, what)
}

/// [`SpeciesConfig`]'s rows, relative to where it is mounted.
fn species_rows() -> Vec<Row> {
    let nonneg = Range::nonneg();
    vec![
        r("maintenance_per_s", "org-units/s per unit body", nonneg, "basal upkeep, paid from reserve then body: daily need f / 7200 s")
            .search(5e-7, 4e-3).log().grade("B"),
        r("bite_half_stock", "org-units at the mouth", nonneg, "K: a bite is want * E / (E + K)")
            .search(1e-4, 5e-2).log().grade("C").prov("tuned"),
        r("n_tissue", "mineral per org-unit", nonneg, "tissue stoichiometry: a bite builds at most mineral / n_tissue")
            .search(0.01, 0.12).log().grade("A"),
        r("body_max", "org-units", nonneg, "adult structure").grade("D"),
        r("growth_max_per_s", "org-units/s", nonneg, "fastest structure grows from the reserve")
            // Includes shipped mass-scaled ceilings and cotrain's x4 maturity box.
            .search(1e-6, 1e-2).log().grade("B").prov("derived"),
        r("growth_reserve_floor", "fraction of reserve cap", Range::closed(0.0, 1.0), "a young body's (under birth_body) reserve buffer held back from growth; its rate rises from zero here to full at capacity; overlaps brood")
            .search(0.0, 1.0).grade("D"),
        r("body_min", "org-units", Range::positive(), "death threshold, and a newborn's body").evolve().grade("B"),
        r("birth_body", "org-units", nonneg, "structure at which it can pay for a birth").evolve().grade("B"),
        r("birth_cost", "org-units", nonneg, "a gestation's package: the newborn's body_min plus its reserve")
            .evolve().grade("B"),
        r("reserve_cap", "fraction of body", nonneg, "ceiling on new intake into the reserve")
            .search(0.2, 5.0).grade("A"),
        r("fuel_cap", "fraction of body", nonneg, "nitrogen-free fat/sugar capacity; birds carry roughly 10–40% of lean mass as fat")
            .evolve().grade("A").prov("derived"),
        r("n_pool_half_life_s", "s", nonneg, "N-POOL: absorbed N not built into tissue decays to the dung at this half-life; ~3 h amino-acid oxidation on the 7200 s physiological day (Swick & Benevenga 1977; Waterlow 2006)")
            .search(60.0, 10800.0).log().grade("C"),
        r("n_pool_cap", "tissue it funds per unit body", nonneg, "N-POOL: the absorbed-N pool holds at most this x n_tissue x body; free amino acids ~1 % of body protein plus labile protein a few % (Waterlow 2006)")
            .search(0.005, 0.2).log().grade("C"),
        r("drown_depth_m", "m", nonneg, "standing water that kills the heuristic body and a clutch").grade("D"),
        r("energy_density", "energy per org-unit", nonneg, "energy an introduced animal arrives with").grade("N"),
        r("lifespan_median_s", "s", nonneg, "median lifespan (0: none)")
            .search(3600.0, 172800.0).log().grade("B").prov("derived"),
        r("reproduction.surplus_floor", "org-units above the package", nonneg, "reserve margin above the package that counts as surplus")
            .evolve().grade("C"),
        r("reproduction.surplus_hold_s", "s", nonneg, "the window a surplus is judged over")
            .search(60.0, 3600.0).log().grade("C").prov("derived"),
        r("reproduction.surplus_share", "fraction of the hold", Range::fraction(), "share of the hold spent in surplus before breeding")
            .prov("decision"),
        r("reproduction.gestation_s", "s", nonneg, "a gestation's length").search(60.0, 36000.0).log().grade("D"),
        r("reproduction.young_per_birth", "young", nonneg, "young per live birth for a non-pack lineage; seedporter 2 (marmosets usually bear twins)")
            .evolve().grade("B").prov("decision"),
        r("reproduction.gestation_loss_fraction", "fraction", Range::fraction(), "organic respired when a gestation fails")
            .search(0.0, 1.0).grade("C"),
        r("reproduction.birth_interval_s", "s", nonneg, "refractory after a birth or a laying")
            .search(300.0, 10000.0).log().grade("B").prov("derived"),
        r("reproduction.clutch_size", "eggs", nonneg, "eggs per clutch (an egg-layer's at least 1)")
            .evolve().grade("D").prov("derived"),
        r("reproduction.egg_organic", "org-units per egg", nonneg, "one egg; at least the lineage's body_min")
            .evolve().grade("D"),
        r("reproduction.litter_min", "organic units", nonneg, "litter an egg-layer's face must hold (more than this) for it to lay")
            .search(0.0, 0.2),
        r("reproduction.incubation_s", "s", nonneg, "a clutch incubates this long").search(60.0, 6000.0).log().grade("B"),
        r("reproduction.clutch_max", "eggs", nonneg, "clutch from surplus: most eggs a clutch holds, sized at laying from the reserve above the floor (0: the fixed clutch_size)")
            .search(0.0, 8.0),
        r("reproduction.nest_radius_m", "m", nonneg, "nest-site brake: radius an egg-layer counts its own lineage (bodies and unhatched eggs) in (0 off)")
            .search(0.25, 3.0),
        r("reproduction.nest_crowd_max", "bodies and eggs", nonneg, "nest-site brake: more of its own lineage than this within the radius refuses a clutch")
            .search(1.0, 30.0),
        r("reproduction.nest_retry_s", "s", nonneg, "a refused layer (nest site, body ceiling) waits this long before trying again")
            .search(5.0, 600.0).log(),
        r("reproduction.nest_seek", "switch", Range::fraction(), "SHREDDER-NEST: refused by a crowded nest, it walks to the nearest free egg face within nest_seek_m and lays there (false: it waits out its retry where it is)").optional(),
        r("reproduction.nest_seek_m", "m", nonneg, "SHREDDER-NEST: how far a refused layer looks for an uncrowded egg face (level distance, within one step of its height)")
            .search(0.5, 8.0),
        r("reproduction.nest_seek_give_up_s", "s", nonneg, "SHREDDER-NEST: a walk off a crowded nest (or a vine nester's flight to a nest face) not ended by a clutch is given up after this; the body then waits out its retry")
            .search(10.0, 600.0).log(),
        r("reproduction.nest_shun_s", "s", nonneg, "STILL-REST-4: a vine nester's nest goal (vine face or larva crown) whose flight it gave up is passed over by its nest search this long (0: never)")
            .search(60.0, 3600.0).log(),
        r("reproduction.clutch_hold_max_s", "s", nonneg, "clutch from surplus: longest a ready layer waits for a full clutch_max before laying what it can (0 lays at once)")
            .search(0.0, 7200.0),
        r("reproduction.egg_fungus_radius_m", "m", nonneg, "fungal egg site: an egg goes within this of a fungus holding cap tissue (0: its own face)")
            .search(0.0, 2.0),
        r("reproduction.brood_share", "fraction of net income", Range::fraction(), "the brood (1 - kappa): share of a mature egg-layer's net income earmarked for its next full clutch; growth draws only above it, hunger ignores it (0 off)")
            .search(0.0, 1.0),
        r("reproduction.litters_per_year", "conceptions per year", nonneg, "breeding season: at most this many conceptions (gestations opened or clutches laid) per biological year, a pack's counted per pack (0: no season)"),
        r("reproduction.breeding_phase", "year phase", Range::fraction(), "breeding season: biological-year phase the calendar window opens at (fallback when breeding_after_dry_days > 0 with dry seasons off)"),
        r("reproduction.breeding_window", "share of the year", nonneg, "breeding season: the calendar window's width (1 or more: the whole year)"),
        r("reproduction.breeding_after_dry_days", "world days", nonneg, "breeding season: world days after a Core dry season ends during which conception opens, still capped by litters_per_year per biological year (0: use biological-year calendar window)"),
        r("reproduction.gestation_upkeep_factor", "x basal upkeep", nonneg, "pregnancy: a gestating body's basal upkeep is multiplied by this (1: no raise)"),
    ]
}

/// [`crate::FounderPhysiology`]'s own rows, relative to `fauna.founders.<lineage>`.
fn founder_rows() -> Vec<Row> {
    let nonneg = Range::nonneg();
    let fraction = Range::fraction();
    vec![
        r("fruit_bite_half_stock", "org-units at the mouth", nonneg, "fruit-only K override; absent uses core.bite_half_stock, other foods retain core K").optional().prov("derived"),
        r("give_up_fraction", "fraction of the fill rate", nonneg, "lineage override of teachers.give_up_fraction; absent inherits, zero disables giving up").optional().prov("derived"),
        r("heal_cost", "organic per wound per body", nonneg, "CARE-COSTS: lineage override of predation.heal_cost (absent inherits); +30 % of its own awake upkeep at full healing speed").optional().prov("derived"),
        r("give_up_vs_memory", "factor", nonneg, "LS-ROAM: a still-feeding body also gives the patch up when its trailing offer falls under this times its own remembered intake while foraging (1: the marginal value theorem's rule; 0 off)"),
        r("foliage_handling", "fraction of the gut's full bite", fraction, "LS-BROWSE: share of gut.bite_per_body_s its mouth picks of a stand's foliage (leaves are picked, not gulped): eating takes longer, the gut's k, tau, yield and so the daily offtake stay (1: the gut's own bite; the loftstrider presets set it)")
            .search(0.1, 1.0),
        r("strip_exponent", "exponent", nonneg, "LS-BROWSE: a foliage bite x share^this, share = edible foliage of the layers the mouth reaches over their edible foliage when the stand is full (its own alpha x wood): easy leaves first, so a stripped tree's bites shrink and the leave rule moves the body on (0 off; the loftstrider presets set it)")
            .search(0.0, 4.0),
        // LARVA (design/larva-nuts-plan-2026-10-12.md §3-§4): the larva field's table (the bellwing's).
        r("larva_bite_half_stock", "org-units of visible larvae", nonneg, "larva-only K override for a larva eater's bite; absent uses core.bite_half_stock").optional().prov("decision"),
        r("larva_sight_m", "m", nonneg, "LARVA: a host's hatched larvae are seen within this (close visual search; 0 never looks for larvae)").prov("decision"),
        r("larva.vaulttree_share", "chance", fraction, "LARVA: a clutch goes to a crowned vaulttree with this chance, else a latticevine; between 0 and 1 a clutch with no host of its kind in range goes to the other kind, at 0 or 1 it is held (his split 0.5; 1.0 for now, BW-OUTBREAK 2026-10-27, until vines pay for being eaten)").optional().prov("decision"),
        r("larva.period_s", "s", Range::positive(), "LARVA: hatch to emergence size at full food (today's hatch-to-adult median, 4 h)").optional().log().prov("decision"),
        r("larva.death_per_s", "1/s", nonneg, "LARVA: background larval death rate (disease, the parasitoids no body plays); 0.3/h with the tree-guard colonies on (COLONY C2, the default: they carry the rest); 0.55/h, set so emergence matched the adults of its day, for a colony-off run; 0.1/h in BW-CYCLE's steady setting, crowding carrying the rest").optional().log(),
        r("larva.crowd_death_per_s", "1/s", nonneg, "BW-CYCLE: the death rate disease and parasitoids add when the lineage's larvae stand at crowd_per_m2 over the floor, linear in density (enemies' toll rises with larval density: Varley & Gradwell 1968); the term that holds larval and adult numbers").optional().log(),
        r("larva.crowd_per_m2", "larvae/m2 of floor", nonneg, "BW-CYCLE: the larval density (eggs included, per m2 of world width x depth) at which crowding adds crowd_death_per_s; 0 off (the default: Wrysk 2026-10-16, a switch to hold bellwings steady in unrelated runs; steady setting 0.5 with death_per_s 0.1/h)").optional().log(),
        r("larva.emerge_body_fraction", "x body_max", Range::positive(), "LARVA: an adult emerges at this body (adult insects do not grow)").optional().prov("decision"),
        r("larva.emerge_reserve_fraction", "x emerged body", nonneg, "LARVA: an emerging adult's reserve (a moth's fat body); the larva grows to body x (1 + this)").optional(),
        r("larva.foliage_yield", "fraction", fraction, "LARVA: tissue built per unit of leaf at most (caterpillar ECI 0.1-0.2); the leaf's mineral may bind lower").optional(),
        r("larva.cohorts_max", "cohorts", nonneg, "LARVA: cohorts a host holds; a new clutch merges the two oldest").optional(),
        r("larva.visible_count", "larvae", nonneg, "LARVA: a host is food in sight with at least this many hatched larvae").optional(),
        r("larva.step_s", "s", Range::positive(), "LARVA: the field's clock (deaths, growth, emergence run this often)").optional(),
        r("larva.lay_reach_m", "m", nonneg, "LARVA: a layer lays at a vaulttree within this of its crown's disc and band").optional(),
        r("larva.founding_emerge_per_h", "adults/h", nonneg, "LARVA: founding cohorts are sized for this many adults emerging an hour").optional(),
        r("larva.founding_hosts", "hosts", nonneg, "LARVA: the this many hosts offering the most leaf now take the founding cohorts, each in proportion to its leaf").optional(),
        r("larva.starve_s", "s", nonneg, "LARVA-FIX: a hatched larva whose leaf does not pay its upkeep this long dies (early-instar caterpillars die in ~1-3 days unfed of a 2-4-week larval period; recalled)").optional(),
        r("larva.cover_full", "share", fraction, "BW-COVER (Wrysk 2026-11-04): the share of a full crown's larvae (eggs included) no searching eater finds; every larva eater (seedporter, colony, browser) finds only the rest; background loss untouched; vines carry none; 0.7 a plausible start, not measured").optional(),
        r("larva.cover_shape", "exponent", Range::positive(), "BW-COVER: cover = cover_full x fullness^this, fullness a crown's foliage over alpha x W; 2 thins cover faster than leaf (half a crown hides a quarter), 1 linear").optional(),
        r("larva.lay_least_loaded", "switch", fraction, "ECO-BW (Wrysk 2026-11-30, spread clutches to unused leafy crowns): a layer takes the crown in her nest search with the fewest larvae (eggs included) per unit of edible leaf, the nearest among equals, and lays where she is only at that crown; no cap, with every crown loaded she lays on the least loaded (false: the nearest crown)").optional().prov("decision"),
        r("larva.any_leafy_host", "switch", fraction, "RS-RIMLING (Wrysk 2026-12-03, any leaf will do): the young live on every photosynthetic stand with edible leaf (not the glowcap), on latticevines, and on ground-cover patches in field mode (false: crowned vaulttrees and vines only; the colony's anchor stays the crowned vaulttree)").optional().prov("decision"),
        r("larva.vine_reach_m", "m", nonneg, "RS-RIMLING (a mouth never feeds across the map): a vine host's young feed only on its leafy faces within this of their anchor face, the anchor following the leafiest (0: the whole vine, in proportion to each face's leaf)").optional(),
        r("larva.field_patch_m", "m", nonneg, "RS-RIMLING: the side (and height band) of a ground-cover patch host in field mode, one host per patch and cover species (0: no field hosts)").optional(),
        r("larva.lay_feed_first", "switch", fraction, "ECO-BW (Wrysk 2026-11-30, let starving bellwings feed before a laying trip; with no food in reach she searches; full of eggs she may lay before eating): a layer whose emergency latch is on (starving: on at wake_hunger, off below emergency_clear_hunger) and who is not full of eggs (what she holds for eggs, her brood or with no brood her reserve, short of her full clutch plus the floor) flies to no host she is not at; her own steering feeds her or searches and the flight waits; at a host she is at she still lays; adds no threshold of its own (false: she flies whatever her reserve)").optional().prov("decision"),
        r("dispersal.group_max", "bodies", nonneg, "closed-world dispersal: a transitioning young leaves when its pack or herd's established members plus itself exceed this; dependent young never count, and at adult only grown members (body at or past birth_body) count (VH-STAY)"),
        r("dispersal.enabled", "switch", fraction, "closed-world dispersal switch (false by default; true enables it)").optional(),
        r("dispersal.at", "transition", nonneg, "closed-world dispersal transition: adult (breeding size) or independent (pack pup age)").optional(),
        r("motor_respiration_per_s", "org-units/s per unit body at full cruise", nonneg, "paid motion")
            .search(2e-5, 1e-2).log().grade("B"),
        r("step_up_m", "m", nonneg, "tallest riser stepped (rounded down to voxels)")
            .search(0.1, 1.5).digest().grade("B").prov("measured"),
        r("step_down_m", "m", nonneg, "deepest drop stepped").evolve().digest().grade("C").prov("measured"),
        r("wall_climb_cost_factor", "x walking cost", nonneg, "motor cost of a second on a wall").prov("derived"),
        r("climb_speed_fraction", "x cruise", Range::positive(), "pace of a wall climb, a fraction of the cruise")
            .search(0.1, 1.0).grade("B").prov("decision"),
        r("cruise_body_lengths_per_s", "body lengths/s", Range::positive(), "full-forward pace (cruise = this x adult length)")
            .search(0.3, 3.0).digest().grade("A").prov("decision"),
        r("yaw_cap_rad_per_s", "rad/s", Range::positive(), "the turn rate of full turn effort")
            .search(1.0, 10.0).digest().grade("B"),
        r("wade_height_fraction", "x current height", nonneg, "deepest water walked into").search(0.0, 1.0).digest().grade("B"),
        r("drown_height_fraction", "x current height", nonneg, "water deeper than this is over it").digest().grade("A").prov("decision"),
        r("drown_after_s", "s", nonneg, "continuous time under water before it drowns")
            .search(10.0, 36000.0).log().digest(),
        r("adult_length_m", "m", Range::positive(), "adult body length (cruise is 1 BL/s)")
            .evolve().digest().grade("N").prov("decision"),
        r("adult_width_m", "m", Range::positive(), "adult body width").evolve().digest().grade("N").prov("decision"),
        r("adult_height_m", "m", Range::positive(), "adult body height").evolve().digest().grade("N").prov("decision"),
        r("eye_height_fraction", "x body height", nonneg, "the eye over the standing surface").digest(),
        r("mouth_ceiling_fraction", "x body height", nonneg, "the mouth band's ceiling")
            .search(0.3, 2.5).digest(),
        r("mouth_floor_fraction", "x body height", nonneg, "the mouth band's floor (ground pools are taken whatever it is)")
            .prov("decision"),
        r("bite_spill_fraction", "fraction of a bite", fraction, "share of each bite's withdrawn tissue spilt as litter at the standing face")
            .prov("decision"),
        r("founding_count", "bodies (clutches, packs or counted heads)", nonneg, "how many a fresh world founds or puts on the arrival roster (0: leave out)")
            .prov("decision"),
        r("arrival_group", "bodies (clutches, packs or counted heads)", nonneg, "arrival by capacity: the smallest viable group, what readiness tests and the fewest that arrive (arrival.fill brings up to the founding count when the supply carries them), in founding_count's units (a pack lineage's unit is one group of pack.arrival_size adults), never scaled by land (0: the founding count the world would have placed)")
            .prov("decision"),
        r("arrival_effort", "fraction of cruise motor", nonneg, "arrival by capacity: the movement an awake body is costed at before any body exists (the pyramid tool's effort); the Veilhound's reproduces its measured spend")
            .prov("measured"),
        r("founding_together", "switch", fraction, "AtFood bodies share one walkable region; a giraffe herd or family shares a range")
            .optional().prov("decision"),
        r("founding_min_region_faces", "walkable faces", nonneg, "minimum AtFood founding region size; a home range must be big enough to live in")
            .prov("decision"),
        r("water_margin_m", "m", nonneg, "an aquatic body's step needs standing water within this of its destination face")
            .prov("decision"),
        // The amphibious table (`Amphibious`, AMPHIBIOUS-SNAIL): the ripple-snail's only,
        // optional on the others. `on_land` is a switch: no row.
        r("amphibious.dry_ground_s", "s", Range::positive(), "out of water, its drying clock fills in this on bone-dry ground (pore fill 0), by night in dry weather").optional().log().prov("decision"),
        r("amphibious.wet_ground_s", "s", Range::positive(), "... and in this on saturated ground (pore fill 1, or a film of water)").optional().log().prov("decision"),
        r("amphibious.rehydrate_per_s", "clock fraction/s", nonneg, "the clock falls this fast in water (standing water within water_margin_m)").optional().prov("decision"),
        r("amphibious.step_moisture_min", "pore fill 0..1", fraction, "the least ground moisture a step onto a face out of water needs").optional().prov("decision"),
        r("amphibious.return_fraction", "clock fraction", nonneg, "at night or in rain its heuristic heads for water past this, and it is held to the water-bound rule until it drinks").optional().prov("decision"),
        r("amphibious.day_return_fraction", "clock fraction", nonneg, "... and past this by day in dry weather (the activity bias)").optional().prov("decision"),
        r("amphibious.day_drying_factor", "x", nonneg, "the clock runs this many times as fast while the sun is up").optional().prov("decision"),
        r("amphibious.rain_drying_factor", "x", nonneg, "... and this many times as fast while rain falls (0: no drying in rain)").optional().prov("decision"),
        r("amphibious.lethal_fraction", "clock fraction", Range::positive(), "it dies of desiccation at this (from 1 up it cannot feed)").optional().prov("decision"),
        r("amphibious.water_search_m", "m", nonneg, "how far its water reflex looks for standing water (a world query)").optional(),
        r("amphibious.water_wander_leg_m", "m", nonneg, "held wander leg length when thirsty ashore with no reachable water; repick on arrival or a blocked walk (0: no wander)").optional(),
        r("amphibious.retract_hold_s", "s", nonneg, "a threat seen or felt makes it stop and close for this (0: it flees instead)").optional().prov("decision"),
        r("amphibious.retract_armour", "fraction", fraction, "a hit on it while retracted is reduced by this, on top of its armour").optional().prov("decision"),
        r("amphibious.roam_search_m", "m", nonneg, "at night and in or after rain, not thirsty and not feeding, it walks to the land face with the most film within this, or out of water to the nearest wet land face (0: no roam)").optional(),
        r("amphibious.roam_after_rain_s", "s", nonneg, "the roam hours last this long after rain stops").optional(),
        // SNAIL-LAND: eggs on land (EggSite::Shore) and their risks.
        r("amphibious.egg_water_max_m", "m", nonneg, "shore eggs: the egg face is within this horizontal distance of standing water").optional(),
        r("amphibious.egg_climb_max_m", "m", nonneg, "shore eggs: the egg face stands at most this far above that water's surface").optional(),
        r("amphibious.egg_moisture_min", "pore fill 0..1", fraction, "shore eggs: the least ground moisture of the egg face").optional(),
        r("amphibious.egg_drown_s", "s", nonneg, "shore eggs: an egg under standing water this long without a break dies to the litter").optional().prov("decision"),
        r("amphibious.egg_dry_moisture", "pore fill 0..1", fraction, "shore eggs: an egg on ground drier than this ...").optional().prov("decision"),
        r("amphibious.egg_dry_s", "s", nonneg, "... for this long without a break dies to the litter").optional().prov("decision"),
        // SNAIL-LAND-2: the trip's reach and the giving-up density.
        r("amphibious.egg_search_m", "m", nonneg, "a ready layer looks this far for a shore egg face it can afford whose nest is not crowded").optional(),
        r("amphibious.graze_give_up", "fraction of a site's film capacity", nonneg, "wanting food on a face with less film than this, it walks to a richer face (0: it stays on any film it tastes)").optional(),
        r("amphibious.graze_worth", "fraction of a site's film capacity", nonneg, "... one holding at least this per snail on it (itself counted) ...").optional(),
        r("amphibious.graze_search_m", "m", nonneg, "... within this distance (in water at any hour, out of water in its roam hours)").optional(),
        r("contact_height_fraction", "x body height", nonneg, "the contact receptors' height").digest(),
        r("mouth_reach_length_fraction", "x body length", nonneg, "the mouth's reach ahead of the footprint")
            .evolve().digest(),
        r("yield_by_food.*", "fraction", fraction, "assimilation yield of one food class").search(0.05, 0.99),
        r("protein_digestibility.*", "fraction", fraction, "N-POOL: share of one food class's protein N absorbed into the pool (flesh 0.9, larvae 0.8, foliage 0.65 by Robbins et al. 1987; body.rs PROTEIN_DIGESTIBILITY)")
            .search(0.2, 1.0).grade("B"),
        r("organ_structure_fraction", "fraction of body", Range::closed(0.0, 1.0).open_hi(), "sensor/organ share of structure")
            .grade("N"),
        r("flower_ambush_m", "m", nonneg, "MIMIC: holds an ambush this close to a flower"),
        // `opportunist` (CATCH-SWITCH: the hunter table is the catch's, on with `catch_bellwings`) is a switch: no row.
        // `scavenge_carrion` (its own rules take ground carrion, separate from stored meat) is a switch: no row.
        // `pollen_by_contact` (SEEDPORTER-POLLEN: its body pollinates the vine flowers it touches) is a switch: no row.
        r("catch_ceiling_m", "m above hunter base", nonneg, "MIMIC: highest bellwing base a catch can reach"),
        r("catch_gain_min", "organic units", nonneg, "MIMIC: minimum yield less expected strike upkeep cost"),
        r("catch_foray_m", "m", nonneg, "MIMIC-2: sensed low bellwing cluster search radius; 0 disables forays"),
        r("catch_foray_min", "bodies", nonneg, "MIMIC-2: minimum sensed profitable visitors before a fruit-search detour"),
        r("catch_foray_s", "s", nonneg, "MIMIC-2: maximum catch foray without a reward, before avoiding its patch"),
        r("active_window.before_rise_h", "h on the 24-h day clock", nonneg, "it wakes this long before sunrise on top of its rhythm (LURE: dawn flight)").prov("decision"),
        r("active_window.after_set_h", "h on the 24-h day clock", nonneg, "it stays awake this long after sunset on top of its rhythm (LURE: dusk flight)").prov("decision"),
        // RHYTHMS-CADENCE (`crate::Rhythm`, read while `active` is "Leaning"); `rhythm.shade_is_night` is a switch: no row.
        r("rhythm.day", "chance", fraction, "a leaning's waking chance with the sun up, beyond twilight_h of the horizon"),
        r("rhythm.night", "chance", fraction, "a leaning's waking chance with the sun down, beyond twilight_h of the horizon"),
        r("rhythm.twilight", "chance", fraction, "a leaning's waking chance at sunrise and sunset (above both: a dawn and dusk peak)"),
        r("rhythm.twilight_h", "h on the 24-h day clock", nonneg, "the chance eases from the twilight value to the day or night value over this either side of the horizon"),
        r("rhythm.rest_mean_h", "h on the 24-h day clock", nonneg, "a rest bout's mean length (rests begin at random so the awake share follows the chance; 0: never rests)"),
        r("rhythm.rest_min_h", "h on the 24-h day clock", nonneg, "a rest bout's shortest length (the rest is this plus an exponential draw)"),
        // RHYTHMS-CADENCE stop and go (`crate::Cadence`).
        r("cadence.cycle_s", "s", nonneg, "stop and go: one moving bout and its pause, a pause at a random point in each (0: steady cruise)"),
        r("cadence.pause_min_s", "s", nonneg, "stop and go: a pause's shortest (uniform draw)"),
        r("cadence.pause_max_s", "s", nonneg, "stop and go: a pause's longest"),
        r("cadence.speed_min", "x asked forward", nonneg, "stop and go: a bout's slowest pace (uniform draw)"),
        r("cadence.speed_max", "x asked forward", nonneg, "stop and go: a bout's fastest pace"),
        r("sleep_upkeep", "x basal upkeep", fraction, "upkeep while asleep (and a flyer perched out the rain)").search(0.1, 1.0).prov("decision"),
        r("wake_hunger", "hunger 0..1", fraction, "the emergency latch goes on (awake in any phase) at this reserve hunger").search(0.1, 1.0),
        r("emergency_clear_hunger", "hunger 0..1", fraction, "the emergency latch goes off below this reserve hunger")
            .search(0.0, 0.9).prov("decision"),
        // The minimal gut (`Gut`, design/metabolism-meals-2026-10-02.md repair 2).
        r("gut.stomach_k", "raw org-units per unit current body", nonneg, "k: stomach capacity K = k x body")
            .search(0.002, 1.0).log().prov("decision"),
        r("gut.bite_per_body_s", "raw org-units/s per unit current body", nonneg, "b: a bite's rate at full effort (default 2k / tau)")
            .search(1e-5, 5e-2).log().prov("derived"),
        // GUT-MASS (2026-10-10): the realistic gut (a ceiling of 7x maintenance) slows every
        // lineage's digestion 3-6x, the Veilhound's carrion to about 1,300 s; the search
        // interval reaches 10,000 s so the gut genes' boxes fit around it.
        r("gut.digestion_s.*", "s", Range::positive(), "tau: a food class's pool empties at S / tau into the reserve's room")
            .search(5.0, 10000.0).log().prov("decision"),
        r("gut.s0", "fraction of K", fraction, "appetite floor: a fed body wants food at S <= s0 K")
            .search(0.0, 0.8).prov("decision"),
        r("gut.full_tolerance", "fraction of K", Range::closed(0.0, 1.0).open_lo(), "the eating latch goes off at S >= this x K")
            .prov("decision"),
        r("gut.refill_gap", "fraction of K", fraction, "s_start is capped at full_tolerance - this, so appetite never overlaps the full event")
            .search(0.0, 0.5).prov("decision"),
        r("gut.mass_exponent", "exponent", Range::closed(0.0, 1.0).open_lo(), "e: intake at a full stomach goes as body^e (tau x (body/body_max)^(1-e), bite x (body/body_max)^(e-1)); 1 is the adult's per-mass gut at every size")
            .search(0.5, 1.0),
        r("armour", "fraction", fraction, "a hit is reduced by 1 - armour"),
        r("adult_size_window_factor", "x own body", Range::at_least(1.0), "LANTERNJAW-LIFE: a body at or past birth_body counts as this x its body in every hunter's size window (formidable when grown; 1 its own size)")
            .search(1.0, 30.0).log(),
        r("burr_coat", "factor", fraction, "how readily a grass burr holds to this coat: multiplies the plant's per-contact pickup chance"),
        // `senses.live` and `senses.scent` are switches: no rows.
        r("senses.sight_m", "m", nonneg, "sight by day: a moving body within this (3D) inside its field, terrain not blocking the line of sight (0: blind)"),
        r("senses.sight_night_m", "m", nonneg, "sight's range below the day line"),
        r("senses.sight_still_fraction", "fraction", nonneg, "a still body is seen within this fraction of the range"),
        r("senses.sight_half_angle_deg", "deg", nonneg, "sight's field half-angle from the heading (180: all around)"),
        r("senses.hearing_m", "m", nonneg, "hearing's range, all around (0: deaf)"),
        r("senses.hearing_min", "m/s at the default exponents", nonneg, "the faintest received loudness heard: emission speed^a x length^b over the distance, through terrain x occlusion"),
        r("senses.tremor_m", "m", nonneg, "tremor's range for bodies on the ground (0: none)"),
        r("senses.tremor_min", "organic x m/s / m^2", nonneg, "the faintest footfall felt (mass x speed / d^2, through terrain x occlusion)"),
        r("senses.smell_min", "scent units", nonneg, "the faintest scent level smelled on the scent field (0: no smell)").log(),
        // `senses.nir` is a switch: no row.
        r("senses.light_m", "m", nonneg, "the photoreceptor's range for a beacon (3D; 0: no light sense)"),
        r("senses.light_min", "contrast", nonneg, "the faintest beacon level read: contrast x 1 / (1 + (d / half_m)^2)").log(),
        r("senses.cyan_m", "m", nonneg, "FLOWER-FRUIT: a still cyan light (a glowcap) draws only within this (3D); 0: light_m alone"),
        r("senses.loom_m", "m", nonneg, "a moving body of another lineage within this (3D) looms: a shadow falling on it (0: none)"),
        r("senses.feeding_sight_fraction", "fraction", nonneg, "S2: head down cropping between scans, sight reaches this fraction of its range (1: no change)"),
        r("senses.kin_tracks", "bodies", nonneg, "S2: at most this many of its own lineage weighed per remote sensing, nearest first"),
        r("senses.kin_bonded_share", "fraction", fraction, "BONDS: this share of kin_tracks (rounded up) goes first to the strongest bonds in range, dependent young first; the rest nearest first"),
        r("senses.still_gain", "factor", nonneg, "RHYTHMS-CADENCE: still for still_settle_s, its sight, hearing and tremor reach this x farther and hear and feel this x fainter (1: no change)"),
        r("senses.still_settle_s", "s", nonneg, "RHYTHMS-CADENCE: still this long before still_gain applies"),
        // S2's ground response (`Vigilance`); `vigilance.mode` is a switch: no row.
        r("vigilance.flee_start_m", "m", nonneg, "S2: flight starts with threats (seen moving or near, heard, felt) within this"),
        r("vigilance.flee_stop_m", "m", nonneg, "S2: flight stops beyond this of the last-known threat..."),
        r("vigilance.calm_s", "s", nonneg, "S2: ...once no threat has come within the stop distance for this long"),
        r("vigilance.group_min", "threats", nonneg, "S2: an adult flees only from at least this many threats (a juvenile from one); retired under a defence layer (LS-DEFEND)"),
        r("vigilance.run_noise", "x emission", nonneg, "S2: its emission while it flees or bolts (a run is loud)"),
        r("vigilance.sleep_hearing", "fraction", fraction, "RHYTHMS-CADENCE: asleep, it hears a running body at this share of its awake sensitivity and wakes (0: sleeps through)"),
        r("vigilance.scan_every_s", "s", nonneg, "S2: cropping between scan pauses (0: never scans)"),
        r("vigilance.scan_s", "s", nonneg, "S2: a scan pause"),
        r("vigilance.scan_kin_m", "m", nonneg, "HERD-PULL many eyes: kin it knows within this share the watch (0: it scans alone)"),
        r("vigilance.scan_kin_gain", "x scan_every_s", nonneg, "HERD-PULL many eyes: each such kin lengthens the cropping between scans by this x scan_every_s"),
        r("vigilance.scan_kin_max", "kin", nonneg, "HERD-PULL many eyes: ...counting at most this many (a big herd still scans)"),
        r("vigilance.orient_s", "s", nonneg, "S2: it faces a newly sensed approaching threat this long (0: never orients)"),
        r("vigilance.alarm_emission_factor", "x walking emission", nonneg, "S2: a kin heard this loud (x its walking emission) is bolting, and it bolts too (0: no alarm)"),
        r("vigilance.alarm_bolt_s", "s", nonneg, "S2: an alarm bolt lasts this long"),
        r("vigilance.alarm_refractory_s", "s", nonneg, "S2: after a bolt it hears no alarm this long"),
        r("vigilance.freeze_tremor", "organic x m/s / m^2", nonneg, "S2: footfall (left + right) that freezes it (0: never)"),
        r("vigilance.withdraw_tremor", "organic x m/s / m^2", nonneg, "S2: footfall at which it also turns away in place"),
        r("vigilance.freeze_s", "s", nonneg, "S2: a freeze lasts this long after the last tremor that set it"),
        r("vigilance.refuge_search_m", "m", nonneg, "S2: an arboreal body in flight runs to a stand it climbs within this"),
        // FEAR (`vigilance.watch_calm` is a switch: no row).
        r("vigilance.calm_margin_m", "m", nonneg, "FEAR: it walks off a hunter it watches (asleep, or resting and not facing it) closer than this (3D; 0 never)"),
        r("vigilance.calm_facing_deg", "deg", nonneg, "FEAR: a still hunter heading within this of the bearing to it faces it (a threat)"),
        // LS-CALM (`vigilance.read_hunt` is a switch: no row).
        r("vigilance.hunt_facing_deg", "deg", nonneg, "LS-CALM: with read_hunt, a hunter it sees moving with its heading within this of it or a kin it senses is hunting (pressing); still, resting or headed off it is not"),
        r("vigilance.lost_calm_s", "s", nonneg, "FEAR-2: a flight or refuge watch whose hunter it has not known within the stop distance for this long ends (0 never)"),
        // HERD-PULL (`Herding`); `herding.young_only` is a switch: no row.
        r("herding.comfort_m", "m", nonneg, "HERD-PULL: a heuristic body whose nearest known kin is beyond this drifts back toward the kin it knows (0: off)"),
        r("herding.pull", "fraction", fraction, "HERD-PULL: the pull's share of its walking turn (1: straight at the kin's mean point)"),
        r("herding.herd_max", "kin", nonneg, "HERD-PULL: with more kin known than this the pull is scaled by this over their number (0: never fades)"),
        r("herding.memory_s", "s", nonneg, "HERD-PULL: with no kin in sense, the kin it last sensed draws it this long (0: only kin in sense)"),
        // LATRINE (`Bowel`); `bowel.holds` is a switch: no row.
        r("bowel.threshold_body", "org-units per unit body", nonneg, "LATRINE: a waste-holding lineage (the colonist) needs to go when its bowel holds this x its current body (its own threshold: spread, age and the sickness seam act on it)"),
        r("bowel.spread", "fraction", fraction, "LATRINE: each body's threshold is the mean x (1 + this x its fixed draw in -1..1 from its id)"),
        r("bowel.age_drop", "fraction", fraction, "LATRINE: the threshold falls by this share at the end of its drawn lifespan, linearly with age (older bodies go more often)"),
        r("bowel.capacity_x", "x threshold", nonneg, "LATRINE: past this x its threshold the bowel voids where the body stands (an accident), whatever the colony says"),
        // SP-NURSE (`Nursing`).
        r("nursing.weaning_age_s", "s", nonneg, "SP-NURSE: a young is nursed and follows its mother while younger than this (0: off); a marmoset weans at 2-3 months, 0.2 of the 10 h year"),
        r("nursing.nurse_radius_m", "m", nonneg, "SP-NURSE: a young within this of its mother (3D) is nursed; contact, about one adult length"),
        r("nursing.nurse_rate_per_s", "1/s", nonneg, "SP-NURSE: the most a mother passes, organic per unit of her body per second, split by her young's room (0: off); CARE-COSTS: about 1-2x her best reserve gain on her own diet (seedporter 2.2e-5 = 0.079 body/h, 1.7x fruit's 0.047, 2x upkeep; loftstrider 2e-5 = 0.072 body/h, 1.0x foliage's, 3.6x upkeep): lactation is paid from 2-4x intake, not by draining her").prov("derived"),
        r("nursing.nurse_reserve_floor", "fraction", fraction, "SP-NURSE: she never nurses below this fraction of her reserve cap; a mother in poor condition cuts milk"),
        r("nursing.nurse_efficiency", "fraction", fraction, "SP-NURSE: the share of what she passes the young receives, the rest respired; milk synthesis is ~80 % efficient"),
        r("nursing.follow_m", "m", nonneg, "SP-NURSE: a dependent young sensing its mother beyond this drifts back toward her instead of the troop (0: troop only); inside the contact radius"),
        r("nursing.follow_pull", "fraction", fraction, "SP-NURSE: that drift's share of its walking turn; an infant keeps to its mother over its own foraging"),
        r("nursing.leash_m", "m", nonneg, "SP-FOLLOW: a sated dependent young forages on its own within this of its mother and goes back past it; a hungry one goes to her as to food (0: drift only); young primates forage within a few metres of the mother"),
        r("nursing.mother_memory_s", "s", nonneg, "SP-FOLLOW: out of its senses, a dependent young heads for where it last sensed its mother this long (0: only in sense); a separated infant searches where it lost her for minutes"),
        r("grooming.groom_radius_m", "m", nonneg, "SP-GROOM: contact to pick a troop-mate's larva (0 off); primates groom within arm's reach, about one body length"),
        r("grooming.groom_s", "s", nonneg, "SP-GROOM: continuous contact per larva (0 off); bouts take minutes, one parasite seconds to tens of seconds"),
        r("grooming.groom_seek_m", "m", nonneg, "SP-GROOM: notice infested kin within actual sight; primates approach nearby troop members to groom"),
        // CONTRACTS (`IntentKnobs`, behaviour-AI §2.2, §11.1, §11.3).
        r("intent.hold_s", "s", nonneg, "CONTRACTS: the least time an intent is held before another may replace it (an early end skips it); §2.2 ~1 s, a decision every few controller samples; the tree-guard colony's is minutes (COLONY C5: its change runs in hours, a sample every 10 s)"),
        r("intent.switch_margin", "probability", fraction, "CONTRACTS: after the hold, a new intent replaces the held one only when this much more probable (the colony's read once its minutes-long hold has passed)"),
        r("intent.temperature", "logit units", Range::positive(), "CONTRACTS: the fixed softmax temperature the margin's probabilities are taken at"),
        r("intent.subject_lost_s", "s", nonneg, "CONTRACTS: a subject unsensed for this long becomes none and ends its hold; an animal that loses sight of another searches for seconds, not minutes"),
        r("intent.kin_slots", "slots", nonneg, "CONTRACTS: kin rows a menu lineage's brain sees (a sensed mother or calf keeps one); a family or pack member sees its group (§2.1 kin 1 -> 4)").digest(),
        r("intent.threat_slots", "slots", nonneg, "CONTRACTS: threat rows a menu lineage's brain sees").digest(),
        r("intent.prey_slots", "slots", nonneg, "CONTRACTS: prey rows a menu lineage's brain sees").digest(),
        r("intent.place_slots", "slots", nonneg, "CONTRACTS: place rows (rest spot, den, guard or cut-off point) a menu lineage's brain sees").digest(),
        r("intent.adult_fraction", "x body_max", fraction, "CONTRACTS: a body under this fraction of its lineage's adult body is young for the menu (calves go to adults, adults guard)"),
        // The kick (`kick::Kick`, CONTRACTS, behaviour-AI §3.3): the loftstrider's (LS-DEFEND),
        // `None` on every other lineage; `step_in_windup` and `kick_back` are switches: no row.
        r("kick.windup_s", "s", nonneg, "CONTRACTS: from a kick's request to contact; a hoof's swing, ~0.4 s").optional(),
        r("kick.recovery_s", "s", nonneg, "CONTRACTS: after contact before the next kick, aimed or back (one budget); 1.25 s (BALANCE; the contract's ~2.5 s)").optional(),
        r("kick.reach_m", "m", nonneg, "CONTRACTS: from the kick's origin to the target's footprint; beyond a hound's bite (~1.3 m vs 0.84 m)").optional(),
        r("kick.origin_forward_fraction", "x body length", nonneg, "CONTRACTS: the kick's origin ahead of the body's centre, as a bite's jaw").optional(),
        r("kick.arc_deg", "deg", nonneg, "CONTRACTS: the front arc's half-angle; a kick and a kick-back reach only a body inside it").optional(),
        r("kick.band_low_fraction", "x own height", nonneg, "CONTRACTS: the kick's height band's floor over the kicker's base").optional(),
        r("kick.band_high_fraction", "x own height", nonneg, "CONTRACTS: the kick's height band's top over the kicker's base").optional(),
        r("kick.damage", "wound at equal size", nonneg, "CONTRACTS: a landed kick wounds damage x (size_kicker / size_target); ~a third off a grown hound at ratio 1.9 (topic 6)").optional(),
        // LS-DEFEND (`defend::Defence`, behaviour-AI §3.1-§3.2, §11.5); `defence.enabled`, `defence.meet_young` and `defence.kick_any_intent` are switches: no row.
        r("defence.threat_m", "m", nonneg, "LS-DEFEND: a threat sensed within this engages the defence (watch, move off; a calf runs to its adults); the loftstrider's day sight"),
        r("defence.guard_m", "m", nonneg, "LS-DEFEND: a pressing threat within this of an adult, or of a calf it stands by, is met (guard); its old flee start, ~3 lengths"),
        r("defence.guard_gap_m", "m", nonneg, "LS-DEFEND: guard and calf points stand this clear of the two footprints (shoulder to shoulder)"),
        r("defence.arrive_m", "m", nonneg, "LS-DEFEND: at a guard or calf point within this, it has arrived"),
        r("defence.charge_m", "m", nonneg, "LS-DEFEND: a hound within this of the guard point, outside kick reach, is charged while the kick is ready (0 never); cows and bulls charge wolves"),
        r("defence.leash_m", "m", nonneg, "LS-DEFEND: a charge turns back this far from the guard point (charge and return)"),
        r("defence.bunch_m", "m", nonneg, "LS-DEFEND: a grown body with no calf to stand by keeps within this of its nearest grown kin (adults bunch); under two lengths"),
        r("defence.cross_m", "m", nonneg, "LS-DEFEND: a calf's way to an adult (or a guard point) is unsafe with a pressing threat within this of it; a rush's last bound"),
        r("defence.facing_deg", "deg", nonneg, "LS-DEFEND: a grown kin seen heading within this of a hound faces it (sector spread: face a hound no other adult faces)"),
        r("defence.mother_weight", "factor", nonneg, "LS-DEFEND: a mother's go-to-calf score on her own calf x this (topic 7: mothers most, allomothers too)"),
        r("defence.w_calm", "logit", nonneg, "LS-DEFEND: the calm intents' score (graze, stay with family, rest: today's rules)"),
        r("defence.w_watch", "logit", nonneg, "LS-DEFEND: watch's score (a threat seen within threat_m)"),
        r("defence.w_move_off", "logit", nonneg, "LS-DEFEND: move off's score (a threat approaching at range, no calf in reach of it)"),
        r("defence.w_go_to_calf", "logit", nonneg, "LS-DEFEND: go to calf's score (a distress call heeded, or a calf nearer a threat than any adult)"),
        r("defence.w_guard", "logit", nonneg, "LS-DEFEND: guard's score (a pressing threat within guard_m)"),
        r("defence.w_go_to_adults", "logit", nonneg, "LS-DEFEND: a young body's go-to-adults score (a threat sensed, or an alarm or distress heeded)"),
        r("defence.keep_m", "m", nonneg, "LS-CALM: a hound it sees within this that is not hunting makes it move off (adults walk away at cruise, calves go to their adults), no guard or kick (0: it only watches)"),
        r("defence.kick_not_closing", "switch", fraction, "VH-FEED-KICK: the aimed kick goes at a hound in reach that is not closing as sight shows it (still, or moving headed more than a right angle away from the kicker and every calf it senses); false (the loftstrider's): only a hound seen closing on it or a calf").optional(),
        // YOUNG-ROAM (`roam::Young`, behaviour-AI §3.5).
        r("young.pace_floor", "x adult cruise", fraction, "YOUNG-ROAM: a young body's cruise and sprint are its own length's (x (body/birth_body)^(1/3)), never under this fraction of the adult's (1: adult pace at any size); hoofed calves run with the herd at about half the adults' speed"),
        r("young.independence_s", "s", nonneg, "YOUNG-ROAM: a young body keeps to its mother on a loosening leash, and makes excursions, until this age (0: off); giraffe calves stay 12-16 months of a ~20-month interbirth"),
        r("young.follow_m", "m", nonneg, "YOUNG-ROAM: a young body's comfort distance from its mother at birth (a nursing lineage's at weaning: infants do not stray); 0: off"),
        r("young.roam_m", "m", nonneg, "YOUNG-ROAM: ...growing with its age to this at independence (Wrysk: curiosity to stray, increasing the older they get)"),
        r("young.follow_pull", "fraction", fraction, "YOUNG-ROAM: past the comfort, the leash's share of its walking turn back toward its mother (instead of the troop's or family's mean)"),
        r("young.excursion_per_h.*", "1/h", nonneg, "YOUNG-ROAM: the chance per hour a calm leashed young sets off toward something it senses (a food, another animal, an unvisited place), at the roam's start and at independence; linear between (balance knobs, topic 8)"),
        r("young.excursion_m", "m", nonneg, "YOUNG-ROAM: an unvisited place an excursion makes for is this far, away from its mother"),
        r("young.arrive_m", "m", nonneg, "YOUNG-ROAM: within this of its goal the excursion ends (quietly)"),
        r("young.excursion_s", "s", nonneg, "YOUNG-ROAM: an excursion ends (quietly) after this long"),
        r("young.lost_s.*", "s", nonneg, "CALF-ROAM: out on an excursion, the young gives up and bleats once it has sensed no kin for this long, at the roam's start and at independence; linear between (0: as soon as it loses sight; older calves wander farther, balance knobs, topic 8)"),
        // Calls (`calls::CallTable`, CONTRACTS, behaviour-AI §11.2); `recognise_voice` is a switch.
        r("calls.range_m", "m", nonneg, "CONTRACTS: a call of loudness 1 is heard this far on open ground (0: no calls); hoofed and canid calls carry tens to hundreds of metres"),
        r("calls.loudness.*", "x range", nonneg, "CONTRACTS: each call kind's loudness (kinds_of order); through terrain x perception.occlusion"),
        r("calls.cooldown_s.*", "s", nonneg, "CONTRACTS: a caller emits each kind at most once per this (CALLS-REST: per kind)"),
        r("calls.records", "records", nonneg, "CONTRACTS: call records a hearer keeps"),
        r("calls.keep_s", "s", nonneg, "CONTRACTS: a call record is dropped this long after its call"),
        r("calls.refractory_s", "s", nonneg, "CONTRACTS: a call of a kind from near a record younger than this is ignored"),
        r("calls.dedup_m", "m", nonneg, "CONTRACTS: calls of a kind from within this of a record's point refresh it (one caller)"),
        r("calls.asleep_loudness", "loudness", nonneg, "CONTRACTS: a sleeper records a call only at least this loud after occlusion"),
        // CALLS-REST: the heuristics' calls and reactions; `heed` is a per-kind switch.
        r("calls.trigger_m.*", "m", nonneg, "CALLS-REST: the heuristic calls a kind at a pressing threat within this (the alarm: seen; the distress: a calf chased); 0 never"),
        r("calls.calf_below", "x birth_body", fraction, "CALLS-REST: a young body under this share of the adult body is a calf: it bleats and does not snort"),
        r("calls.alone_m", "m", nonneg, "CALLS-REST: a calf with a pressing threat and no adult-sized kin known within this bleats; 0 never"),
        r("calls.heed_s.*", "s", nonneg, "CALLS-REST: a heeding hearer reacts while the call's record is younger than this; 0 no reaction"),
        r("calls.stranger_delay_s.*", "s", nonneg, "CALLS-REST: a hearer that does not know the caller's voice reacts this long after first hearing it (the mother goes first)"),
        r("calls.gather_m", "m", nonneg, "CALLS-REST: an alarm's hearer walks to its nearest known kin until within this, then stands head up facing the call"),
        r("calls.arrive_m", "m", nonneg, "CALLS-REST: a distress call's hearer walks to where it came from until within this"),
        // Rest physiology (`sleep::RestTable`, CALLS-REST, behaviour-AI §3.4); `rest.light` is a
        // switch: no row.
        r("rest.rest_sense", "x awake ranges", nonneg, "CALLS-REST: in light rest it senses at this share of its sight, hearing and tremor ranges"),
        r("rest.light_min_s", "s", nonneg, "CALLS-REST: at least this much light rest before a deep bout and between two"),
        r("rest.deep_per_min", "/min", nonneg, "CALLS-REST: past light_min_s, a deep bout begins at this rate per minute of light rest"),
        r("rest.deep_min_s", "s", nonneg, "CALLS-REST: a deep bout's shortest draw; giraffe deep sleep median 55 s"),
        r("rest.deep_max_s", "s", nonneg, "CALLS-REST: a deep bout's longest draw; giraffe deep sleep mean ~2 min"),
        r("rest.deep_alone_scale", "x rate", nonneg, "CALLS-REST: sleeps lighter: the deep-bout rate times this while it has seen no relative up or in light rest within kin_awake_s"),
        r("rest.kin_awake_s", "s", nonneg, "CALLS-REST: a sight of a relative up or in light rest counts this long"),
        r("rest.need_s", "s", nonneg, "CALLS-REST: the sleep-need ceiling: no deep bout for this long and it takes one at its next chance (0 none)"),
        r("rest.rush_over_cruise", "x cruise", nonneg, "CALLS-REST: a body faster than this x its cruise is rushing; its footfall wakes this lineage's sleepers like a fleeing prey's (0: no)"),
        r("rest.bed_scent", "x smell_min", nonneg, "CALLS-REST: a heuristic body about to rest walks down the hunter scent while it smells at least this x its smell floor (0: rests where it stands)"),
        r("rest.bed_search_s", "s", nonneg, "CALLS-REST: the walk to a scent-free bed lasts at most this from the rest's onset"),
        r("rest.brain_bout_s", "s", nonneg, "BRAIN-REST: sleep granted on a brain's own rest ask lasts this, then the ask clears and the brain is sampled again (0: until a wake)"),
        // Nectar pigment (`pigment::PigmentUptake`, BELLWING-PIGMENT).
        r("pigment.gain", "per adult body mass of nectar", nonneg, "BELLWING-PIGMENT: a sip of nectar carrying a pigment raises it p -> 1 - (1 - p) exp(-gain x strength x nectar / body_max); 0: takes no pigment up. Default from the budget: a bloomcrown-only adult holds magenta near 0.8-0.9"),
        r("pigment.half_life_s", "s (<= 0: no fade)", Range::any(), "BELLWING-PIGMENT: every pigment a body carries halves in this; default 3 world days (3 x the day clock)"),
        // THIRST-B (`crate::wild_thirst`): the adult's water need; 0 carries no thirst.
        r("drink_days_per_s", "days of need/s", nonneg, "Water a body can drink per second at a bank, in days of its own water need"),
        r("water_need_m3_per_day", "m3 per adult per world day", nonneg, "THIRST-B: water an adult loses in a world day and takes back from food or by drinking, a growing body x body / body_max (Nagy and Peterson 1988 field turnover on live mass x the 1.5 metabolic clock, scaled with k_metab_over_day; frondgrazer 0.0017, loftstrider 0.0076, Veilhound 0.0019); 0: its food covers its water and it carries no thirst").search(0.0, 0.02),
        // Nesting (`nesting::Nesting`, BELLWING-LIFE).
        r("nest.patch_units", "flowering units", Range::positive(), "BELLWING-LIFE (parent's call 2026-12-07, the owner may veto): a female claims a patch when this many flowering units (nectar plants in flower, open vine blooms) lie within patch_radius_m of her that no other claim covers; the claim's radius is the distance to the this-th nearest; nectar cannot hold numbers (a patch makes ~1,700x its female's need), the claim does").optional(),
        r("nest.patch_radius_m", "m", Range::positive(), "BELLWING-LIFE: the widest claim; a female claims only with patch_units units within this").optional(),
        r("nest.keep_units", "flowering units", nonneg, "BELLWING-LIFE: a held patch whose units fall below this for patch_grace_s is lost").optional(),
        r("nest.patch_grace_s", "s", nonneg, "BELLWING-LIFE: seconds a patch may stay under keep_units before it is lost (2 world days)").optional(),
        r("nest.incubation_s", "s", Range::positive(), "BELLWING-LIFE: eggs incubate this long in the nest (1.75 world days: a hummingbird's ~16 days at 9 real days a world day)").optional(),
        r("nest.nestling_s", "s", Range::positive(), "BELLWING-LIFE: nestlings grow from egg to fledging over this at full feeding (2.25 world days, ~20 days)").optional(),
        r("nest.brood_well_fed", "eggs", nonneg, "BELLWING-LIFE: eggs when her reserve above the feeding floor pays for them").optional(),
        r("nest.brood_lean", "eggs", nonneg, "BELLWING-LIFE: eggs she lays after lay_wait_s when she cannot pay a full brood").optional(),
        r("nest.lay_wait_s", "s", nonneg, "BELLWING-LIFE: a ready holder waits this long to afford a full brood before laying a lean one").optional(),
        r("nest.egg_fraction", "x body_max", Range::positive(), "BELLWING-LIFE: one egg's organic matter (a hummingbird egg is about a tenth of its mother)").optional(),
        r("nest.fledge_fraction", "x body_max", Range::positive(), "BELLWING-LIFE: a young fledges when its share of the nest's matter reaches this").optional(),
        r("nest.fledge_body_share", "fraction", fraction, "BELLWING-LIFE: the share of a fledgling's matter built as structure; the rest is its reserve").optional(),
        r("nest.feed_floor", "x reserve cap", fraction, "BELLWING-LIFE: she lays and feeds the brood only from reserve above this share of her cap").optional(),
        r("nest.feed_short_share", "fraction of the step's growth", fraction, "BELLWING-LIFE-FIX2: a nesting step that pays less than this share of the growth that fell due in it runs the brood's unfed clock, one that pays it stops the clock (the young grow as fast as they are fed)").optional(),
        r("nest.brood_starve_s", "s", nonneg, "BELLWING-LIFE: a brood unfed this long fails to the litter at the nest").optional(),
        r("nest.brood_interval_s", "s", nonneg, "BELLWING-LIFE: no new brood sooner than this after the last began, when it fledged (half a biological year: two broods a year); after a failed brood, nest.retry_s").optional(),
        r("nest.step_s", "s", Range::positive(), "BELLWING-LIFE: the nesting clock (claims, laying, feeding, fledging)").optional(),
        r("nest.chase_sense_m", "m", nonneg, "BELLWING-LIFE (Wrysk 2026-12-07, 'the non-floaters should be territorial and fight them off'): a resident senses a sip at its patch's flowers by a body within this of itself").optional(),
        r("nest.chase_s", "s", nonneg, "BELLWING-LIFE-FIX: a chase's length: the resident flies at the intruder this long while the intruder flies out of the patch; each pays the motor it flies (no flat charge); the chase breaks the sip").optional(),
        r("nest.shun_s", "s", nonneg, "BELLWING-LIFE: a driven-off body shuns the patch this long and flies out of it").optional(),
        r("nest.young_grace_s", "s", nonneg, "BELLWING-LIFE (parent's call): the residents tolerate their own fledged young this long after fledging").optional(),
        r("nest.brood_needs_male", "switch", fraction, "BELLWING-LIFE (parent's call, the owner may veto): a female starts a brood only while her patch's male seat is taken (false: a lone holder breeds)").optional(),
        r("nest.nest_predation", "switch", fraction, "BELLWING-LIFE: nests can be preyed on; off, and nothing reads it yet").optional(),
        r("nest.feed_m", "m", nonneg, "BELLWING-LIFE-FIX ('the mother feeds the nest by being there'): she feeds the nestlings only within this level distance of the nest's plant").optional(),
        r("nest.visit_share", "fraction of the brood's growth", fraction, "BELLWING-LIFE-FIX: she flies back to the nest when the nestlings are owed this share of their growth (or the rest of it) and her reserve above the floor can pay it (0.05: ~20 visits a brood)").optional(),
        r("nest.stay_home", "switch", fraction, "BELLWING-LIFE-FIX (parent's call: 'a pair holds a patch of flowers'): a resident (holder or seated male) outside its patch flies back to it").optional(),
        r("nest.arrival_share", "fraction of free patches", fraction, "BELLWING-LIFE-FIX: an arriving group is pairs for this share of the free patches the flowers hold at the check (at least one pair, at most the roster's ceiling)").optional(),
        r("nest.seek_m", "m", nonneg, "BELLWING-LIFE-FIX2 ('a bird that needs a patch goes looking for one'): a female with no patch flies to the nearest free patch within this, a male with no seat to the nearest held patch with its male seat free (64: half the 512 world's side)").optional(),
        r("nest.retry_s", "s", nonneg, "BELLWING-LIFE-FIX2: after a failed brood she may lay again this long after the failure (1 world day); brood_interval_s applies after a brood that fledged").optional(),
        // HUNKER (`Hunker`); `hunker.enabled` is a switch: no row.
        r("hunker.run_start_m", "m", nonneg, "HERD: run from a pressing hunter within this (herd_enabled)"),
        r("hunker.catch_m", "m", nonneg, "HERD: a moving faster hunter inside this catches it (0 off)"),
        r("hunker.escape_probe_m", "m", nonneg, "HERD: motor walk distance checking a blocked escape (0 off)"),
        r("hunker.shelter_seek_m", "m", nonneg, "HERD: seek a known closed adult within this"),
        r("hunker.shelter_margin_m", "m", nonneg, "HERD: gap beyond summed footprints and base height tolerance for shelter"),
        r("hunker.shelter_exposure", "fraction", fraction, "HERD: fraction of strikes that reach a juvenile behind an adult shield"),
        r("hunker.enter_m", "m", nonneg, "HUNKER: it clamps down under its shield at an approaching threat within this"),
        r("hunker.leave_m", "m", nonneg, "HUNKER: ...and comes out once none has been within this for the calm"),
        r("hunker.calm_s", "s", nonneg, "HUNKER: the calm at full condition"),
        r("hunker.hunger_calm_exp", "exponent", nonneg, "HUNKER: calm x condition^this (a hungrier body comes out sooner)"),
        r("hunker.min_condition", "fraction", fraction, "HUNKER: below this condition it does not hunker"),
        r("hunker.shield", "fraction", fraction, "HUNKER: chance a strike glances off a grown, unwounded hunkered body"),
        r("hunker.shield_growth_exp", "exponent", nonneg, "HUNKER: the shield grows as (body / adult body)^this"),
        r("hunker.wound_opens", "x wound", nonneg, "HUNKER: a wound w takes this x w of the shield away"),
        r("hunker.pry_per_member_s", "1/s", nonneg, "HUNKER: one hunter in contact pries it open at this (1 opens)"),
        r("hunker.resist_per_s", "1/s", nonneg, "HUNKER: it resists the prying at this (above one member: one cannot open it)"),
        r("hunker.pry_reach_m", "m", nonneg, "HUNKER: a hunter is in contact within half their summed lengths plus this"),
        r("hunker.opened_s", "s", nonneg, "HUNKER: turned over, it is open (no shield, no armour) this long"),
        r("hunker.ring_m", "m", nonneg, "HUNKER: kin within this is beside it (bunched; hunkered, a ring)"),
        r("hunker.ring_resist_per_kin", "x resist", nonneg, "HUNKER: each hunkered kin within ring_m adds this x the resistance"),
        r("hunker.ring_kin_max", "kin", nonneg, "HUNKER: ...counting at most this many"),
        // GAIT's sprint (`Sprint`).
        r("sprint.body_lengths_per_s", "BL/s", nonneg, "GAIT: top speed a rush or ground flight asks for (at or below the cruise: no sprint)"),
        r("sprint.endurance_s", "s", nonneg, "GAIT: seconds at top speed from rested to spent (0: no sprint)"),
        r("sprint.recovery_s", "s", nonneg, "GAIT: seconds off the sprint from spent to rested"),
        r("sprint.resume_fraction", "fraction", fraction, "GAIT: a winded body sprints again once rested to this"),
        // DROP's jump down when trapped (`DropRule`).
        r("drop.after_s", "s", nonneg, "DROP: trapped this long (off its route graph, no walking way back on, no glide) it jumps down"),
        r("drop.max_m", "m", nonneg, "DROP: deepest jump down an adult takes (a smaller body: x its height / the adult's; at or under the step: no jump)"),
        r("drop.wound_per_m", "wound per m", nonneg, "DROP: wound a landing adds per metre dropped beyond step_down_m (1 kills)"),
        r("drop.water_max_m", "m", nonneg, "SP-CRAVE: deepest jump into water an adult takes, to the surface (a smaller body: x its height / the adult's); only into water it swims or wades out of, the wound from the height over the surface; last, after every dry jump (0: never into water)"),
        // WADE-OUT (`WadeRule`).
        r("wade.swim_out", "switch", fraction, "WADE-OUT: held in water past its depth (or in a pocket ringed by it), it swims the least-deep way out within its drown clock (false: it stays)").optional(),
        r("agility", "fraction", fraction, "the dodge's species factor"),
        r("mass_scale", "x placeholder mass", Range::positive(), "the org-unit mass scale the body was built at")
            .digest().prov("decision"),
        r("taste_reference_food", "organic units per site", Range::positive(), "default food reference for taste saturation; independent of body mass and scent emission")
            .digest().prov("decision"),
        r("taste_reference", "organic units per site", Range::positive(), "food-reference override for taste saturation (absent: a film-only diet derives film_capacity_per_m2 x cell area on the world; else taste_reference_food)")
            .optional().digest().prov("decision"),
        // The carnivore's table (`Hunter`): the lanternjaw's only, optional on the others.
        r("hunter.strike_power", "wound per hit", nonneg, "a hit adds power x (S_pred / S_prey) x (1 - armour)").optional(),
        r("hunter.prey_max_ratio", "x own body", nonneg, "the size window: prey at most this x its own").optional(),
        r("hunter.prey_min_body_ratio", "x own adult size", fraction, "prey worth its while: a prey smaller (in structure, as the size window) than this x its own adult size is not prey, for the strike and for arrival readiness's prey yield (0: no minimum)").optional().prov("decision"),
        r("hunter.strike_reach_length_fraction", "x body length", nonneg, "the strike capsule's reach").optional(),
        r("hunter.vertical_reach_m", "m", nonneg, "rearing and jumping reach above the standing surface; 0 uses only the jaw band").optional(),
        r("hunter.jaw_band_height_fraction", "x body height", nonneg, "the jaw band's top").optional(),
        r("hunter.jaw_forward_length_fraction", "x body length", nonneg, "the jaw's point ahead of the body's centre").search(0.2, 0.8).optional(),
        r("hunter.windup_s", "s", nonneg, "the crouch").optional(),
        r("hunter.strike_warning_scale", "x looming range", fraction, "SP-FLUSH: visual warning range of this hunter's strike (1: whole-body lunge; smaller: short arm grab); closing-body looming is unchanged").optional(),
        r("hunter.lunge_s", "s", nonneg, "the lunge").optional(),
        r("hunter.recovery_s", "s", nonneg, "the recovery, at half speed and unable to strike").optional(),
        r("hunter.strike_cost_s", "s of awake upkeep", nonneg, "a strike's cost, hit or miss").optional(),
        r("hunter.lure_power", "x awake upkeep", nonneg, "a lit lure's cost").optional(),
        r("hunter.leaves_own_dead", "switch", fraction, "BONDS stage 1 (Wrysk 2026-12-04, \"hounds dont eat hounds\"): a dead body of its own lineage is no meal and no carcass it knows; ordinary remains for every other eater (on for the Veilhound)").optional().prov("decision"),
        r("hunter.prey_weight.*", "fraction", fraction, "LANTERNJAW-DIET: its taste for one prey lineage, a factor on the attack chance (1: none beyond profitability and the search image)").optional(),
        // The flyer's table (`Flight`, F1): the bellwing's only, optional on the others.
        r("flight.span_m", "m", Range::positive(), "wingspan: the collision sphere's diameter").optional().prov("decision"),
        r("flight.band_max_m", "m", nonneg, "the ceiling: the base's most height over the support face below").optional().prov("decision"),
        r("flight.flight_factor", "x basal upkeep", nonneg, "a second airborne at cruise").optional().prov("decision"),
        r("flight.hover_factor", "x basal upkeep", nonneg, "a second hovering").optional().prov("decision"),
        r("flight.climb_work_per_m", "org-units per m per unit body", nonneg, "lift work going up; descent is free").optional(),
        r("flight.takeoff_s", "s of flight", nonneg, "a takeoff's cost").optional().prov("decision"),
        r("flight.foliage_speed_factor", "x speed cap", fraction, "the speed cap inside a crown's foliage layers").optional().prov("decision"),
        r("flight.shower_rain_reference_m_per_s", "m per game second", Range::positive(), "R0: flight costs x (1 + rain rate / R0) in a shower").optional(),
        r("flight.lift_speed_fraction", "x cruise speed", nonneg, "vertical speed at full lift, either way").optional(),
        r("flight.egg_headroom_m", "m", nonneg, "a flyer lays only on a face with this clear over its hatchling's body").optional(),
        r("flight.egg_air_refresh_s", "s", nonneg, "the open air a flyer's egg site must reach is rebuilt at most this often").optional(),
        r("flight.rain_ground_m_per_s", "m per game second", nonneg, "at or over this rain rate a flyer comes down (under cover when it can) and neither takes off nor sips").optional(),
        r("flight.rain_ground_hysteresis_m_per_s", "m per game second", nonneg, "a rain-grounded flyer flies again once the rain is under the threshold less this").optional(),
        r("flight.nest_search_m", "m", nonneg, "VINE-C: a vine nester ready to lay with no vine face in reach flies to the nearest covered wall face within this that would take its clutch").optional(),
        r("flight.flush_reaction_s", "s", nonneg, "FLUSH: a hunter sensed looming (its strike begun, or closing) within loom_m sends it off this long after").optional(),
        r("flight.flush_speed_factor", "x cruise speed", nonneg, "FLUSH: its escape burst's speed, off the threat's line (0: no flush)").optional(),
        r("flight.flush_climb_fraction", "x burst speed", nonneg, "FLUSH: the burst's climb").optional(),
        r("flight.flush_burst_s", "s", nonneg, "FLUSH: the burst's length").optional(),
        r("flight.flush_s", "s", nonneg, "FLUSH: after the takeoff it flies on away and up, neither sipping nor landing by choice, this long").optional(),
        // The glider's table (`Glider`, F3): the seedporter's only, optional on the others.
        r("glider.climb_min_stand_m", "m", nonneg, "the shortest stand whose stem it climbs (crown top over the support)").optional().prov("decision"),
        r("glider.glide_ratio", "m across per m down", Range::positive(), "a glide's horizontal metres per metre of descent").optional().prov("decision"),
        r("glider.glide_speed_fraction", "x ground cruise", Range::positive(), "a glide's speed, a multiple of the lineage's cruise").optional().prov("decision"),
        r("glider.glide_cost_factor", "x basal upkeep", nonneg, "a second gliding, upkeep included").optional().prov("decision"),
        r("glider.glide_min_height_m", "m", nonneg, "a glide starts only from this height over the landing surface").optional().prov("decision"),
        r("glider.roost_search_m", "m", nonneg, "at its rest hour or in a downpour a grounded glider walks to the nearest climbable stand within this").optional(),
        r("glider.fruit_search_m", "m", nonneg, "a hungry grounded glider on its heuristic walks to the nearest fruiting stand within this (a world query, not a sense)").optional(),
        r("glider.roost_budget_m", "m", nonneg, "at its rest hour a glider on its heuristic roosts in a vaulttree crown, else on a vine-climbed ledge top, within this (0: off)").optional(),
        r("glider.roost_reserve_share", "fraction of reserve above emergency floor", fraction, "a preferred roost's trip (walk and climb) may spend this share").optional(),
        r("glider.roost_ledge_min_m", "m", nonneg, "a roost ledge stands at least this over the foot of its vine wall").optional(),
        r("glider.check_search_m", "m", nonneg, "NUTS: a hungry grounded glider with no food in sight walks to the nearest host that may hold hidden food within this, climbs and looks (0: off; tamarins travel tens of m between feeding trees)").optional().search(0.0, 32.0),
        r("glider.check_memory_s", "s", nonneg, "NUTS: how long it remembers whether a checked tree held food; no recheck of an empty one until then (trap-lining tamarins and marmosets)").optional().search(0.0, 14400.0),
        r("glider.check_walk_factor", "ratio", Range::positive(), "SP-PROTEIN: a check walk is given up after walking this many times its longest route (route_detour x check_search_m) at its own cruise without arriving, and lapses when not walked that long (a giving-up time growing with patch distance, Charnov 1976)").optional().search(0.5, 8.0),
        r("glider.crave_nitrogen", "craving 0-1", fraction, "SP-CRAVE: nitrogen craving ceiling (scaled down as the absorbed-N pool fills, crave_pool_full) of a body building tissue (young under birth_body, gestating or nursing mother, brood short) or with fuel full over a lagging reserve; it wins over a lower energy craving, so the walk goes to the food funding most tissue per second and plain fruit in sight starts a tree check (0: none; protein leverage, Felton et al. 2009)").optional().search(0.0, 1.0),
        r("glider.crave_fuel_full", "fraction of fuel cap", fraction, "SP-CRAVE: fuel this full over a reserve under crave_reserve_lag reads as nitrogen binding (the N-free store full, the N-funded one not)").optional(),
        r("glider.crave_reserve_lag", "fraction of reserve cap", fraction, "SP-CRAVE: a reserve under this, with fuel at crave_fuel_full, lags (nitrogen craving)").optional(),
        r("glider.crave_energy_low", "fraction of fuel+reserve room", fraction, "SP-CRAVE: the energy craving rises from 0 at this fullness of fuel and reserve to 1 empty (1 with the emergency latch); the walk then goes to the food absorbed most per second (0: none)").optional().search(0.0, 1.0),
        r("glider.crave_pool_full", "fraction of N-pool cap", fraction, "CRAVE-POOL: the nitrogen craving is crave_nitrogen with the absorbed-N pool empty, falling linearly to 0 at this fill of the pool's ceiling (n_pool_cap * n_tissue * body): unbuilt absorbed N means it lacks energy to build, not nitrogen (0: pool not read; protein status regulates protein intake, Simpson & Raubenheimer 2012)").optional().search(0.0, 1.0),
        // Gut seeds (`GutSeeds`, F3): the seedporter's only, optional on the others.
        r("gut_seeds.seeds_per_fruit_organic", "org-units per org-unit of fruit", fraction, "share of a fruit meal that is the source's seeds, carried in the gut").optional(),
        r("gut_seeds.gut_transit_s", "s", nonneg, "a meal's seeds are voided at the body's face this long after it").optional(),
        // The pack table (`Pack`, roster R3): the chorister's only, optional on the others.
        r("pack.pack_radius_m", "m", nonneg, "the size window sums the bodies of packmates within this").optional().prov("decision"),
        r("pack.pack_size", "adults", nonneg, "adults per bonded group at founding (the first two a mated pair, the rest their grown young)").optional().prov("decision"),
        r("pack.arrival_size", "adults", nonneg, "VH-PAIR: adults in a group arriving by capacity (the first two a mated pair, the rest their grown young); readiness tests this many bodies' need (0: pack_size; the Veilhound's 2, a dispersing pair)").optional().prov("decision"),
        r("pack.den_cover_m", "m", nonneg, "a den has solid within this over its face").optional().prov("decision"),
        r("pack.den_radius_m", "m", nonneg, "nursery/provisioning radius; resting adults use rest_radius_m").optional().prov("decision"),
        r("pack.pup_feast_m", "m", nonneg, "a hungry dependent pup may visit a carcass within this of its den while a grown packmate feeds there").optional(),
        r("pack.pup_travel_age_fraction", "x independence age", nonneg, "BONDS-EAT: a dependent pup at least this share of independence_age_s old travels to a kill within pup_kill_m of its den; a younger one keeps to pup_feast_m").optional(),
        r("pack.pup_kill_m", "m", nonneg, "BONDS-EAT: a pup old enough to travel goes to a kill within this of its den, where a grown packmate feeds or a regroup howl of its pack came from").optional(),
        r("pack.pup_flee_hold_s", "s", nonneg, "BONDS-PUPFLEE: a dependent pup that senses a grown Veilhound not of its pack (by odour) runs home to its den and stays within den_radius_m while it senses one and this long after").optional(),
        r("pack.pup_follow_m", "m", nonneg, "BONDS-PUPFOLLOW: a hungry pup old enough to travel, at its den, trails a grown packmate it sees walk out from the den hungry, keeping this far behind it and within pup_kill_m of the den; it turns back if that one runs. 0: pups trail no one").optional(),
        r("pack.pup_follow_lost_s", "s", nonneg, "BONDS-PUPFOLLOW: a trailing pup that has not sensed its carer for this long gives it up and walks home; until then it walks to where it last sensed it").optional(),
        r("pack.litter_size_max", "young", nonneg, "a litter is 2 up to this").optional().prov("decision"),
        r("pack.litter_interval_s", "s", nonneg, "a pair's litters are at least this far apart (either partner's last litter)").optional().prov("decision"),
        r("pack.independence_age_s", "s", nonneg, "a pup cannot strike until this age").optional().prov("decision"),
        r("pack.founder_age_min", "x independence age", nonneg, "BONDS-FOUNDERS: a grown founder (the world's stock or a later arrival) is at least this many times independence_age_s old when it arrives (young adults like a dispersing pair, Wrysk 2026-12-05)").optional(),
        r("pack.founder_age_max", "x independence age", nonneg, "BONDS-FOUNDERS: ...and at most this many times; its age is uniform between the two, its remaining life the newborn lifespan draw less that age").optional(),
        r("pack.founder_old_share", "fraction", fraction, "VH-AGES: the chance a grown founder arrives old, its age in the founder_old_age band in place of the young one (about a third, Wrysk 2026-12-08)").optional().prov("decision"),
        r("pack.founder_old_age_min", "x independence age", nonneg, "VH-AGES: an old founder is at least this many times independence_age_s old when it arrives (maned; old in meetings once past pack.tactics.old_age)").optional().prov("decision"),
        r("pack.founder_old_age_max", "x independence age", nonneg, "VH-AGES: ...and at most this many times; its whole lifespan the newborn draw given it has lived to that age, its remaining life that less its age").optional().prov("decision"),
        r("pack.provision_reserve_fraction", "fraction of reserve cap", fraction, "an adult at the den provisions a pup while its reserve is above this").optional().prov("decision"),
        r("pack.provision_rate_per_s", "org-units/s per unit giver body", nonneg, "the provisioning transfer, both the regurgitated meal and the reserve fallback; CARE-COSTS band of 1-2x the giver's best reserve gain; Veilhound 8.8e-5 = 0.32 body/h (web-solve-c, Wrysk 2026-11-03; was 1.6e-4)").optional().prov("derived"),
        r("pack.provision_efficiency", "fraction", fraction, "share of a transfer the pup receives; the rest is respired").optional().prov("decision"),
        r("pack.chase_give_up_s", "s", nonneg, "a chase is dropped after this long without progress (closing or working the target)").optional().prov("decision"),
        r("pack.switch_margin", "ratio", nonneg, "CHURN: in a stalled chase, another target takes the hunt only when worth this many times the current one (prospect x body)").optional(),
        r("pack.close_in_m", "m", nonneg, "STRIKE: within this of its target, on its level, a member leaves its route and steers to its stand-off facing the prey (0: off)").optional(),
        r("pack.stand_off_reach_fraction", "fraction of the strike's reach", fraction, "STRIKE: the stand-off is the jaw's reach plus this share of the strike's reach from the prey").optional(),
        r("pack.pit_search_m", "m", nonneg, "PIT: a member off its route graph walks back onto it by its own body's shortest way, searched this far (0: off)").optional(),
        r("pack.route_swing_voxels", "voxels per controller period", nonneg, "PIT-2: turning onto its route's next leg, a member walks no faster than carries it this far across its line in a period (0: no limit)").optional(),
        r("pack.route_reach_fraction", "fraction", fraction, "prey is taken only within this share of cruise x chase_give_up_s by route").optional(),
        r("pack.den_flood_wade_fraction", "fraction of an adult's wade depth", nonneg, "DEN-FLOOD: a den counts as flooded when its standing water is deeper than this share of an adult's wade depth").optional(),
        r("pack.route_refresh_s", "s", nonneg, "how often a litter away from its den is read for a den nearer it (the route components themselves are kept current)").optional(),
        r("pack.den_search_m", "m", nonneg, "den search radius around founding/current range; dry reachable roofs, darkest first").optional().prov("decision"),
        r("pack.follow_radius_m", "m", nonneg, "an idle adult walks back to within this of the breeder").optional(),
        r("pack.rest_radius_m", "m", nonneg, "an adult rests or sleeps this close to the den centre, on its level (capped by den_radius_m)").optional(),
        r("pack.home_reserve_share", "fraction of reserve above emergency floor", fraction, "the route home may spend this share on awake upkeep and motor cost").optional(),
        r("pack.stalk_margin", "fraction of the prey's hearing floor", nonneg, "S2: beyond commit_m a member closes no louder than this share of its prey's hearing floor (0: no stalk)").optional(),
        r("pack.breed_reserve_fraction", "fraction of reserve cap", fraction, "a carrier conceives only with its reserve at this fraction of its cap or more (0: the surplus rule alone)").optional(),
        r("pack.regurgitate_reserve_fraction", "fraction of reserve cap", fraction, "PUP: an adult at the den regurgitates its meal to a pup only with its own reserve at this fraction of its cap or more; below it it keeps the meal (0: its condition never matters)").optional(),
        r("pack.commit_m", "m", nonneg, "S2: ...and rushes within this of its prey").optional(),
        r("pack.shun_s", "s", nonneg, "PACK-TUNE: a target dropped alive is not taken again for this").optional(),
        // VH-TACTICS (`crate::Tactics`, behaviour-AI §4): the Veilhound's own-senses tactics.
        r("pack.tactics.meat_exp", "exponent", nonneg, "VH-TACTICS: a prey of length l is worth (l / own length)^this meals (mass as length cubed)").optional(),
        r("pack.tactics.meat_by_mass", "switch", fraction, "VH-FIX: a prey is worth the organic matter its lineage carries at the seen length over the hound's own body (false: meat_exp on lengths)").optional(),
        r("pack.tactics.usable_meals", "switch", fraction, "VH-FIX: the meat counted is at most what the hounds at hand can eat before the carcass is gone: gut room now plus the gut's take over carcass_keep_s, bounded by reserve room and upkeep (false: the whole carcass)").optional(),
        r("pack.tactics.carcass_keep_s", "s", nonneg, "VH-FIX: the time a kill stays worth returning to, as a hound judges it (about the carrion's e-folding time, 1 / flora.carrion_decomposition)").optional(),
        r("pack.tactics.chase_cost_per_m", "meals/m", nonneg, "VH-TACTICS: value spent per metre between hound and prey").optional(),
        r("pack.tactics.p_one", "chance", fraction, "VH-TACTICS: one hound's p_kill on a grown, sound, alert prey of its own length before the factors (each p_kill x below multiplies its odds p / (1 - p))").optional(),
        r("pack.tactics.size_exp", "exponent", nonneg, "VH-TACTICS: p_kill x (own length / prey length)^this: a bigger body is harder to pull down").optional(),
        r("pack.tactics.young_length_fraction", "x adult length", fraction, "VH-TACTICS: a body shorter than this share of its lineage's adult length looks young").optional(),
        r("pack.tactics.young_gain", "factor", nonneg, "VH-TACTICS: p_kill x (1 + this x (1 - length / adult length))").optional(),
        r("pack.tactics.lame_gain", "factor", nonneg, "VH-TACTICS: p_kill x (1 + this) for a body seen limping").optional(),
        r("pack.tactics.isolation_m", "m", nonneg, "VH-TACTICS: p_kill x (1 + isolation_gain x min(d, this) / this), d to its nearest sensed grown kin").optional(),
        r("pack.tactics.isolation_gain", "factor", nonneg, "VH-TACTICS: ...the gain for a prey with no grown kin within isolation_m").optional(),
        r("pack.tactics.resting_gain", "factor", nonneg, "VH-TACTICS: p_kill x (1 + this) for a body seen lying or asleep").optional(),
        r("pack.tactics.fleeing_gain", "factor", nonneg, "VH-TACTICS: p_kill x (1 + this) for a body seen running away from the hound").optional(),
        r("pack.tactics.guard_m", "m", nonneg, "VH-TACTICS: grown kin within this of a prey guard it").optional(),
        r("pack.tactics.adult_factor", "factor", fraction, "VH-TACTICS: p_kill x this per guard (numbers)").optional(),
        r("pack.tactics.adults_max", "guards", nonneg, "VH-TACTICS: ...counting at most this many").optional(),
        r("pack.tactics.facing_factor", "factor", fraction, "VH-TACTICS: p_kill x this per grown body (guards and the prey) seen facing a hound").optional(),
        r("pack.tactics.facing_deg", "deg", nonneg, "VH-TACTICS: a body faces a point within this of its heading").optional(),
        r("pack.tactics.guard_factor", "factor", fraction, "VH-TACTICS: p_kill x this per guard in guard stance (none shows one until LS-DEFEND)").optional(),
        r("pack.tactics.kicker_length_ratio", "x own length", nonneg, "VH-TACTICS: a grown body at least this many hound lengths kicks").optional(),
        r("pack.tactics.kick_chance", "expected kicks", nonneg, "VH-TACTICS: risk: each kicker about the prey is worth this many expected kicks").optional(),
        r("pack.tactics.kick_facing_gain", "factor", nonneg, "VH-TACTICS: ...x (1 + this) facing a hound").optional(),
        r("pack.tactics.kick_guard_gain", "factor", nonneg, "VH-TACTICS: ...x (1 + this) in guard stance").optional(),
        r("pack.tactics.wound_cost", "meals per kick", nonneg, "VH-TACTICS: an expected kick costs this much value, x (1 + own wound)").optional(),
        r("pack.tactics.hunger_relief", "fraction", fraction, "VH-TACTICS: risk x (1 - this x hunger): a starving hound risks more").optional(),
        r("pack.tactics.kick_reach_fraction", "x kicker length", nonneg, "VH-TACTICS: a kicker's reach as a hound judges it").optional(),
        r("pack.tactics.kick_memory_s", "s", nonneg, "VH-TACTICS: a kick it saw keeps it dc_kick_m farther off that body this long").optional(),
        r("pack.tactics.kick_recovery_s", "s", nonneg, "VH-TACTICS: a kicker it saw kick is taken as recovering this long (no kick expected; a harry opening)").optional(),
        r("pack.tactics.keep_clear", "switch", fraction, "VH-FEED-KICK: a grown hound walks straight away from a kicker it saw or felt kick within kick_memory_s, or sees in guard stance, nearer than clear_lengths where it senses it or last sensed it within intent.subject_lost_s (or kick_memory_s of its kick), before eating, resting or walking home; on a hunt, from any kicker but the hunted lineage's; a carcass within clear_lengths of such a kicker is weighed as the hunt weighs a kick (usable meals less chase_cost_per_m of the walk less kick_chance x facing/guard gains x wound_cost x (1 + wound) x (1 - hunger_relief x hunger)): under commit_value or past give_up, it gives it up as a hunt is given up (shuns it for shun_s and rests off for rest_s; in an emergency it neither shuns it nor rests off, and waits off it watching), else it goes and is not kept clear of those kickers (false: as before)").optional(),
        r("pack.tactics.clear_lengths", "x kicker length", nonneg, "VH-FEED-KICK: the distance keep_clear keeps from such a kicker, in its lengths as seen, centre to centre").optional(),
        r("pack.tactics.commit_value", "meals", Range::any(), "VH-TACTICS: a chase starts on a value of at least this").optional(),
        r("pack.tactics.group_m", "m", nonneg, "VH-TACTICS: a prey with another of its lineage within this is in a group (tested first)").optional(),
        r("pack.tactics.test_floor", "meals", Range::any(), "VH-TACTICS: a group is tested when its best member is worth at least this (below commit_value)").optional(),
        r("pack.tactics.test_m", "m", nonneg, "VH-TACTICS: the test's open approach stops this far from the group").optional(),
        r("pack.tactics.test_watch_s", "s", nonneg, "VH-TACTICS: the test's watch").optional(),
        r("pack.tactics.test_rush_s", "s", nonneg, "VH-TACTICS: the test's rush at the group, then commit or break off").optional(),
        r("pack.tactics.commit_s", "s", nonneg, "VH-TACTICS: a commitment holds its target this long before another may take the hunt").optional(),
        r("pack.tactics.switch_ratio", "ratio", nonneg, "VH-TACTICS: after the commitment, another prey takes the hunt worth this many times the target").optional(),
        r("pack.tactics.give_up_value", "meals", Range::any(), "VH-TACTICS: a committed hound gives up when the target's value falls under this").optional(),
        r("pack.tactics.give_up_wound", "wound", fraction, "VH-TACTICS: ...or its own wound reaches this").optional(),
        r("pack.tactics.give_up_spent", "stamina spent", fraction, "VH-TACTICS: ...or its stamina is spent to this (1: winded)").optional(),
        r("pack.tactics.give_up_stall_s", "s", nonneg, "VH-TACTICS: ...or this long without closing by progress_m or the target newly limping; VH-STILL-2: a test's approach this long without closing by progress_m is broken off").optional(),
        r("pack.tactics.progress_m", "m", nonneg, "VH-TACTICS: closing this much past its nearest so far is progress").optional(),
        r("pack.tactics.shun_s", "s", nonneg, "VH-TACTICS: a body given up on (or a group broken off), or a carcass given up to a kicker (VH-FEED-KICK), is not taken again for this").optional(),
        r("pack.tactics.rest_s", "s", nonneg, "VH-TACTICS: after giving up (a hunt, or a carcass to a kicker) it goes home or walks off and rests this long").optional(),
        r("pack.tactics.retreat_m", "m", nonneg, "VH-TACTICS: ...walking this far off the kicker that hurt it, or the nearest it senses, and resting there while it senses it, before any walk home (HOUND-WOUND); with no kicker, this far off the point it gave up at when it cannot go home").optional(),
        r("pack.tactics.lie_up_wound", "wound", fraction, "HOUND-WOUND: a hound whose own wound reaches this starts no hunt (no test, commitment, cue taken up or switch; a test in hand is broken off) until healed under hunt_again_wound; it still feeds, rests and provisions, follows a regroup howl when hungry, else walks off the kicker and lies up (1: off)").optional(),
        r("pack.tactics.hunt_again_wound", "wound", fraction, "HOUND-WOUND: ...a hound lying up hunts again once its wound heals under this (hysteresis)").optional(),
        r("pack.tactics.desperate_s", "s", nonneg, "VH-MEND: a hound lying up that has starved this long (its emergency latch on, no meal building its reserve) gets up despite the wound: it tests and commits, and its own wound no longer gives its chase up; a meal building reserve (clock_reset_reserve) or out of the emergency the clock restarts (inf: never)").optional(),
        r("pack.tactics.clock_reset_reserve", "x reserve", fraction, "VH-CLOCK: before desperation the starving clock restarts only once the hound's reserve has risen this share of its full reserve above its lowest since the clock started (scraps upkeep burns, or a reserve jittering at zero, leave it running)").optional(),
        r("pack.tactics.dc_margin_m", "m", nonneg, "VH-TACTICS: encircle: dc is a kicker's reach as judged plus this").optional(),
        r("pack.tactics.da_factor", "x dc", nonneg, "VH-TACTICS: encircle: packmates and kin within this x dc of the target repel (Escobedo: 1.5)").optional(),
        r("pack.tactics.dc_lame_factor", "x dc", nonneg, "VH-TACTICS: encircle: dc x this for a lame target").optional(),
        r("pack.tactics.dc_kick_m", "m", nonneg, "VH-TACTICS: encircle: dc + this after a kick seen from the target").optional(),
        r("pack.tactics.approach_band_m", "m", Range::positive(), "VH-TACTICS: encircle: the approach force reaches full pace this far off dc").optional(),
        r("pack.tactics.repel_gain", "x pace", nonneg, "VH-TACTICS: encircle: the repulsion's strength").optional(),
        r("pack.tactics.repel_floor", "x dc", nonneg, "VH-TACTICS: encircle: the repulsion is taken at no nearer than this x dc (finite for bodies on top of each other)").optional(),
        r("pack.tactics.side_bias", "x pace", nonneg, "VH-TACTICS: encircle: a tangential bias by the hound's approach side, x (1 - r / dc) per repelling body nearer than dc (a stable tie-break that fades once apart)").optional(),
        r("pack.tactics.still_pace", "x pace", fraction, "VH-TACTICS: encircle: under this pace a hound on the ring stands, facing the target").optional(),
        r("pack.tactics.arrive_m", "m", nonneg, "VH-TACTICS: a walk to a point (the test's stand, the cut-off point) has arrived within this").optional(),
        r("pack.tactics.flee_deg", "deg", nonneg, "VH-TACTICS: a moving body heading within this of straight away from the hound is running away").optional(),
        r("pack.tactics.cut_fraction", "fraction", fraction, "VH-TACTICS: the cut-off point lies this share along the safe part of the line from target to its nearest grown kin").optional(),
        r("pack.tactics.cut_taken_m", "m", nonneg, "VH-TACTICS: a packmate within this of the cut-off point holds it already").optional(),
        r("pack.tactics.lead_max_s", "s", nonneg, "VH-TACTICS: intercept: the longest lead").optional(),
        r("pack.tactics.lead_min_s", "s", Range::positive(), "VH-TACTICS: intercept: a blocked lead is halved down to this, then the interception fails").optional(),
        r("pack.tactics.intercept_cross_deg", "deg", nonneg, "VH-TACTICS: intercept: worth taking when the target crosses the hound's line at more than this").optional(),
        r("pack.tactics.intercept_pace_ratio", "ratio", nonneg, "VH-TACTICS: intercept: ...or runs at this share of the hound's sprint or faster").optional(),
        r("pack.tactics.harry_face_deg", "deg", nonneg, "VH-TACTICS: harry: a target facing another hound within this is an opening").optional(),
        r("pack.tactics.harry_s", "s", nonneg, "VH-TACTICS: harry: a dart lasts this long, and the next starts no sooner than this after").optional(),
        r("pack.tactics.harry_hounds", "hounds", nonneg, "VH-TACTICS: harry only with at least this many hounds (itself included) within da").optional(),
        r("pack.tactics.role_heading_deg", "deg", nonneg, "VH-TACTICS: a packmate moving within this of straight at the target, nearer, is driving it").optional(),
        r("pack.tactics.w_drive", "logit", Range::any(), "VH-TACTICS: the drive option's base score").optional(),
        r("pack.tactics.drive_bonus", "logit", Range::any(), "VH-TACTICS: ...plus this per sign the target is driveable (running, young, lame, isolated)").optional(),
        r("pack.tactics.w_cut_off", "logit", Range::any(), "VH-TACTICS: the cut-off option's base score").optional(),
        r("pack.tactics.cut_bonus", "logit", Range::any(), "VH-TACTICS: ...plus this per reason (young or running to adults; a packmate driving)").optional(),
        r("pack.tactics.w_intercept", "logit", Range::any(), "VH-TACTICS: the intercept option's score").optional(),
        r("pack.tactics.w_encircle", "logit", Range::any(), "VH-TACTICS: the encircle option's score (a kicker at bay)").optional(),
        r("pack.tactics.w_harry", "logit", Range::any(), "VH-TACTICS: the harry option's score (encircled, an opening)").optional(),
        r("pack.tactics.role_damp", "logit", Range::any(), "VH-TACTICS: off an option a packmate already takes").optional(),
        r("pack.tactics.cue_caller_m", "m", nonneg, "VH-TACTICS: a packmate in sight within this of where a hunt cue came from is its caller").optional(),
        r("pack.tactics.foreign_ground_risk", "meals", nonneg, "BONDS: a chase's value carries this cost while the hound stands on foreign ground (fresh marks of others, none of its own group's)").optional(),
        r("pack.tactics.cue_heading_deg", "deg", nonneg, "VH-TACTICS: a hearer adopts a prey only with the caller seen heading at it within this").optional(),
        r("pack.tactics.howl_keep_s", "s", nonneg, "VH-TACTICS: it remembers where a regroup howl came from this long").optional(),
        r("pack.tactics.follow_m", "m", nonneg, "VH-TACTICS: a call from within this is not worth walking to").optional(),
        r("pack.tactics.den_howl_s", "s", nonneg, "VH-TACTICS: a hungry hound at its den howls at most this often (0: never)").optional(),
        r("pack.tactics.substitute_p_kill", "chance", fraction, "VH-TACTICS: a young body in the capsule with a one-hound p_kill of at least this may be struck in place of the target").optional(),
        r("pack.tactics.time_strikes", "switch", fraction, "VH-FIX: with its target in the capsule, a hound strikes only when the lunge it would start now lands on the target as it senses it moving (false: at once)").optional(),
        r("pack.tactics.lead_close", "switch", fraction, "VH-FIX: the last metres' approach adds a moving target's sensed pace away from the hound, so it closes on a fleeing body instead of trailing it (false: the plain approach)").optional(),
        r("pack.tactics.kill_site_m", "m", nonneg, "VH-TACTICS: a carcass within this of the target's last-known point, the target gone from its senses, is its kill").optional(),
        r("pack.tactics.hold_term_share", "fraction of gestation", fraction, "BONDS-STAY: a carrier with this share or less of its gestation left holds its den (with whelp_at_den): hungry, it does not leave to hunt or patrol, only in its emergency, and is fed there by its packmates, as a mother with young under the travel age is (0: no carrier holds; 1: the whole gestation)").optional(),
        r("pack.tactics.meet_m", "m", nonneg, "BONDS P4: a grown hound that senses a grown Veilhound not of its pack by odour (a neighbour or stranger) within this starts a meeting with the nearest").optional(),
        r("pack.tactics.display_s", "s", nonneg, "BONDS P4: ...it displays (stands facing it, a regroup howl as it starts) this long before it may strike one facing it or chase one out of touch; BONDS-CHASE: one it sees breaking off (turned away) ends the display and is chased at once").optional(),
        r("pack.tactics.yield_ratio", "ratio", nonneg, "BONDS P4: ...at every step it yields (breaks off home, writes the other a rival it lost to) while its resolve is under this x the other side's apparent strength (resolve_ally, + resolve_old for an old one, per grown opponent sensed, x its length over the hound's)").optional(),
        r("pack.tactics.chase_max_m", "m", nonneg, "BONDS-RESOLVE: ...one that does not yield chases the other anywhere, no farther than this from where the chase began, and strikes it in touch").optional(),
        r("pack.tactics.chase_speed", "fraction", fraction, "BONDS-CHASE: ...at this fraction of the way from its cruise (0) to its sprint (1); a placeholder: the higher, the more dangerous the chase (0: an unhurt hound breaking off at its sprint is not caught)").optional(),
        r("pack.tactics.resolve_den", "resolve", nonneg, "BONDS P4: resolve added with its den within 2 x den_radius_m").optional(),
        r("pack.tactics.resolve_young", "resolve", nonneg, "BONDS P4: resolve added with its own dependent young sensed").optional(),
        r("pack.tactics.resolve_meat", "resolve", nonneg, "BONDS-RIVAL-MEAT: resolve added with its mouth on the meat (a usable carcass under its mouth from where it stands, facing it; eating now or not); unlike the den it shows, so it also counts on the other side for an opponent that sees it so (whoever is back on the meat first holds it)").optional(),
        r("pack.tactics.resolve_ally", "resolve", nonneg, "BONDS-RESOLVE: resolve added for the hound itself and per grown packmate sensed (a packmate x its length over the hound's, BONDS-BATCH3); also each grown opponent's weight in the other side's apparent strength (where it stands does not count)").optional(),
        r("pack.tactics.resolve_old", "resolve", nonneg, "BONDS-RESOLVE: an old grown hound (itself, a packmate or an opponent) counts this much more than resolve_ally on its side").optional(),
        r("pack.tactics.old_age", "x independence age", nonneg, "BONDS-RESOLVE: a grown hound is old from this many times pack.independence_age_s of age (its age since birth: its age on arrival and its time here)").optional(),
        r("pack.tactics.resolve_wound_half", "wound", Range::positive(), "BONDS P4: resolve x 0.5^(own wound / this)").optional(),
        r("pack.tactics.rival_factor", "fraction", fraction, "BONDS P4: resolve x (1 + this) against a rival it beat, x (1 - this) against one it lost to").optional(),
        r("pack.tactics.rival_keep_s", "s", nonneg, "BONDS-RIVAL: a hound in a meeting it has not yielded that no longer senses its rival keeps the meeting this long from when it last sensed it, standing and turning to face where it last sensed it (its eating waits); a placeholder (0: the meeting ends at once)").optional(),
        r("pack.tactics.yield_keep_off_s", "s", nonneg, "BONDS-RIVAL-MEAT3: for this long after it yields, while it senses the one it yielded to, a hound does not come within meet_m of it (inside it breaks off again; within a body length beyond it stands facing it); its real need (reserve under border_cross_reserve) ends it early; a placeholder (0: it may come straight back)").optional(),
        r("pack.tactics.keep_off_max", "records", nonneg, "VH-POINTS: the most yield records a hound holds at once, each kept off as yield_keep_off_s says and ending by its own clock (all at its real need); a new yield with this many held drops the oldest; read as 1 to 8 (1: the latest yield only); a placeholder").optional(),
        r("pack.tactics.feed_carrier", "switch", fraction, "BONDS-CARRIER: a giver home at its den feeds a hungry grown packmate carrying a litter there (BONDS-STAY: or a nursing mother, young under the travel age) by the paths, floors and ration that feed a wounded one, after the begging pups and before the wounded (false: only pups and the wounded)").optional(),
        r("pack.tactics.search_reserve", "fraction of reserve cap", fraction, "BONDS-GORGE: a hound whose appetite is open (empty stomach or eating latch) gets up to look for food (stays up or wakes out of its hours, patrols) only while its reserve, less what it holds back, is under this share of its cap; at or above it rests on an empty stomach (1: any reserve short of full; 0: only its emergency)").optional(),
        r("pack.tactics.border_cross_reserve", "fraction of reserve cap", fraction, "BONDS-BATCH2: a searching or patrolling hound standing on ground freshly marked by another pack (and not by its own) turns back home and patrols elsewhere while its reserve, less what it holds back, is at or above this share of its cap; under it, it crosses (0: never crosses; 1: crosses unless its reserve is full). VH-POINTS: a walk to a pack call (howl or cue) keeps off too, and does not set out for a place that reads foreign, except toward its own den or its own dependent young. A prey chase, a meeting, the walk home and a hound whose own den reads foreign are not turned back").optional(),
        r("pack.tactics.lean_reserve", "fraction of reserve cap", fraction, "BONDS-ODOUR: a parent at a kill whose reserve, less what it holds back, is under this share of its cap is lean and warns off a grown young of its own by display, never a strike (0: never lean)").optional(),
        r("pack.tactics.lean_warn_m", "m", nonneg, "BONDS-ODOUR: a lean parent at a kill warns off a grown young of its own (by the pedigree) within this").optional(),
        r("pack.tactics.lean_warn_hold_s", "s", nonneg, "BONDS-ODOUR: a warned grown young keeps clear of its lean parent (beyond 1.5 x lean_warn_m) for this long after the last warning it saw; it stays of the pack").optional(),
        // BONDS stage 1 (`crate::Social`, the bond plan of 2026-12-04): the Veilhound's only,
        // `None` on the others. Time knobs are world days (`life.ecological_day_s`).
        r("social.bond_slots", "slots", nonneg, "BONDS: the most bodies one remembers (a capacity and the cost bound)").optional(),
        r("social.bond_near_m", "m", nonneg, "BONDS: a sensed relative this near, both calm, counts as time together").optional(),
        r("social.familiar_after_days", "world days", Range::positive(), "BONDS: time together that takes a stranger's tie towards group_level (s <- s + dt / this x w x (1 - s)); the social dial scales it by at most its amplitude").optional(),
        r("social.half_fade_days", "world days", Range::positive(), "BONDS: half-life of a tie while apart, applied when the slot is read").optional(),
        r("social.together_rest_weight", "x time together", nonneg, "BONDS: resting or eating within bond_near_m counts this many times plain time together").optional(),
        r("social.care_weight", "x time together", nonneg, "BONDS: each tick of a food transfer counts this many times time together, on both care ties").optional(),
        r("social.familiar_level", "strength 0-1", fraction, "BONDS: a tie at or above this is not a stranger's; a full table replaces its weakest slot only below this").optional(),
        r("social.group_level", "strength 0-1", fraction, "BONDS: a dependent young's care tie never reads under this while it is dependent").optional(),
        r("social.bond_drop", "strength 0-1", fraction, "BONDS: a tie faded under this frees its slot").optional(),
        r("social.birth_bond", "strength 0-1", fraction, "BONDS: the carrier's and the newborn's tie at birth").optional(),
        r("social.birth_bond_others", "strength 0-1", fraction, "BONDS: the newborn's tie with its carrier's mate").optional(),
        r("social.littermate_bond", "strength 0-1", fraction, "BONDS: littermates' tie at birth").optional(),
        r("social.pair_level", "strength 0-1", fraction, "BONDS: a companion's tie needed to court it").optional(),
        r("social.pair_check_s", "s", nonneg, "BONDS: how often an unpaired grown adult weighs its candidates").optional(),
        r("social.kin_close_r", "relatedness", fraction, "BONDS: a candidate this related or more waits for kin_patience_days").optional(),
        r("social.kin_bar_r", "relatedness", fraction, "BONDS-ODOUR: a candidate this related or more (parent and young, full siblings at 0.5) is never taken as a mate").optional(),
        r("social.kin_known_r", "relatedness", fraction, "BONDS-ODOUR: kin this related or more is known for life by the pedigree: a known neighbour, never a stranger (in another pack it still meets the full ladder)").optional(),
        r("social.kin_patience_days", "world days", nonneg, "BONDS: time unpaired as an adult before a close relative is accepted").optional(),
        r("social.mate_recent_days", "world days", nonneg, "BONDS: a conception needs the mate met within this").optional(),
        r("social.orphan_days", "world days", nonneg, "BONDS: a dependent that met no carer this long follows any grown body of its lineage").optional(),
        r("social.den_forget_days", "world days", nonneg, "BONDS: a den not slept at this long is forgotten").optional(),
        r("social.den_term_share", "share of a gestation", fraction, "BONDS-DENS: a carrier's den is active (its packmates without a litter of their own converge on it) once at most this share of its gestation is left; dependent pups make a den active too").optional(),
        r("social.abundance_reserve_fraction", "fraction of the reserve cap", fraction, "BONDS-SECOND: a grown Veilhound's tick counts as abundant while its reserve is at least this share of its cap and it is not hungry; a pair conceiving while another pair's brood is in its pack, or leaving the family den to found its own, needs both mates in abundance").optional(),
        r("social.abundance_days", "world days", nonneg, "BONDS-SECOND: the span abundance is read over (one big meal is not abundance)").optional(),
        r("social.abundance_share", "share of the span", fraction, "BONDS-SECOND: a Veilhound is in abundance when at least this share of the last abundance_days was abundant (0 lifts the gate)").optional(),
        r("social.mark_cell_m", "m", Range::positive(), "BONDS: side of a scent-mark cell (columns, x wraps, height ignored); a changed value drops the laid marks").optional(),
        r("social.mark_half_life_days", "world days", Range::positive(), "BONDS: read-time half-life of a scent mark; marks never diffuse").optional(),
        r("social.mark_fresh", "fraction", fraction, "BONDS: a mark counts while its fade is above this").optional(),
        r("social.mark_refresh_days", "world days", nonneg, "BONDS: a body re-marks its own cell no sooner than this").optional(),
        r("social.found_den_spacing_m", "m", nonneg, "BONDS: founding and arrival place a new group's den at least this far from the dens living bodies remember").optional(),
        r("social.odour_match", "overlap 0-1", fraction, "BONDS-ODOUR: two Veilhounds are one pack when their odours overlap (over keys, the smaller weight) at least this much").optional(),
        r("social.odour_take_days", "world days", nonneg, "BONDS-ODOUR: a hound asleep beside sleeping kin moves its odour toward theirs by its sensing interval over this (sensed sleep); alone or awake its odour never changes").optional(),
        // TEMPERAMENT (`temperament::TemperamentTable`, design/temperament-2026-10-18.md §0);
        // `temperament.inherit` is a switch: no row.
        r("temperament.amplitude.bold", "share of the knob", fraction, "TEMPERAMENT: a bold-shy score of +-1 shifts each knob it maps (flight and calm distances, the defence's weights, a hound's test, commitment and give-up) by up to this share of itself (0: inert)").prov("decision"),
        r("temperament.amplitude.social", "share of the knob", fraction, "TEMPERAMENT: a social-loner score of +-1 shifts each knob it maps (herd comfort and pull, the young's roam and excursions, the nursing leash, curiosity) by up to this share of itself (0: inert)").prov("decision"),
        r("temperament.amplitude.restless", "share of the knob", fraction, "TEMPERAMENT: a restless-patient score of +-1 shifts each knob it maps (rest bouts, pauses, deep sleep, ambush waits, commitment, patch leaving) by up to this share of itself (0: inert)").prov("decision"),
        r("temperament.nudge_sd", "score (-1..+1)", nonneg, "TEMPERAMENT: a newborn copies its mother's (or its clutch's) score plus a Gaussian nudge of this sd, clamped to -1..+1 (0: an exact copy)").prov("decision"),
        r("temperament.fresh_share", "chance per birth", fraction, "TEMPERAMENT: a birth draws fresh scores (uniform over -1..+1) instead of inheriting at this chance (fresh blood; 1: every birth fresh)").prov("decision"),
        r("temperament.scale.commit_value", "meals", nonneg, "TEMPERAMENT: a hound's chase threshold (pack.tactics.commit_value) moves by amplitude.bold x score x this, lower for a bold hound"),
        r("temperament.scale.give_up_value", "meals", nonneg, "TEMPERAMENT: a hound's give-up value (pack.tactics.give_up_value) moves by amplitude.bold x score x this, lower for a bold hound"),
        // The counter-strike (`Counter`, HUNT-ESCAPE): the lanternjaw's only, `None` on the others.
        r("counter.reach", "m", nonneg, "HUNT-ESCAPE: a grown body answers a strike whose jaw ends within this of its footprint").optional(),
        r("counter.damage", "wound at equal size", nonneg, "HUNT-ESCAPE: the answer wounds the attacker damage x (S_self / S_attacker) x (1 - its armour)").optional(),
        r("counter.cost", "s of awake upkeep", nonneg, "HUNT-ESCAPE: the answer's cost to the answering body").optional(),
    ]
}

fn rows() -> Vec<Row> {
    let mut rows: Vec<Row> = species_rows().into_iter().map(|row| row.under("fauna.frondgrazer")).collect();
    for f in Founder::ALL {
        let at = format!("fauna.founders.{}", f.name());
        rows.extend(species_rows().into_iter().map(|row| {
            let row = match (f, row.path.as_str()) {
                (Founder::Lanternjaw, "reproduction.birth_interval_s") => {
                    row.search(300.0, 86400.0).retired(&[7200.0])
                }
                (Founder::Lanternjaw, "reproduction.egg_organic") => row.retired(&[0.156]),
                _ => row,
            };
            row.under(&format!("{at}.core"))
        }));
        rows.extend(founder_rows().into_iter().map(|row| {
            let row = match (f, row.path.as_str()) {
                (Founder::Seedporter, "grooming.groom_s") => row.retired(&[10.0]),
                (Founder::Seedporter, "nursing.nurse_rate_per_s") => row.retired(&[2e-4]),
                (Founder::Chorister, "pack.provision_rate_per_s") => row.retired(&[0.01, 1.6e-4]),
                (Founder::Chorister, "gut.mass_exponent") => row.retired(&[0.75]),
                (Founder::Chorister, "yield_by_food.*") => row.retired_at(&["carrion"], &[0.5, 0.6]),
                (Founder::Blind, "yield_by_food.*") => row
                    .retired_at(&["carrion"], &[0.5])
                    .retired_at(&["litter"], &[0.5])
                    .prov("ECO-REBALANCE working default 2026-12-11"),
                (Founder::Capgnawer, "yield_by_food.*") => row
                    .retired_at(&["cap_tissue"], &[0.5])
                    .prov("ECO-REBALANCE working default 2026-12-11"),
                (Founder::Colony, "yield_by_food.*") => row.retired_at(&["carrion"], &[0.5]),
                (Founder::Seedporter, "yield_by_food.*") => row
                    .retired_at(&["carrion"], &[0.5])
                    .retired_at(&["larva"], &[0.5]),
                _ => row,
            };
            row.under(&at)
        }));
        rows.extend(crate::brain_knobs::arbitration_rows(&format!("{at}.brain")));
    }
    rows.extend(knob_rows());
    rows.extend([
        r("fauna.hatch_chance_per_dusk", "probability per dusk", Range::fraction(), "a dormant egg past its footfall gate hatches at one dusk"),
        r("fauna.parasite_attach_radius_m", "m", Range::nonneg(), "host search radius from a hatching egg").search(0.099, 2.0).grade("N").retired(&[0.75]),
        r("fauna.parasite_max_per_host", "count", Range::nonneg(), "riders one host carries (0: no hatchling rides; with hatch_quest off, dormant eggs never hatch)")
            .search(0.0, 4.0).grade("N"),
        r("fauna.parasite_take_body_per_day", "rider's own body per ecological day", Range::nonneg(), "LANTERNJAW-LIFE: a rider's take withdrawn from its host; grows with the rider")
            .search(0.01, 8.0).log().grade("N").retired(&[4.0]),
        r("fauna.parasite_host_bear_per_day", "host body per ecological day", Range::nonneg(), "LANTERNJAW-LIFE: the most a host gives a rider; a rider wanting more has outgrown it and drops off, a host that cannot bear a hatchling is no host")
            .search(0.01, 2.0).log().grade("N").retired(&[1.8]),
        r("fauna.parasite_detach_body_fraction", "fraction of lineage body_max", Range::closed(0.0, 1.0).open_lo(), "a rider drops off at this size")
            .search(0.05, 0.5).grade("N").retired(&[0.28]),
        // LJ-HOSTSWITCH (Wrysk 2026-10-10: an outgrown larva looks for a bigger host).
        r("fauna.parasite_switch", "switch", Range::fraction(), "LJ-HOSTSWITCH: a rider that outgrew its host below drop-off size looks for one that bears it before going free (false: it goes free)")
            .grade("N").prov("decision").optional(),
        r("fauna.parasite_switch_radius_m", "m", Range::nonneg(), "LJ-HOSTSWITCH: how far an outgrown rider senses a host that bears it and walks to it")
            .search(1.0, 8.0).grade("N").retired(&[3.0]),
        r("fauna.parasite_switch_give_up_s", "s", Range::nonneg(), "LJ-HOSTSWITCH: how long an outgrown rider looks for a new host before going free")
            .search(60.0, 3600.0).log().grade("N").retired(&[600.0]),
        r("fauna.parasite_tissue_yield", "fraction retained", Range::fraction(), "host meal incorporated by the rider; the remainder is egested"),
        r("fauna.hatchling_carcass_range_fraction", "fraction of scan radius", Range::fraction(), "lanternjaw carcass detection at hatch, rising with structure to adult range"),
        r("fauna.hatchling_carrion_throughput_fraction", "fraction of gut throughput", Range::fraction(), "lanternjaw meat digestion at hatch, rising with structure to ordinary size-adjusted throughput"),
        // ECO-LJ-GROW (2026-12-02): the first instar ends at the shedding size, not at breeding size.
        r("fauna.hatchling_ramp_end_fraction", "fraction of lineage body_max", Range::fraction(), "ECO-LJ-GROW: lanternjaw structure at which the two hatchling fractions reach the adult's, clamped to breeding size (1: C's ramp to breeding size)")
            .search(0.05, 0.35).grade("N"),
        // LJ-QUEST (Wrysk 2026-10-27, "yes do A": a hostless hatchling looks for a host, then lives free).
        r("fauna.hatch_quest", "switch", Range::fraction(), "LJ-QUEST: an egg that hatches with no host in contact hatches anyway and looks for one by LJ-HOSTSWITCH's rule, then lives free (false: it stays in the bank)")
            .grade("N").prov("decision").optional(),
        r("fauna.lineage_body_ceiling", "bodies", Range::nonneg(), "COMPUTE GUARD, not ecology: living bodies a lineage may hold before breeding is refused and logged (0 off)")
            .grade("N").prov("decision"),
        // ROUTE-WALK: the live walking route graph (pack routes, the patrol, hunting).
        r("fauna.route_clearance_m", "m", Range::nonneg(), "ROUTE-WALK: slack added to the adult footprint radius where the live route graph judges a body stands and steps (0: the bare disc the motor walks with)")
            .grade("N"),
        r("fauna.route_line_clearance_m", "m", Range::nonneg(), "ROUTE-WALK: slack added to the adult footprint radius at every node and edge a straight-line shortcut on the route graph crosses")
            .grade("N"),
    ]);
    rows
}

/// The rows of [`crate::FaunaConfig`]'s grouped knobs (`predation`, `life`, `cue`,
/// `teachers`, `founding`; package R2-fauna): units and meanings from the field docs,
/// ranges the smallest that keep the rule defined, search intervals plausible bounds
/// around today's value (`placeholder` unless the design note pins the number).
fn knob_rows() -> Vec<Row> {
    let nonneg = Range::nonneg();
    let pos = Range::positive();
    let fraction = Range::fraction();
    let mut rows = Vec::new();

    // `fauna.colony.*` (COLONY C1, `design/colony-plan-2026-10-18.md` §3): the tree-guard
    // colony's numbers, the model's values (`runs/bw-colony/recommended.txt`, plan §3),
    // read by the colony phase (`crate::colony::step`, COLONY C2/C3) and only by colony
    // bodies.
    let c = |path: &str, unit: &'static str, range: Range, what: &'static str| {
        r(&format!("fauna.colony.{path}"), unit, range, what)
    };
    rows.extend([
        c("attack_m2_per_h", "leaf m2 per worker-hour", nonneg, "COLONY: search rate per worker (the Holling a)"),
        c("handling_s", "s per larva", nonneg, "COLONY: handling time per larva (the Holling Th)"),
        c("colony_yield", "brood org per larva org", nonneg, "COLONY: brood made per organic unit of larva killed"),
        c("worker_organic", "org-units", pos, "COLONY: one worker's organic matter; body = workers x this"),
        c("worker_death_per_s", "1/s", nonneg, "COLONY: worker turnover, the colony's upkeep"),
        c("brood_s", "s", nonneg, "COLONY: the brood lag, three stages of brood_s / 3"),
        c("sap_workers_per_m2", "workers per leaf m2", nonneg, "COLONY: the sap or fruit top-up"),
        c("forage_m", "m", nonneg, "COLONY: its reach, wrapped horizontal distance from the nest"),
        c("vine_efficiency", "fraction", fraction, "COLONY: efficiency on a host in reach other than its own"),
        c("min_workers", "workers", pos, "COLONY: the floor; body_min = min_workers x worker_organic"),
        c("split_workers", "workers", nonneg, "COLONY: above this its excess fills the swarm pool"),
        c("found_workers", "workers", pos, "COLONY: a pool of this many founds one daughter"),
        c("world_found_workers", "workers", pos, "COLONY: a world-founded colony's workers"),
        c("swarm_per_h", "1/h", nonneg, "COLONY: share of the excess over the split moved to the pool an hour"),
        c("deter_below", "fraction", fraction, "COLONY: the heuristic defends a bitten crown under this foliage fraction"),
        c("deter", "fraction", fraction, "COLONY: share of a foliage bite a defended crown withholds"),
        c("leaf_m2_per_foliage", "leaf m2 per kg dry foliage", nonneg, "COLONY: leaf area per kg dry edible foliage (1.0 kg per unit x SLA 13 m2/kg: a full vaulttree's 4.2 kg is 54.6 m2)").prov("derived"),
        c("bud_range_m", "m", nonneg, "COLONY: how far a bud may go (0: anywhere, nearest first)"),
        c("big_vine_leaf", "x full vaulttree crown foliage", nonneg, "COLONY: a non-dormant vine this leafy (leafiness x leaf_mass) is founded and budded on; against a full crown's edible foliage from the flora config (alpha x wood_max x (1 - graze_refuge)), so vine colonies exist before any crown"),
        c("defend_cost", "workers per deterred bite", nonneg, "COLONY C4: the workers a defending colony loses per foliage bite its crown deters (to the host's litter); defence costs only where it deters (plan §12.3)"),
        // `found_per_host` (world founding per host, on by default) is a switch: no row.
        c("hunt_home_only", "switch", fraction, "RS-RIMLING (plan §2 Eaters: the tree-guard takes young on its own anchored tree only, never soil eggs or neighbours'): a colony hunts the larvae on its home host alone (false: every host in its territory within forage_m, the rule before)").prov("decision"),
    ]);

    // `fauna.settlement.*` (colony P1 CONTRACT, `design/colony-p1-plan-2026-10-21.md` §3.1):
    // the settler colony's numbers, read only by the colony layer. Interim engineering values.
    let s = |path: &str, unit: &'static str, range: Range, what: &'static str| {
        r(&format!("fauna.settlement.{path}"), unit, range, what).grade("N")
    };
    rows.extend([
        s("edit_period_s", "s", pos, "COLONY P1: colony cell edits flush as one batch at most this often, on the tick clock"),
        s("flush_max_cells", "cells", pos, "COLONY P1: cells one terrain flush writes at most (the rest wait: the backlog)"),
        s("flush_max_chunks", "edit chunks", pos, "COLONY P1: dirty 32-column edit chunks one flush touches at most"),
        s("occupied_retry_s", "s", nonneg, "COLONY P1: a cell op that would seal an animal waits this long (Occupied), then is refused"),
        s("route_fields_max", "fields", pos, "COLONY P1: route fields kept for active destinations; least recently used evicted"),
        s("work_search_steps", "route steps", pos, "COLONY P1: how far the assignment pass searches outward from an idle colonist for work"),
        s("blocked_after_s", "s", nonneg, "COLONY P1: an open designation nobody takes shows its most common blocked reason after this"),
        s("yield_hold_s", "s", nonneg, "COLONY P1: a fleeing colonist keeps its job's reservations this long, then releases them"),
        s("reach_m", "m", pos, "COLONY P1: how far from a target a colonist works it, sets a carry down or picks one up"),
        s("pursue_steps", "route steps", pos, "COLONY P1: how far ahead along its route a travelling colonist steers"),
        s("store_organic", "org-units", nonneg, "COLONY P1 FOOD-STAPLE: a store's capacity for fruit, wood, meat and meals"),
        s("store_cells", "cells", nonneg, "COLONY P1 FOOD-STAPLE: a store's capacity for stone and spoil"),
        s("trip_margin", "x trip cost", nonneg, "COLONY P1 FOOD-STAPLE: a food or wood trip is worth the walk while yield x take >= this x its upkeep and motor cost"),
        s("travel_progress_s", "s", pos, "COLONY TRAVEL-ARRIVE: a travel whose route distance to its goal has not fallen by travel_progress_steps in this long drops its job (no_progress)"),
        s("travel_progress_steps", "route steps", pos, "COLONY TRAVEL-ARRIVE: how far a travel's route distance must fall within travel_progress_s"),
        s("travel_shun_s", "s", nonneg, "COLONY TRAVEL-ARRIVE: a colonist whose travel was dropped for no progress leaves that work this long before taking it again"),
        s("units.fruit", "org-units per item", pos, "COLONY P1 display: organic units in one fruit portion"),
        s("units.wood", "org-units per item", pos, "COLONY P1 display: organic units in one log"),
        s("units.stone", "cells per item", pos, "COLONY P1 display: cells in one stone"),
        s("units.meat", "org-units per item", pos, "COLONY P1 display: organic units in one meat portion"),
        s("units.meal", "org-units per item", pos, "Organic units of raw meat cooked into one meal, also the displayed portion"),
        s("units.spoil", "cells per item", pos, "COLONY P1 display: cells in one load of spoil"),
        s("units.water", "m3 per item", pos, "COLONY P1 display: cubic metres in one water load"),
        s("gather.fruit_s_per_org", "s per org-unit", nonneg, "COLONY P1 J-GATHER: work seconds per organic unit of fruit picked off a stand or a vine face"),
        s("gather.wood_s_per_org", "s per org-unit", nonneg, "COLONY P1 J-GATHER: work seconds per organic unit of dead wood gathered"),
        s("gather.carry_body_fraction", "x body", pos, "COLONY P1 FOOD-STAPLE: a carrier's load (gather, and a butcher's cut), organic units, as a share of its own body"),
        s("gather.wood_yield", "fraction", nonneg, "COLONY P1 FOOD-STAPLE: what an organic unit of dead wood is worth on the trip's scale (food counts at its eater's yield)"),
        s("sleep.go_below", "fraction", fraction, "COLONY P1 J-GATHER: an idle colonist with a shelter heads there while its lineage's waking chance is below this"),
        s("landing.party", "colonists", pos, "LANDING-PROVISIONS: colonists a landing brings unless told otherwise (Wrysk: start with 3)"),
        s("landing.provisions_days", "world days", nonneg, "LANDING-PROVISIONS: world days (the day clock's day) of meals the landing's store holds for its party, meat sized from the colonist's awake upkeep"),
        s("landing.film_sheets", "sheets", nonneg, "CRAFT-SIM: sheets of plastic film (the ship's goods) the landing brings in its store with the food; a cistern's liner uses them"),
        s("landing.scrap_metal_pieces", "pieces", nonneg, "CRAFT-SIM: pieces of scrap metal (the ship's goods) the landing brings in its store with the food; a grill's grate uses them"),
        s("stations.rack_keep_days", "world days per colonist", nonneg, "STATIONS-A: a new hunter's rack's keep-this-much-meat dial: its post is open while the stores hold less meat than this many days of a colonist's meat per standing colonist"),
        s("stations.posts_per_level", "posts", pos, "STATIONS-A: posts each upgrade level of a station adds (a level-1 rack has this many)"),
        s("stations.party_max", "colonists", pos, "HUNT-PARTY: the largest hunt party a rack's holder musters, itself included; it weighs each quarry at parties of 1 up to this, never more than the colonists free to come"),
        s("stations.muster_s", "s", nonneg, "HUNT-PARTY: game seconds a mustering hunt party waits at the rack for its seats to fill; then the order closes, its joiners go free, and the holder sets the quarry aside until its next hunt"),
        s("beacons.crew", "orders", pos, "BEACONS: the crew a new beacon gets unless set: how many of its own orders it keeps open or taken at once"),
        s("beacons.scan_s", "s", nonneg, "BEACONS: how often a beacon looks for new targets nearest its centre within its radius (0: every boundary)"),
        s("beacons.stale_s", "s", nonneg, "BEACONS no stall: a beacon's order left open this long while a free colonist searched for work and did not take it is withdrawn, its crew slot to the next target"),
        s("beacons.skip_s", "s", nonneg, "BEACONS: a withdrawn target (stale or cancelled) is skipped by its beacon's scans this long"),
        s("beacons.gather_sites", "sites", pos, "BEACONS: the nearest stocked sites one gather order of a beacon names (a trip takes from them nearest first)"),
        s("plan.piece_cols", "columns", pos, "PLAN-LAYER: a plan piece's edge; each square tile's diff is one Dig order and one plan building, so several colonists work one plan at once"),
        s("plan.crews", "orders", pos, "PLAN-LAYER: Build orders each piece's plan building keeps while it has cells to build (one colonist works each)"),
        s("plan.edit_max_cells", "cells", pos, "PLAN-LAYER: the most cells one plan edit may set, clear or re-dot"),
        s("pile.footprint_m", "m", pos, "DIRT-PILE: a covered dirt pile's square footprint edge on flat dry ground (whole cells, at least one)"),
        s("pile.rise", "rise per run", nonneg, "DIRT-PILE: the heap's slope: a cell k levels up only k / rise cells or more in from the footprint's edge (tan 35 deg, loose soil's angle of repose)"),
        s("pile.take_s", "s", nonneg, "DIRT-PILE: work seconds to take one cell off a pile's top (much shorter than dig.dig_soil_s)"),
        s("pile.max_piles", "piles", nonneg, "DIRT-PILE: the most piles the colony keeps; a full pile gets another beside it until this many"),
        s("pile.search_m", "m", nonneg, "DIRT-PILE: how far from the first store the colony looks for a pile's footprint, nearest first"),
        s("pile.gap_m", "m", nonneg, "DIRT-PILE: the clear walkway kept round a pile's footprint (no building, plan cell, order cell or other pile)"),
        s("pile.retry_s", "s", nonneg, "DIRT-PILE: after a placement found no footprint, seconds before it looks again"),
        s("latrine.max_hold_days", "world days", pos, "LATRINE: a colonist holding anything this long needs to go however little it holds (Wrysk: at least once a game day)"),
        s("latrine.urgent_after_s", "s", nonneg, "LATRINE: game seconds a due need waits for the colonist's job to end before it is urgent and the colonist drops its work"),
        s("latrine.hold_s", "s", nonneg, "LATRINE: game seconds an urgent colonist has to reach its place before it goes where it stands (an accident)"),
        s("latrine.use_s", "s", nonneg, "LATRINE: game seconds going takes (latrine, away from camp, or where it stands by choice)"),
        s("latrine.away_m", "m", nonneg, "LATRINE: with no latrine in reach, the nearest reachable dry ground at least this far from every store and camp building, off plan cells and blueprints"),
        s("latrine.users", "colonists", pos, "LATRINE: colonists one latrine takes at once (others go to the next latrine, or away)"),
        s("latrine.screen_cells", "cells", nonneg, "LATRINE: timber cells a latrine blueprint stacks behind its floor face (its interim screen; 0: complete at once)"),
        s("cistern.inner_x", "cells", pos, "CISTERN-3: the lined pit's inside along x (its capacity is inner_x x inner_z x depth cells of water)").retired(&[2]),
        s("cistern.inner_z", "cells", pos, "CISTERN-3: the lined pit's inside along z").retired(&[2]),
        s("cistern.depth", "cells", pos, "CISTERN-3: the courses of water the lined pit holds, all below the ground face it is placed on (its liner floor lies one course lower)"),
        s("cistern.load_m3", "m3", nonneg, "CISTERN-3: water one fetch trip carries (a 5 L jug from the ship's stock)").retired(&[0.0005]),
        s("cistern.fill_s", "s", nonneg, "CISTERN: game seconds a colonist takes to fill its vessel at the water's edge"),
        s("cistern.film_sheet_m2", "m2 per sheet", nonneg, "CRAFT-SIM: liner area one sheet of film covers; a cistern needs its liner's area over this, rounded up, in sheets (0: no film)"),
        s("thirst.drink_m3_per_day", "m3 per colonist-day", nonneg, "CISTERN-3: what one colonist drinks in a world day, its thirst's rate (Wrysk 2026-12-08: about 3 l, a working colonist in the heat)").retired(&[0.001725]),
        s("thirst.drink_days", "days of need", nonneg, "CISTERN-2: a colonist this many days of water short goes to drink at the nearest reachable water (about five hours of a person's day)"),
        s("thirst.weak_days", "days of need", nonneg, "CISTERN-2: a colonist this many days without water weakens (one Earth day at the 1.5x metabolic clock)"),
        s("thirst.lethal_days", "days of need", pos, "CISTERN-2: a colonist this many days without water dies of thirst (three Earth days at the 1.5x metabolic clock)"),
        s("thirst.weak_slow", "fraction", fraction, "CISTERN-2: a colonist at the lethal point moves at 1 - this of its speed, rising from weak_days (a wound's wound_slow)"),
        s("goals.spears_per_colonist", "spears per colonist", nonneg, "GOAL-LINE: spears the demo's third goal (make spears) asks for, per colonist at landing, rounded up"),
        s("goals.dry_share", "fraction", nonneg, "GOAL-LINE: the demo's fourth goal fills the store and the cistern with the landing party's food and water for this share of the first dry season's days (Wrysk: about half)"),
        s("stations.rack_cells", "cells", nonneg, "STATIONS-A: timber cells a hunter's rack blueprint stacks on its floor face, built like wall cells (its interim stand-in block; 0: complete at once)"),
        s("landing.ready.reach_m", "m", nonneg, "SUMMON-READY: food within this horizontal distance of a landing site counts as in reach"),
        s("landing.ready.days", "world days", nonneg, "SUMMON-READY: world days of the party's food (provisions not counted) the reach must hold for a summon to unlock"),
        s("landing.ready.prey_take", "fraction", fraction, "SUMMON-READY: share of the standing huntable meat in reach (not carcasses) the party counts on"),
        s("landing.ready.prey_share", "fraction", fraction, "SUMMON-READY: least share of the need that must come from prey"),
        s("landing.ready.fruit_share", "fraction", fraction, "SUMMON-READY: least share of the need that must come from fruit (what the reach sets over the days)"),
        s("landing.ready.born_share", "fraction", fraction, "SUMMON-GROWN: least share of all huntable bodies in the world born here rather than placed; 0 disables the gate"),
        s("landing.ready.site_step_m", "m", pos, "SUMMON-READY: spacing of the candidate landing sites the check weighs over dry land"),
        s("landing.ready.pack_clear_m", "m", nonneg, "SUMMON-2: a candidate landing site within this of a pack's den or any pack member (the Veilhound) is no landing site; interim from the Veilhound's pack.territory_radius_m"),
        s("landing.ready.prey_min_body_share", "fraction", nonneg, "SUMMON-2: prey a colonist can hunt has a body at least this share of the colonist's adult body_max; flyers never count"),
    ]);
    // `fauna.settlement.orders.*` (ORDERS-SIM-A): orders are offers, laid by drones. Interim.
    rows.extend([
        s("orders.levels", "dots", pos, "ORDERS-SIM-A: how many priority dot levels an order has (dots run 1..=levels)"),
        s("orders.normal", "dots", pos, "ORDERS-SIM-A: the dots a new order gets unless set (normal), within 1..=levels"),
        s("orders.allow_per_dot", "burden 0..1 per dot", nonneg, "ORDERS-SIM-A: each dot above normal adds this to every allowance (below normal takes it off)"),
        s("orders.danger_allow", "danger 0..1", nonneg, "ORDERS-SIM-A: the danger (fear, or a sensed threat's nearness to the work) a colonist accepts at normal dots; scaled by its bold score"),
        s("orders.hunger_allow", "hunger 0..1", nonneg, "ORDERS-SIM-A: the hunger (gut and reserve) a colonist accepts at normal dots"),
        s("orders.tired_allow", "tiredness 0..1", nonneg, "ORDERS-SIM-A: the tiredness (its hour to rest near: 1) a colonist accepts at normal dots"),
        s("orders.danger_radius_m", "m", nonneg, "ORDERS-SIM-A: a threat the colonist senses this near the work counts as danger, 1 on it to 0 here (0: never)"),
        s("orders.fled_memory_s", "s", nonneg, "FLEE-SITE: a colonist remembers a place it fled from this long; its danger there fades from the flight's end to none (0: no memory)"),
        s("orders.drone_speed_mps", "m/s", nonneg, "ORDERS-SIM-A: a drone's straight-line speed from the first store to a new order, which opens on arrival (0: at once)"),
    ]);
    // `fauna.settlement.dig.*` (colony P1 J-DIG-BUILD): dig, dump and build. Interim values; the
    // door's stock (`door.stock`: stone, spoil or wood) and the quicks' shelter wall
    // (`shelter_wall`: timber, stone or earth) are switches, no row.
    rows.extend([
        s("dig.dig_rock_s", "s per cell", nonneg, "COLONY P1: work to dig one rock cell (stone)"),
        s("dig.dig_soil_s", "s per cell", nonneg, "COLONY P1: work to dig one soil cell (spoil)"),
        s("dig.dig_built_s", "s per cell", nonneg, "COLONY P1: work to take one built cell (wall, door) back down"),
        s("dig.dump_s", "s per cell", nonneg, "COLONY P1: work to set one dumped cell"),
        s("dig.build_s", "s per cell", nonneg, "COLONY P1: work to build one blueprint cell from its supplied stock"),
        s("dig.load_cells", "cells", pos, "COLONY P1: cells of stone or spoil a colonist carries at most"),
        s("dig.load_wood", "org-units", pos, "COLONY P1: wood a colonist fetches at most for supply"),
        s("dig.crews", "designations", pos, "COLONY P1: how many colonists build one blueprint at once (its designations)"),
        s("dig.refusals_max", "ops", pos, "COLONY P1: refusals of one cell's op in a row before a job gives the cell up"),
        s("dig.walls.timber.per_m3", "org-units per m3", nonneg, "WALL-MATERIALS: timber wall's stock per m3 of wall (a grown vaulttree's wood per m3 of its woody parts)"),
        s("dig.walls.timber.work_s_per_unit", "s per org-unit", nonneg, "WALL-MATERIALS: timber wall's build work per unit of its stock (earth 1 : timber 1.5 : stone 4 per cell)"),
        s("dig.walls.timber.soak_life_s", "s of full soak", nonneg, "WALL-MATERIALS: timber wall cell's life soaked full (pore water above field capacity); 0 never wears"),
        s("dig.walls.timber.flow_life_s", "s of free water against it", nonneg, "WALL-MATERIALS: timber wall cell's life with free water at a face; 0 never wears"),
        s("dig.walls.timber.sleep_saving", "fraction of sleep upkeep", fraction, "WALL-MATERIALS: share of a sleeper's upkeep a complete timber shelter saves (comfort; proposal)"),
        s("dig.walls.stone.per_m3", "m3 dug rock per m3 (cells per cell)", nonneg, "WALL-MATERIALS: stone wall's stock per m3 of wall (dressed ashlar: a cell of rock a cell)"),
        s("dig.walls.stone.work_s_per_unit", "s per cell of rock", nonneg, "WALL-MATERIALS: stone wall's build work per unit of its stock (earth 1 : timber 1.5 : stone 4 per cell)"),
        s("dig.walls.stone.soak_life_s", "s of full soak", nonneg, "WALL-MATERIALS: stone wall cell's life soaked full (pore water above field capacity); 0 never wears"),
        s("dig.walls.stone.flow_life_s", "s of free water against it", nonneg, "WALL-MATERIALS: stone wall cell's life with free water at a face; 0 never wears"),
        s("dig.walls.stone.sleep_saving", "fraction of sleep upkeep", fraction, "WALL-MATERIALS: share of a sleeper's upkeep a complete stone shelter saves (comfort; proposal)"),
        s("dig.walls.earth.per_m3", "m3 dug soil per m3 (cells per cell)", nonneg, "WALL-MATERIALS: earth wall's stock per m3 of wall (rammed ~1.9 t/m3 over dug ~1.4 t/m3)"),
        s("dig.walls.earth.work_s_per_unit", "s per cell of spoil", nonneg, "WALL-MATERIALS: earth wall's build work per unit of its stock (earth 1 : timber 1.5 : stone 4 per cell)"),
        s("dig.walls.earth.soak_life_s", "s of full soak", nonneg, "WALL-MATERIALS: earth wall cell's life soaked full (pore water above field capacity); 0 never wears"),
        s("dig.walls.earth.flow_life_s", "s of free water against it", nonneg, "WALL-MATERIALS: earth wall cell's life with free water at a face; 0 never wears"),
        s("dig.walls.earth.sleep_saving", "fraction of sleep upkeep", fraction, "WALL-MATERIALS: share of a sleeper's upkeep a complete earth shelter saves (comfort; proposal)"),
        s("dig.wear_period_s", "s", pos, "WALL-MATERIALS: seconds between the colony's wear passes over its built walls"),
        s("dig.door.qty", "cells or org-units", nonneg, "COLONY P1 (Wrysk's Q3, interim stone): stock one door cell costs"),
        s("dig.shelter.inner_x", "cells", pos, "COLONY P1: the shelter's inside along x"),
        s("dig.shelter.inner_z", "cells", pos, "COLONY P1: the shelter's inside along z"),
        s("dig.shelter.headroom", "cells", pos, "COLONY P1: the shelter's headroom, floor to roof (8 for a 1 m colonist)"),
        s("dig.shelter.door_width", "cells", nonneg, "COLONY P1: the shelter's doorway across (0: the colonist's route disc plus one cell)"),
        s("dig.store_x", "cells", pos, "COLONY P1: a store's footprint along x"),
        s("dig.store_z", "cells", pos, "COLONY P1: a store's footprint along z"),
        s("dig.bench_x", "cells", pos, "COLONY P1: a workbench's footprint along x"),
        s("dig.bench_z", "cells", pos, "COLONY P1: a workbench's footprint along z"),
    ]);
    // `fauna.settlement.wood_meat.*` (colony P1 J-WOOD-MEAT): fell, hunt and butcher, and the
    // colonist's strike through the predators' machine. Interim values.
    rows.extend([
        s("wood_meat.fell_s", "s", nonneg, "COLONY P1: work at the stump before a stand is felled"),
        s("wood_meat.wood_load", "org-units", pos, "COLONY P1: a felled stand's wood is laid at the stump in loose loads of at most this"),
        s("wood_meat.meat_s_per_org", "s per org-unit", nonneg, "FOOD-STAPLE-3: work seconds at a carcass per organic unit of the cut it takes"),
        s("wood_meat.scavenge_radius_m", "m", nonneg, "COLONY P1 FOOD-STAPLE: a carcass pool this near a store on its ground gets a butcher designation by itself (0: never, the default since 2026-10-24: meat comes from hunts)"),
        s("wood_meat.scavenge_period_s", "s", pos, "COLONY P1 FOOD-STAPLE: how often the colony looks for carcass pools near its stores"),
        s("wood_meat.strike_ask_m", "m", pos, "COLONY P1: a hunter this near its prey faces it, closes straight and asks the act for a strike"),
        s("wood_meat.chase_forward", "x cruise", pos, "COLONY P1: a hunter's forward effort in the chase (above 1 a sprint, while its gait allows)"),
        s("wood_meat.hunt_give_up_s", "s", pos, "COLONY P1: a hunt runs this long before the hunter gives it up (the designation opens again)"),
        s("wood_meat.hunt_kin_radius_m", "m", nonneg, "HUNT-ODDS: a colonist weighing a hunt counts the quarry's kin it senses within this of the quarry in the fight (those that hunt colonists strike at the hunters; 0: the quarry alone)"),
        s("wood_meat.carcass_search_cells", "cells", nonneg, "COLONY P1: cells round the prey's last-seen face searched for its carcass after the kill"),
        s("wood_meat.meal_wood", "org-units", pos, "Wood burned to cook one portion"),
        s("wood_meat.meal_water_m3", "m3", pos, "Cooking water for one portion, drawn in the ship jug"),
        s("wood_meat.cook_s", "s", pos, "Work at the grill per meal"),
        s("wood_meat.raw_fullness", "fraction", fraction, "Raw meat accepted at or below this stomach fullness"),
        s("wood_meat.raw_share", "fraction", fraction, "Digestible share of a raw meat portion relative to cooked"),
        s("wood_meat.spear_wood", "org-units", pos, "Wood in one spear shaft"),
        s("wood_meat.spear_stone", "cells", pos, "Rock cells in one spear head"),
        s("wood_meat.spear_s", "s", pos, "Workbench time per spear"),
        s("wood_meat.spear_power", "wound per hit", pos, "Power of a hit with a held spear"),
        s("wood_meat.grate_scrap", "pieces", nonneg, "CRAFT-SIM: pieces of scrap metal in a grill's grate, brought to its site before its stones go up (0: none)"),
        s("wood_meat.strike.power", "wound per hit", nonneg, "COLONY P1: a colonist's landed hit wounds power x (S_colonist / S_prey) x (1 - armour)").retired(&[0.5, 0.008]),
        s("wood_meat.strike.reach_length_fraction", "x length", pos, "COLONY P1: a colonist's strike reach ahead of its hand"),
        s("wood_meat.strike.band_height_fraction", "x height", pos, "COLONY P1: the colonist's strike band over its standing surface"),
        s("wood_meat.strike.hand_forward_length_fraction", "x length", nonneg, "COLONY P1: the colonist's hand, ahead of its centre"),
        s("wood_meat.strike.windup_s", "s", pos, "COLONY P1: a colonist strike's windup (the strike machine's crouch)"),
        s("wood_meat.strike.lunge_s", "s", pos, "COLONY P1: a colonist strike's thrust"),
        s("wood_meat.strike.recovery_s", "s", nonneg, "COLONY P1: after a colonist's strike, no strike and half speed for this long"),
        s("wood_meat.strike.cost_s", "s of awake upkeep", nonneg, "COLONY P1: a colonist strike's cost, paid at the thrust, hit or miss"),
    ]);

    // `fauna.predation.*`: predation-and-flight §2.
    let p = |path: &str, unit: &'static str, range: Range, what: &'static str| {
        r(&format!("fauna.predation.{path}"), unit, range, what)
    };
    rows.extend([
        p("still_after_s", "s", nonneg, "a body is still once it has not moved this long").search(0.5, 10.0).prov("decision"),
        p("still_speed_bl_per_s", "body lengths/s", nonneg, "ground speed that counts as moving").search(0.02, 0.5).prov("decision"),
        p("still_threat_near_m", "m", nonneg, "a still threat reads as a threat inside this distance").search(0.1, 2.0).prov("decision"),
        p("tremor_radius_m", "m", nonneg, "tremor is summed over bodies within this radius").search(0.5, 4.0).prov("decision"),
        p("footfall_radius_m", "m", nonneg, "an egg hears prey that pass within this radius").search(0.5, 5.0).prov("decision"),
        p("hatch_suppress_m", "m", nonneg, "an adult of the egg's lineage this near suppresses its hatching (while hatch_suppress is on)").search(1.0, 10.0).prov("decision"),
        // LJ-QUEST (Wrysk 2026-10-27: try without the adult-nearby block; back on, or max-of-N, if it explodes).
        p("hatch_suppress", "switch", Range::fraction(), "LJ-QUEST: the adult-nearby hatch block on (false, the default: no adult blocks a hatch)")
            .prov("decision").optional(),
        p("hatch_suppress_max_adults", "adults", nonneg, "LJ-QUEST: with the block on, a hatch is blocked only while more than this many adults of the lineage are within hatch_suppress_m (0: any adult blocks)")
            .search(0.0, 6.0),
        p("footfall_tremor_min", "organic x m/s / m^2", nonneg, "the tremor a footstep must make at an egg to be heard")
            .search(1e-5, 1e-2).log(),
        p("tremor_near_m", "m", pos, "distances below this are read as this in the tremor's 1/d^2"),
        p("awareness_walking", "fraction", fraction, "dodge table awareness, walking").prov("decision"),
        p("awareness_resting", "fraction", fraction, "dodge table awareness, awake resting").prov("decision"),
        p("awareness_cropping", "fraction", fraction, "dodge table awareness, cropping and climbing").prov("decision"),
        p("awareness_asleep", "fraction", fraction, "dodge table awareness, asleep").prov("decision"),
        p("awareness_sensed", "fraction", fraction, "D5 (S2): a live lineage's prey whose record holds the striker dodges at this awareness"),
        p("awareness_unaware", "fraction", fraction, "D5 (S2): ...and one whose record does not, at this"),
        p("aware_within_s", "s", nonneg, "D5 (S2): ...sensed within this long before contact"),
        p("dodge_rear_aspect", "fraction", fraction, "dodge aspect factor when struck from the rear half").search(0.1, 1.0).prov("decision"),
        p("dodge_condition_floor", "fraction", fraction, "the dodge's condition factor is the reserve fraction clamped to [this, 1]").search(0.1, 1.0).prov("decision"),
        p("egg_footfall_min", "distinct prey", nonneg, "lowest footfall threshold a dormant egg draws").search(1.0, 6.0),
        p("egg_footfall_max", "distinct prey", nonneg, "highest footfall threshold a dormant egg draws").search(4.0, 20.0),
        p("egg_viability_median_s", "s", pos, "median viability of a dormant egg").search(3600.0, 172800.0).log(),
        p("egg_viability_spread", "factor", Range::at_least(1.0), "the viability draw's multiplicative spread each way").search(1.0, 4.0),
        p("wound_heal_per_s", "wound/s", nonneg, "the rate a wound heals; CARE-COSTS (Wrysk 2026-11-02): a half wound closes in 1.5 game days, 0.5 / 10,800 s").search(1e-6, 1e-2).log().prov("decision")
            .retired(&[0.5 / 1800.0, 0.00045544584368506117]),
        p("heal_cost", "organic per wound per body", nonneg, "organic matter a unit of wound costs to heal, per unit of body; CARE-COSTS: +30 % of the Veilhound's awake upkeep at full speed (injury raises metabolism 10-50 %), a half wound 3.6 % of a body").search(0.0, 1.0).prov("derived").retired(&[1.0]),
        p("heal_reserve_floor", "fraction", fraction, "CARE-COSTS: a body heals only from reserve above this fraction of its reserve cap, like nursing's floor (0: down to empty)").prov("decision"),
        // Pre-C dormant respiration in bare worlds and in the shipped terraria.
        p("egg_upkeep_per_s", "per s", nonneg, "what a dormant egg respires per unit of its own organic matter")
            .search(1e-7, 1e-4).log().retired(&[5.0e-6, 3.5e-6]),
        p("alert_s", "s", nonneg, "how long a hit keeps its prey awake").search(0.0, 600.0),
        p("wound_slow", "per wound", fraction, "speed is multiplied by 1 - this x wound").search(0.0, 1.0).prov("decision"),
        p("recovery_speed", "x speed", fraction, "a strike's recovery is walked at this fraction of the speed").search(0.1, 1.0).prov("decision"),
        p("flee_sight_m", "m", nonneg, "how far a sighted prey heuristic looks for a threat").search(1.0, 8.0).prov("decision"),
        p("flee_tremor", "tremor units", nonneg, "the tremor a blind prey heuristic flees").search(1e-3, 0.1).log(),
        p("carcass_yield_radius_m", "m", nonneg, "a feeding lanternjaw leaves its carcass to a body that hunts it this near").search(1.0, 6.0).prov("decision"),
        p("threat_clear_m", "m", nonneg, "a yielding lanternjaw walks away until no body that hunts it is this near").search(2.0, 10.0).prov("decision"),
    ]);

    // `fauna.life.*`.
    let l = |path: &str, unit: &'static str, range: Range, what: &'static str| {
        r(&format!("fauna.life.{path}"), unit, range, what)
    };
    rows.extend([
        l("day_line", "daylight 0..1", fraction, "daylight a diurnal body wakes above and a nocturnal one sleeps above")
            .search(0.05, 0.6).grade("C"),
        l("twilight_lo", "daylight 0..1", fraction, "lower edge of the twilight band (crepuscular rhythm, unused today)").grade("N"),
        l("twilight_hi", "daylight 0..1", fraction, "upper edge of the twilight band (crepuscular rhythm, unused today)").grade("N"),
        l("gut_void_s", "s", pos, "how often an animal voids its gut onto its own face")
            .search(5.0, 600.0).log().grade("C"),
        l("lifespan_shape", "Weibull k", pos, "shape of a newborn's lifespan law around the median (larger is tighter; 6 is about +-19 %)").search(3.0, 12.0).grade("C"),
        l("lifespan_draw_min", "x median", fraction, "shortest lifespan a draw takes (at most 1 median)").search(0.3, 0.9).grade("C"),
        l("lifespan_draw_max", "x median", pos, "longest lifespan a draw takes (at least 1 median)").search(1.1, 2.0).grade("C"),
        l("arriving_age_min", "x median", fraction, "an arriving founder is at least this old (stands for its age at maturity); its age is a steady population's above it, a young adult's exactly this").search(0.0, 0.4).grade("C"),
        l("wall_friction", "fraction", fraction, "share of a walk's along-wall component a wall takes away (0 slides freely, 1 stops)").search(0.0, 1.0),
        l("shallows_search_m", "m", nonneg, "a heuristic walker in water deeper than it wades heads for the nearest wadeable face within this (a world query, not a sense)"),
        l("ecological_day_s", "s", pos, "the day per-day physiology is written in (daily need, a rider's take); fixed, not the picture clock")
            .prov("decision"),
    ]);

    // `fauna.cue.*`.
    let c = |path: &str, unit: &'static str, range: Range, what: &'static str| {
        r(&format!("fauna.cue.{path}"), unit, range, what)
    };
    rows.extend([
        c("emit_reference", "organic units", pos, "detritus stock at which a scent source emits at full strength").grade("C"),
        c("half_life_s", "s", pos, "cue half-life").search(0.5, 60.0).log().grade("C"),
        c("fungal_half_life_s", "s", pos, "the fungal field's half-life (the capgnawer's Chem(fungal)): a longer scent reaches farther groves")
            .search(2.0, 1200.0).log(),
        c("diffuse_fraction", "fraction per update", fraction, "convex nearest-neighbour diffusion mix").search(0.05, 0.9).grade("C"),
        c("threshold", "cue units", nonneg, "cue values below this are dropped after an update").grade("N"),
        c("field_period_s", "s", pos, "how often each smell field (detritus, fungal, film, animal scent) re-reads its sources (ground detritus, film, carrion, fungal stands); the fields still update every 0.5 s from the sources last read, so a source is smelled at most this late (rounded to whole 0.5 s updates; 0.5 reads them every update)"),
    ]);

    // `fauna.teachers.*`: the heuristic controllers' reflexes.
    let t = |path: &str, unit: &'static str, range: Range, what: &'static str| {
        r(&format!("fauna.teachers.{path}"), unit, range, what)
    };
    let count = Range::nonneg();
    let at_least_1 = Range::at_least(1.0);
    rows.extend([
        t("motor_refused", "fraction", fraction, "Self.motor_delivery below this is a refused motor").search(0.1, 0.9),
        t("escape_samples", "samples", count, "controller samples an escape lasts").search(1.0, 12.0),
        t("escape_creep", "effort", fraction, "forward effort while turning away").search(0.0, 1.0),
        t("flat_clear", "fraction of rays", fraction, "share of a sector's rays clear on flat open ground").grade("N"),
        t("half_ray", "fraction of rays", fraction, "half a ray's share of a sector").grade("N"),
        t("drop_proximity", "1 - d/range", fraction, "floor rows reading this far on average are an edge").search(0.3, 0.8),
        t("wander_hold_min", "samples", count, "lowest hold of a wander's heading").search(2.0, 16.0),
        t("wander_hold_max", "samples", count, "highest hold of a wander's heading").search(8.0, 48.0),
        t("wander_turn_samples_min", "samples", at_least_1, "lowest length of a wander turn").search(1.0, 4.0),
        t("wander_turn_samples_max", "samples", at_least_1, "highest length of a wander turn").search(2.0, 8.0),
        t("wander_turn", "effort", fraction, "turn effort while a wander turn runs").search(0.2, 1.0),
        t("feed_gate", "taste cue", nonneg, "the heuristics feed when the taste cue is above this").search(0.005, 0.5).log(),
        t("blocked_forward", "effort", fraction, "forward effort when the front contact is blocked").search(0.0, 0.5),
        t("chem_response_gate", "chem response", nonneg, "the blind heuristic follows a chem signal at least this strong").search(0.005, 0.2).log(),
        t("chem_trend_gate", "chem trend", nonneg, "a chem trend beyond this either way is rising or falling").search(0.01, 0.3).log(),
        t("blind_turn", "effort", fraction, "turn effort of the blind heuristic's wall and falling-signal turns").search(0.2, 1.0),
        t("browser_sector_gate", "fraction of rays", fraction, "a cone sector sees foliage above this fraction of its rays").search(0.005, 0.2).log(),
        t("browser_gaze_turn", "effort", fraction, "turn effort of the browser's gaze at the richest sector").search(0.2, 1.0),
        t("browser_wander_turn", "effort", fraction, "turn effort of the browser's no-signal wander").search(0.2, 1.0),
        t("browser_wander_flip", "samples", count, "samples the browser's wander holds a side before flipping").search(1.0, 12.0),
        t("strike_proximity", "1 - d/range", fraction, "a body this close is inside the strike capsule").search(0.2, 0.8),
        t("stalk", "effort", fraction, "the ambush's forward effort while stalking a body").search(0.0, 0.3),
        t("near_crown", "1 - d/range", fraction, "a crown this near ahead is a waiting spot").search(0.3, 0.9),
        t("wait_samples", "samples", count, "samples the ambush waits at an empty spot before leaving").search(40.0, 960.0).log(),
        t("leave_samples", "samples", count, "samples the ambush walks off after a fruitless wait").search(4.0, 80.0),
        t("ambush_face_turn", "effort", fraction, "the ambush's turn toward a body it sees off-centre").search(0.1, 1.0),
        t("ambush_leave_turn", "effort", fraction, "the ambush's turn while leaving a spot").search(0.0, 1.0),
        t("ambush_gaze_turn", "effort", fraction, "the ambush's turn toward foliage while seeking a crown").search(0.2, 1.0),
        t("ambush_wander_turn", "effort", fraction, "the ambush's no-signal wander turn").search(0.1, 1.0),
        t("ambush_wander_flip", "samples", count, "samples the ambush's wander holds a side before flipping").search(2.0, 24.0),
        t("bellwing_cruise_altitude", "fraction of band", fraction, "the height the bellwing searches at").search(0.1, 0.9),
        t("bellwing_altitude_gain", "effort per band fraction", nonneg, "lift effort per unit of altitude error").search(1.0, 10.0),
        t("bellwing_bloom_gate", "fraction of rays", fraction, "a fan sector sees blooms above this fraction of its rays").search(0.005, 0.2).log(),
        t("bellwing_bloom_near", "1 - d/range", fraction, "a bloom this near: slow and come down to it").search(0.3, 0.9),
        t("bellwing_gaze_turn", "effort", fraction, "turn effort toward the sector with the most bloom").search(0.2, 1.0),
        t("bellwing_wander_forward", "effort", fraction, "forward effort of the bellwing's no-signal wander").search(0.2, 1.0),
        t("bellwing_roost_ceiling", "fraction of band", fraction, "going to rest, cover closer than this overhead is an underside to rise into").search(0.1, 0.8),
        t("forage_stay_forward", "effort", fraction, "the blind and browser foragers' forward effort while they taste food (0 stays on food, 1 walks across it)")
            .search(0.0, 1.0).prov("decision"),
        t("forage_turn_back_samples", "samples", count, "samples the blind forager turns after leaving an exhausted patch (area-restricted search)")
            .search(0.0, 8.0),
        t("capgnawer_stay_worth", "fraction of a full cap bite", fraction, "the capgnawer holds still to feed only on food whose bite tastes at least this worth; weaker food it eats on the move (CAPGNAWER-CAPS)")
            .search(0.05, 0.9),
        t("press_replan_s", "s", nonneg, "a refused reflex walk, stalled fruit approach or hungry vine stance without reachable fruit re-plans after this long without progress (EDGE)").search(1.0, 10.0),
        t("press_shun_s", "s", nonneg, "a target given up for pressing stays given up this long").search(10.0, 600.0).log(),
        t("route_refresh_s", "s", pos, "a trapped body's way off its route graph, its drop plan and the roost ledges are read again after this (the graph itself is kept current)").search(10.0, 600.0).log(),
        t("route_water_every_s", "s", nonneg, "FAUNA-MAPS M3: the walking graphs' shared water read is taken again this often, and each lineage re-resolves its unwadeable nodes against it one lineage a tick (0: every tick; a terrain change reads at once)").search(0.0, 5.0),
        t("route_detour", "ratio", pos, "a target is in reach when its route is at most this times the reflex's search radius").search(1.0, 4.0),
        t("way_on_m", "m", nonneg, "how far round itself a cornered body off its route graph looks for its own way back onto it").search(1.0, 8.0),
        t("give_up_fraction", "fraction of the fill rate", nonneg, "a heuristic body still-feeding gives the patch up when its bites' trailing offer falls under this share of the intake that fills its stomach (0 off)").search(0.1, 1.0),
        t("give_up_min_s", "s", nonneg, "the least time on a patch before it may be given up").search(5.0, 120.0).log(),
        t("give_up_window_s", "s", nonneg, "time constant of the trailing mean of a stay's bite offers").search(2.0, 60.0).log(),
        t("give_up_shun_s", "s", nonneg, "how long a patch given up is avoided").search(30.0, 1800.0).log(),
        t("give_up_zone_bl", "body lengths", nonneg, "a stay continues, and a given-up patch is avoided, within this of where the stay began").search(0.5, 6.0),
        t("give_up_leave_s", "s", nonneg, "after giving a patch up, any feeding answer of the heuristic becomes a walk straight on for this long").search(0.5, 15.0).log(),
        t("give_up_memory_s", "s", pos, "LS-ROAM: time constant of a body's remembered intake while foraging, travel included, that a lineage with give_up_vs_memory weighs a patch against").search(60.0, 3600.0).log(),
        t("give_up_defence_weight", "fraction of the stand's induced defence", fraction, "CAPGNAWER-STAGE: the giving-up offer of a bite at a stand is scaled by 1 - weight x the stand's induced defence, so a self-defending stand is left as a bare one is (0: stock only)").search(0.0, 1.0),
        t("search_patience_s", "s", nonneg, "this long after its last taste of food, a hungry heuristic forager's own no-signal search gives way to legs away from ground it has covered (HUNGRY-SEARCH)").search(5.0, 300.0).log(),
        t("search_leg_bl", "body lengths", nonneg, "one hungry-search leg: the net way it holds a heading for (0 turns the search off)").search(3.0, 40.0).log(),
        t("search_cell_bl", "body lengths", pos, "the hungry search's visited-ground memory cell").search(0.5, 6.0),
        t("search_memory_half_life_s", "s", pos, "half-life of the hungry search's visited-ground memory").search(30.0, 1800.0).log(),
        t("lead_give_up_bl", "body lengths", nonneg, "a hungry heuristic body that has followed leads this many of its lengths at cruise since its last taste gives the lead up: the light or scent source is marked, its own lead becomes a search leg (LEADS-PAY; 0 off)").search(30.0, 600.0).log(),
    ]);

    // `fauna.hunt.*`: the lanternjaw's patrol (the detritus web D2), every one a plausible
    // starting value, untuned.
    let hk = |path: &str, unit: &'static str, range: Range, what: &'static str| {
        r(&format!("fauna.hunt.{path}"), unit, range, what)
    };
    rows.extend([
        // `patrol` (true / false) is a switch, not a number: no row.
        hk("cue_scan_m", "m", nonneg, "how far around itself a patroller reads its prey's food to choose the next patch").search(2.0, 12.0),
        hk("patch_m", "m", pos, "food cells are pooled into square patches this wide").search(0.5, 3.0),
        hk("patch_min_hop_m", "m", nonneg, "the nearest a next patch may be").search(0.5, 4.0),
        hk("patch_arrive_m", "m", nonneg, "it has arrived on a patch within this of its centre").search(0.2, 1.0),
        hk("patch_wait_s", "s", nonneg, "how long it waits still on a patch before leaving it as fruitless").search(5.0, 120.0).log(),
        hk("patrol_give_up_s", "s", nonneg, "a walk to a patch is given up after this, and the patch remembered as fruitless").search(15.0, 300.0).log(),
        hk("fruitless_memory_s", "s", nonneg, "how long a fruitless patch is avoided").search(120.0, 14400.0).log(),
        hk("fruitless_radius_m", "m", nonneg, "a patch this near a remembered fruitless one is that one").search(0.3, 3.0),
        hk("patrol_explore", "fraction", fraction, "share of patch choices made uniformly among the open patches").search(0.0, 0.6),
        hk("sight_m", "m", nonneg, "how far it sees a prey body ahead of it and not hidden").search(0.5, 3.0),
        hk("tremor_turn", "tremor units", nonneg, "the faintest prey tremor (left + right, size-eligible prey) it turns toward").search(1e-4, 0.05).log(),
        hk("search_memory_s", "s", pos, "e-fold time of the search image's encounter memory").search(120.0, 7200.0).log(),
        // `share_switching`, `strike_chosen_only`, and LJ-HUNT's `wait_strikes` and
        // `lunge_sweeps_band` (true / false) are switches: no rows.
        hk("switch_exponent", "exponent", pos, "share switching: the attack preference is the relative encounter share to this power").search(1.0, 4.0),
        hk("attack_prior_s", "s of contact", nonneg, "share switching: contact credited to every listed lineage before the shares are taken").search(1.0, 120.0).log(),
        hk("attack_half_s", "s of contact", pos, "D2's rule: encounter memory at which the attack preference is halfway to 1").search(5.0, 600.0).log(),
        hk("attack_explore", "fraction", fraction, "D2's rule: the attack preference for a prey it has not met lately (1: opportunistic)").search(0.0, 1.0),
        hk("attack_decision_s", "s", nonneg, "one attack decision on one prey stands this long").search(2.0, 120.0).log(),
        // `meal_first` and `reachable_only` (true / false) are switches: no rows.
        hk("carcass_scan_m", "m", nonneg, "how far a hungry hunter looks for a usable carcass it can walk to and eat").search(1.0, 8.0),
        hk("route_refresh_s", "s", pos, "not read: the walking route graph is kept current (ROUTE-GRAPH); kept so configs naming it load"),
        hk("success_memory_s", "s", nonneg, "how long a kill marks its place productive in the killer's memory").search(120.0, 14400.0).log(),
        hk("success_boost", "fraction", nonneg, "a patch by a remembered kill scores 1 + this times its food cue").search(0.0, 4.0),
        hk("patch_scent_weight", "weight", nonneg, "S2: its prey's scent on a square's food faces is one more patch cue at this weight (0: no scent)"),
        // SCENT-CARRION's `carrion_scent` (true / false) is a switch: no row.
        hk("carrion_trail_give_up_s", "s", nonneg, "SCENT-CARRION: a carrion trail that has not brought a carcass into its scan by now is given up and its place held fruitless").search(15.0, 300.0).log(),
        hk("carrion_trail_shun_m", "m", nonneg, "SCENT-CARRION: a given-up carrion trail is not taken again within this of where it was given up").search(1.0, 8.0),
    ]);

    // `fauna.perception.*`: the perception core (SENSES-CORE).
    let pk = |path: &str, unit: &'static str, range: Range, what: &'static str| {
        r(&format!("fauna.perception.{path}"), unit, range, what)
    };
    rows.extend([
        pk("remote_hz", "Hz", pos, "how often a body's remote senses (sight, hearing, the pair's tremor) run, staggered by id").search(1.0, 20.0),
        pk("max_candidates", "bodies", nonneg, "prey and threats weighed (one terrain ray each) per observer per remote sensing, nearest first").search(2.0, 32.0),
        pk("bin_m", "m", pos, "the spatial bins bodies are sorted into each tick").search(0.5, 8.0),
        pk("occlusion", "fraction", fraction, "hearing and tremor through terrain are multiplied by this (sight is stopped)").search(0.0, 1.0),
        pk("hearing_speed_exp", "exponent", nonneg, "hearing's emission is speed^this x length^size_exp").search(0.5, 3.0),
        pk("hearing_size_exp", "exponent", nonneg, "the length exponent of hearing's emission").search(0.0, 3.0),
        pk("hearing_near_m", "m", pos, "received loudness is emission over the distance, read as at least this"),
        pk("place_memory_fade_s", "s", nonneg, "time for last-used home-place freshness to fall linearly to zero without a physical revisit; 0 disables recall").search(60.0, 7200.0).log(),
        pk("give_up_s", "s", nonneg, "a body not sensed again within this is given up; a pursuit walks to its last-known point until then").search(1.0, 60.0).log(),
        pk("lame_wound", "wound", fraction, "CONTRACTS: a body seen with at least this wound reads lame (a visible limp) on a sight track"),
    ]);

    // `fauna.scent.*`: the scent field (SENSES-CORE).
    let sk = |path: &str, unit: &'static str, range: Range, what: &'static str| {
        r(&format!("fauna.scent.{path}"), unit, range, what)
    };
    rows.extend([
        sk("cell_m", "m", pos, "the scent field's cell (rounded to whole voxels): the connected surface faces in a cell are one node").search(0.25, 2.0),
        sk("half_life_s", "s", pos, "scent's half-life").search(5.0, 1200.0).log(),
        sk("diffuse_fraction", "fraction per update", fraction, "the share of a node's difference to its neighbours mixed in per 0.5 s update").search(0.05, 1.0),
        sk("threshold", "scent units", nonneg, "levels below this are dropped after an update"),
        sk("deposit_per_s", "scent units per organic unit per s", nonneg, "what a standing body lays, by its organic matter").search(0.1, 10.0).log(),
        sk("carrion_per_s", "scent units per organic unit per s", nonneg, "what carrion lays, by its stock").search(0.1, 10.0).log(),
        sk("step_m", "m", nonneg, "neighbouring surface faces connect within this height difference, with open air over the lower one").search(0.0, 2.0),
        sk("nectar_per_s", "scent units per s", nonneg, "what a flower holding nectar_full nectar units gives off at its bloom (the nectar plume in the air); any flower in proportion to its nectar").search(0.1, 10.0).log(),
        sk("nectar_full", "nectar units held by a full flower", nonneg, "the reference nectar stock for a flower giving off nectar_per_s; when not positive, every flower gives the full rate"),
    ]);

    // `fauna.remains.*`: the dead bodies (REMAINS).
    rows.extend([
        r("fauna.remains.spent_fraction", "fraction of the body's organic matter", fraction, "a dead body's record ends at or below this; the rest goes to the ground's carrion under its footprint"),
        r("fauna.remains.collapsed_fraction", "fraction of the body's organic matter", fraction, "a dead body below this draws as remains, not the body (drawing only)"),
        r("fauna.remains.decay_every_s", "s", pos, "seconds between the dead bodies' decomposition steps (each covers the time since the last)"),
    ]);

    // `fauna.light.*`: light and flight (S3).
    let lk = |path: &str, unit: &'static str, range: Range, what: &'static str| {
        r(&format!("fauna.light.{path}"), unit, range, what)
    };
    rows.extend([
        lk("flower_reflectance", "brightness per unit light", nonneg, "a full nectar flower's brightness (near-IR) per unit of the light falling on it").search(0.1, 4.0),
        lk("nectar_nir_share", "fraction of a full flower's reflectance", fraction, "FLOWER-FRUIT: nectar reflects near-IR; reflectance x (1 - share + share x fill), a drained flower dimmer"),
        lk("glowcap_emission", "brightness", nonneg, "a glowcap's own light").search(0.0, 2.0),
        lk("lure_emission", "brightness", nonneg, "a fully lit lure's own light (cyan)").search(0.0, 4.0),
        lk("lure_scent", "x nectar_per_s", nonneg, "BELLWING: a lit lure gives off this x a flower's nectar scent at its lure point (0: light alone)").search(0.0, 2.0),
        lk("lure_nir", "x flower_reflectance", nonneg, "BELLWING: a fully lit lure's near-IR, x a flower's; a near-IR eye reads the lure as a flower (near-IR class), 0: cyan only").search(0.0, 2.0),
        lk("background_floor", "light", pos, "a beacon's contrast is its brightness over the light around it plus this (the darkest background)").search(0.01, 0.5).log(),
        lk("half_m", "m", pos, "a beacon's received level halves at this distance").search(0.25, 4.0),
        lk("lure_height_fraction", "x body height", nonneg, "the lure hangs this far over the lanternjaw's standing surface, at its strike capsule's middle"),
        lk("visit_m", "m", nonneg, "a body this close (horizontally) to a beacon is inspecting it").search(0.1, 1.0),
        lk("visit_s", "s", nonneg, "an inspection with no meal by then fails").search(0.5, 20.0).log(),
        lk("visit_leave_m", "m", nonneg, "an open inspection whose body is farther than visit_m + this from its beacon is closed as failed").search(0.1, 2.0),
        lk("mark_s", "s", nonneg, "a failed visit marks the place 'no reward here' for this long").search(10.0, 1800.0).log(),
        lk("mark_radius_m", "m", nonneg, "a mark covers beacons within this of its centre").search(0.1, 2.0),
        lk("lift_per_m", "lift per m", nonneg, "a flyer approaching a beacon climbs or drops toward its height at this lift per metre"),
        lk("near_m", "m", nonneg, "inside this of a beacon it slows to near_forward; walkers also start the no-reward inspection timer"),
        lk("near_forward", "fraction", fraction, "a flyer's forward effort near a beacon"),
        lk("glow_scent_gate", "chem response", fraction, "a hungry ground body is drawn to a still cyan light only while its food chemistry response is below this").search(0.0, 0.5),
        // S3b: which light pays (`fauna.light.learn` is a switch: no row) and looming
        // (LJ-HUNT's `fauna.light.lure_masks_loom` is a switch: no row).
        lk("nir_innate", "probability", fraction, "S3b: a naive flyer's reward expectation of a near-IR reflector (flowers); learned ones relax back to it"),
        lk("cyan_innate", "probability", fraction, "S3b: a naive flyer's reward expectation of a cyan emitter (glowcaps, lures)"),
        lk("learn_rate", "fraction", fraction, "S3b: a sip (1) or a failed visit (0) moves its class's expectation this fraction of the way").search(0.05, 1.0),
        lk("forget_s", "s", pos, "S3b: a learned expectation relaxes back to innate with this time constant").search(300.0, 21600.0).log(),
        lk("expect_min", "probability", fraction, "S3b: a still beacon whose class is expected to pay less than this is not approached").search(0.0, 0.5),
        lk("loom_tau_s", "s", nonneg, "S3b: a moving body looms only while it would reach the eye within this (distance / closing speed; 0: any moving body)").search(0.2, 3.0),
    ]);

    // `fauna.maps.*`: the shared maps behind the searches (FAUNA-MAPS; `fauna.maps.forage` and
    // `fauna.maps.plant_clock` and `fauna.maps.water_fields` are switches: no row).
    let mk = |path: &str, unit: &'static str, range: Range, what: &'static str| {
        r(&format!("fauna.maps.{path}"), unit, range, what)
    };
    rows.extend([
        mk("forage_block_m", "m", pos, "FAUNA-MAPS M1: the forage index's block side, rounded to whole columns (at least one); the glider searches read the blocks their reach overlaps").search(0.25, 4.0).log(),
        mk("forage_safety_refresh_s", "s", nonneg, "FAUNA-MAPS M1: the forage index is rebuilt at least this often whatever its keys say (the plants' crown generation, stand and face counts, the ledge read)").search(1.0, 120.0).log(),
        mk("water_film_every_s", "s", nonneg, "FAUNA-MAPS M5: seconds between edible-film fact refreshes, independent of plant scheduling; water and moisture use the route-water period capped at one second").search(0.0, 2.0),
        mk("min_drink_depth_m", "m", nonneg, "THIRST: minimum exposed free-water depth an animal can drink"),
        mk("drink_work_per_tick", "face work items/tick", pos, "THIRST: combined work allowance for drinking-field builds and repairs across lineages"),
        mk("bloom_block_m", "m", pos, "FAUNA-MAPS M2: the flower fan's bloom blocks' side, rounded to whole columns (at least one); a ray's hit tests only the blooms whose head reaches its block").search(0.25, 4.0).log(),
    ]);

    // `fauna.rimling.*` (RS-SEAMS, `crate::pods::RimlingConfig`): the rimling's clocks and bounds.
    let rk = |path: &str, unit: &'static str, range: Range, what: &'static str| {
        r(&format!("fauna.rimling.{path}"), unit, range, what)
    };
    rows.extend([
        rk("pod_move_s", "s", pos, "RS-SEAMS: the flying rimling pods' motion clock (plan: 4 Hz)").search(0.05, 1.0).log(),
        rk("pod_step_s", "s", pos, "RS-SEAMS: the rimling pods' ecology clock: feeding, upkeep, laying, ageing, lift, split, landing, merging (plan: 2 s)").search(0.5, 10.0).log(),
        rk("egg_step_s", "s", pos, "RS-SEAMS: the rimling's soil egg bank clock (the larva field's 10 s)").search(1.0, 60.0).log(),
        rk("egg_cohorts_max", "cohorts", nonneg, "RS-SEAMS: egg cohorts one soil face holds at most (plan: 4)"),
        rk("pod_age_bins", "bins", nonneg, "RS-SEAMS: age bins one pod holds at most (merging pods add their bins, so joining young adults never makes old ones young)"),
        rk("pod_bin_m", "m", pos, "RS-SEAMS: the side of a cell of the pods' grid the hunters query (a compute bound, not ecology)").search(0.5, 8.0).log(),
        // RS-RIMLING: the pods' flight, feeding, laying, lift and the eggs (plan §2; Neon's and
        // the note's starting numbers).
        rk("cruise_m_s", "m/s", pos, "RS-RIMLING: a flying pod's speed (a small insect's flight)").search(0.3, 4.0).log(),
        rk("cruise_height_m", "m", nonneg, "RS-RIMLING: the height a flying pod cruises at over the ground under it").search(0.2, 3.0),
        rk("band_min_m", "m", nonneg, "RS-RIMLING: a flying pod never flies lower than this over the ground"),
        rk("band_max_m", "m", pos, "RS-RIMLING: a flying pod never flies higher than this over the ground").search(1.0, 8.0),
        rk("land_m", "m", pos, "RS-RIMLING: a flying pod lands this near its goal host's landing point"),
        rk("eat_per_head_s", "kg dry leaf/s per head", nonneg, "RS-RIMLING: leaf one adult eats at most (the note's 0.12 g a 720-s world day)").search(5e-8, 5e-7).log(),
        rk("reserve_max", "x structure", nonneg, "RS-RIMLING: the reserve an adult keeps at most"),
        rk("death_per_s", "1/s", nonneg, "RS-RIMLING: an adult's background death rate (disease, accidents; the hunters' catches are their own), whole heads by keyed draws to litter").search(1e-5, 1e-3).log(),
        rk("starve_s", "s", nonneg, "RS-RIMLING: a pod whose reserve is gone and whose upkeep comes off its structure dies whole after this long (a world day)"),
        rk("lay_every_s", "s", nonneg, "RS-RIMLING: a settled pod lays at most this often").search(60.0, 1440.0).log(),
        rk("eggs_per_head", "eggs per head per laying", nonneg, "RS-RIMLING: eggs one adult lays at a laying at most, paid from its reserve above lay_reserve_floor").search(0.2, 5.0).log(),
        rk("lay_reserve_floor", "x structure", nonneg, "RS-RIMLING: the reserve an adult keeps back from laying"),
        rk("lay_moisture_min", "pore fill", fraction, "RS-RIMLING: topsoil under the host this damp or wetter (and under no standing water) takes eggs"),
        rk("lift_leaf_s", "s", nonneg, "RS-RIMLING: a settled pod lifts when its host's edible leaf is under this long of its heads' eating (half a world day)").search(60.0, 1440.0).log(),
        rk("hop_s", "s", nonneg, "RS-RIMLING: a healthy pod lifts after staying this long on one host (short hops that put residents in the air where birds catch them; 0.35 world days)").search(60.0, 1440.0).log(),
        rk("sense_m", "m", nonneg, "RS-RIMLING: a lifting pod considers the hosts within this"),
        rk("row_hop_m", "m", nonneg, "RS-RIMLING: the nearest host within this that can hold the whole pod takes it whole (a dense row)"),
        rk("split_ways", "pods", nonneg, "RS-RIMLING: a lifting pod no near host takes whole splits at most this many ways by spare leaf"),
        rk("split_min_heads", "heads", nonneg, "RS-RIMLING: a split's child holds at least this many heads"),
        rk("drift_s", "s", nonneg, "RS-RIMLING: heads no host takes drift this long before they look again (a flying pod short of its goal this long looks again too)"),
        rk("merge_m", "m", nonneg, "RS-RIMLING: flying pods this near with similar headings merge"),
        rk("merge_heading_deg", "degrees", nonneg, "RS-RIMLING: flying pods merge when their headings lie within this"),
        rk("max_heads", "heads", nonneg, "RS-RIMLING: a merge of flying pods never makes one of more heads than this"),
        rk("lure_draw_m", "m", nonneg, "RS-RIMLING: a lit lanternjaw lure draws a flying pod within this (\"within a few metres\")"),
        rk("lure_strike_m", "m", nonneg, "RS-RIMLING: a hungry jaw whose lure a pod comes this near strikes and takes one head"),
        rk("egg_mature_s", "s", nonneg, "RS-RIMLING: soil eggs this old can hatch (a world day)"),
        rk("egg_viability_per_s", "1/s", nonneg, "RS-RIMLING: soil eggs lose viability at this rate (about 40 world days to half)").log(),
        rk("egg_drown_per_s", "1/s", nonneg, "RS-RIMLING: ... and this much faster under standing water (about 2 world days to egg_viable_min)").log(),
        rk("egg_viable_min", "fraction", fraction, "RS-RIMLING: an egg cohort whose viability falls under this dies to litter"),
        rk("egg_hatch_moisture", "pore fill", fraction, "RS-RIMLING: mature eggs hatch after a rain once their soil's moisture reaches this"),
        rk("hatch_reach_m", "m", nonneg, "RS-RIMLING: hatchlings climb onto the nearest leafy host within this"),
    ]);

    // `fauna.wild_thirst.*` (THIRST-B, `crate::wild_thirst::WildThirstConfig`): a wild animal's
    // thirst, its thresholds in days of the body's own need and the water in its food.
    let wt = |path: &str, unit: &'static str, range: Range, what: &'static str| {
        r(&format!("fauna.wild_thirst.{path}"), unit, range, what)
    };
    rows.extend([
        wt("on", "switch", fraction, "Wild animals with a water need grow thirsty and go to drink").retired(&[false]),
        wt("seek_days", "days of need", nonneg, "THIRST-B: a wild drinker this many days of its own water need short sets its drinking latch (goes to drink)").search(0.1, 1.5),
        wt("stop_days", "days of need", nonneg, "THIRST-B: at or under this many days of its need short the drinking latch clears (it has drunk its fill)").search(0.0, 0.3),
        wt("weak_days", "days of need", nonneg, "THIRST-B: from this many days of its need short a wild drinker slows").search(0.5, 2.0),
        wt("lethal_days", "days of need", pos, "THIRST-B: this many days of its need short a wild drinker dies of thirst (Desiccation, an ordinary carcass)").search(1.5, 5.0),
        wt("weak_slow", "fraction", fraction, "THIRST-B: at lethal_days a wild drinker has lost this share of its speed, rising linearly from weak_days (multiplies a wound's slowing)"),
        wt("food_water.leaf", "L per kg dry", nonneg, "THIRST-B: water in green leaf swallowed (stand, vine, browse, field turf; about 67 % water by fresh mass)").search(1.0, 4.0),
        wt("food_water.cured_leaf", "L per kg dry", nonneg, "THIRST-B: water in leaf swallowed off a cured stand or field cell (straw, about 20 % water)").search(0.05, 0.6),
        wt("food_water.fruit", "L per kg dry", nonneg, "THIRST-B: water in fruit swallowed (about 80 % water)").search(2.0, 6.0),
        wt("food_water.nectar", "L per kg dry", nonneg, "THIRST-B: water in nectar swallowed (about 80 % water)").search(2.0, 6.0),
        wt("food_water.litter", "L per kg dry", nonneg, "THIRST-B: water in ground litter swallowed (about 50 % water)").search(0.3, 2.0),
        wt("food_water.caps", "L per kg dry", nonneg, "THIRST-B: water in cap tissue and mycelium swallowed (about 85 % water)").search(3.0, 8.0),
        wt("food_water.film", "L per kg dry", nonneg, "THIRST-B: water in glassfilm swallowed (about 85 % water)").search(3.0, 8.0),
        wt("food_water.prey", "L per kg dry", nonneg, "THIRST-B: water in prey, carrion, larvae and rimlings swallowed (about 70 % water)").search(1.5, 3.5),
    ]);

    // `fauna.skewgaze.*` (RS-SKEWGAZE, `crate::skewgaze::SkewgazeConfig`): the skewgaze's pairs,
    // grounds, hunting and nests. Starting knobs from the design note (2026-12-03), untuned.
    let sk = |path: &str, unit: &'static str, range: Range, what: &'static str| {
        r(&format!("fauna.skewgaze.{path}"), unit, range, what)
    };
    rows.extend([
        sk("step_s", "s", pos, "RS-SKEWGAZE: the pair life's clock: pairing, grounds, laying, the nest, deliveries, fruit bites and small-prey takes").search(0.5, 10.0).log(),
        sk("mature_s", "s", nonneg, "RS-SKEWGAZE: a fledged bird pairs and breeds this long after fledging (one biological year: the note's first breeding at 1 year); a founded or arrived bird is grown"),
        sk("meet_m", "m", nonneg, "RS-SKEWGAZE: two birds this near meet: unpaired grown birds of opposite sex may pair (mutual first choice, the least related first), mates refresh their tie").search(2.0, 20.0),
        sk("bond_slots", "slots", nonneg, "RS-SKEWGAZE: the most bonds one bird keeps (the mate's slot is never replaced)"),
        sk("bond_half_fade_days", "world days", pos, "RS-SKEWGAZE: the half-life of a tie while apart, the mate tie included (mates near each other refresh it)").search(2.0, 100.0).log(),
        sk("ground_radius_m", "m", pos, "RS-SKEWGAZE: a pair's ground is a disc of this radius round its nest tree (5.08: the note's about 81 m2 a pair)").search(2.0, 12.0),
        sk("site_search_m", "m", nonneg, "RS-SKEWGAZE: a pair with no ground claims the free crowned vaulttree nearest its female within this").search(8.0, 128.0).log(),
        sk("nest_height_share", "fraction of the crown band", fraction, "RS-SKEWGAZE: the nest's height in its tree's crown band, from its bottom (0.5: a sheltered fork at mid-crown; parent's interim pick)"),
        sk("chase_s", "s", nonneg, "RS-SKEWGAZE: a resident flies at a stranger it saw inside its ground this long (non-lethal; each pays the motor it flies)").search(1.0, 10.0),
        sk("shun_s", "s", nonneg, "RS-SKEWGAZE: a chased stranger shuns the ground this long (1 world day)"),
        sk("young_grace_s", "s", nonneg, "RS-SKEWGAZE: the residents tolerate their own fledged young inside the ground this long after fledging (1 world day)"),
        sk("hunt_light_min", "fraction", fraction, "RS-SKEWGAZE: it hunts rimlings only while the daylight is at least this"),
        sk("bill_reach_m", "m", pos, "RS-SKEWGAZE: its mouth takes a rimling, a small animal or fruit within this (3D, from the body's middle)").search(0.1, 1.0),
        sk("catch_cooldown_s", "s", nonneg, "SKEWGAZE-FILL (Wrysk 2026-12-11, card 20261211-67pfm): its handling time, at most one catch (a rimling or a small animal) per this (2: a jay handles and swallows a small insect in about 1-3 s); its gut sets its pace, a head for itself only while it fits its stomach (was 18, a fixed gap)").search(0.5, 10.0).log().retired(&[18.0]).prov("decision"),
        sk("glean_depth_m", "m", nonneg, "SKEWGAZE-GLEAN: perched on a crown or a vine, it gleans a settled pod within bill reach of its mouth on the plane and no deeper than this below its perch (1.5: about one crown's depth; settled pods sit ~1.1 m under the leaf top it lands on)").search(0.3, 3.0),
        sk("glean_give_up_s", "s", nonneg, "SKEWGAZE-GLEAN: a pod it has not closed on (a bill's reach nearer than its nearest yet, or into reach) for this long is given up (5: a few seconds, about a flight across its sight)").search(1.0, 30.0).log(),
        sk("glean_skip_s", "s", nonneg, "SKEWGAZE-GLEAN: a pod given up is skipped this long while it hunts another (60: a world minute, time to try the pods around it)").search(10.0, 600.0).log(),
        sk("nest_reach_m", "m", pos, "RS-SKEWGAZE: a parent delivers its bill's rimling to a hungry chick only within this of the nest's point (3D)").search(0.2, 2.0),
        sk("prey_max_ratio", "x own structure", nonneg, "RS-SKEWGAZE: a littershredder or a free lanternjaw young is its prey at most this x its own structure (Wrysk 2026-12-03: fully grown littershredders are too big)").search(0.05, 0.5),
        sk("brood", "eggs", nonneg, "RS-SKEWGAZE: eggs a clutch, paid by the mother (the note's brood of 2), at most the nest record's 4 slots"),
        sk("egg_fraction", "x body_max", pos, "RS-SKEWGAZE: one egg's organic matter").search(0.03, 0.3),
        sk("fledge_fraction", "x body_max", pos, "RS-SKEWGAZE: a chick fledges as a body at this organic matter (the note: a fledged young is 24 g of tissue)").search(0.5, 1.2),
        sk("fledge_body_share", "fraction", fraction, "RS-SKEWGAZE: the share of a fledgling's matter built as structure; the rest is its reserve"),
        sk("lay_floor", "x reserve cap", fraction, "RS-SKEWGAZE: the mother lays only from reserve above this share of her cap"),
        sk("incubation_s", "s", pos, "RS-SKEWGAZE: eggs incubate this long (the note: 5 world days)"),
        sk("nestling_s", "s", pos, "RS-SKEWGAZE: chicks are fed toward fledging over this; a chick under its share of the way from egg to fledging at its age is hungry (the note: 10 world days)"),
        sk("brood_interval_s", "s", nonneg, "RS-SKEWGAZE: no new clutch sooner than this after the last was laid, when it fledged a young (one biological year: the note's one brood a year); after a failed brood, retry_s"),
        sk("retry_s", "s", nonneg, "RS-SKEWGAZE: after a brood none of whose young fledged, a new clutch no sooner than this after it ended (1 world day)"),
        sk("chick_upkeep_share", "x awake maintenance", nonneg, "RS-SKEWGAZE: a chick's upkeep on its own matter, as a share of the lineage's awake maintenance rate (the note: about 16 g of upkeep a fledged young)").search(0.25, 2.0),
        sk("chick_starve_s", "s", nonneg, "RS-SKEWGAZE: a hungry chick unfed this long dies to the litter at the nest (1 world day)"),
    ]);

    // `fauna.founding.*`: the seeder's founders.
    let f = |path: &str, unit: &'static str, range: Range, what: &'static str| {
        r(&format!("fauna.founding.{path}"), unit, range, what)
    };
    rows.extend([
        f("arrival_body", "fraction of adult body", fraction, "a seeded founder arrives at this fraction of its adult body").search(0.3, 1.0).prov("decision"),
        f("arrival_reserve", "fraction of reserve cap", fraction, "a seeded founder arrives with this fraction of its reserve cap").search(0.0, 1.0).prov("decision"),
        f("arrival_stomach", "fraction of stomach capacity K", fraction, "a seeded founder arrives with this fraction of its stomach capacity, of its first food").search(0.0, 1.0).prov("decision"),
        f("starter_litter_organic", "kg dry", nonneg, "leaf litter laid under each seeded littershredder").search(0.005, 0.2),
        f("starter_litter_mineral_fraction", "fraction of organic", fraction, "mineral share of the starter litter").search(0.005, 0.1),
        f("starter_litter_energy_density", "energy per organic unit", nonneg, "retained energy density of the starter litter").search(0.5, 4.0),
        f("accept_founder_hours", "founder-hours", nonneg, "founder-hours of adult upkeep a component's stock must cover per founder").search(0.01, 6.0),
        f("clearance_margin_m", "m", nonneg, "slack added to the founder's disc radius when choosing where founders may be placed"),
        f("reference_land_m2", "m2", nonneg, "dry support area the founding counts are written for; positive scales counts and plant founder caps by the world's own area (0: counts as written)").prov("decision"),
        // Arrival by capacity (Wrysk 2026-12-03; `mode` is a switch by name: no row).
        f("arrival.plant_take_share", "fraction of yearly production", fraction, "arrival by capacity: the share of its reachable foods' yearly production a plant-eater's group may take").prov("decision"),
        f("arrival.rimling_take_share", "fraction of all yearly leaf production", fraction, "rimling arrival: its separate share of the leaf built by stands, field patches and vines"),
        f("arrival.rimling_leaf_per_emergence", "kg dry leaf per emerged head", Range::positive(), "rimling arrival budget: leaf spent per mature rimling, including losses"),
        f("arrival.rimling_emergence_share", "fraction of founding heads", fraction, "rimling arrival budget: the share of an entering cohort that matures"),
        f("arrival.rimling_generation_days", "world days per generation", Range::positive(), "rimling arrival budget: time for a cohort to replace itself"),
        f("arrival.rimling_eggs_per_host", "eggs per soil face", Range::positive(), "rimling arrival: largest egg cohort seeded under one leafy host"),
        f("arrival.rimling_young_per_host", "young per host", nonneg, "rimling arrival: largest young cohort placed on one host (0: found eggs only)"),
        f("arrival.skewgaze_spend_kg_yr", "kg dry per bird per year", nonneg, "skewgaze arrival budget: yearly adult upkeep and movement"),
        f("arrival.skewgaze_fledgling_kg", "kg dry per fledgling", nonneg, "skewgaze arrival budget: growth and upkeep a chick needs to fledge"),
        f("arrival.skewgaze_rimling_share", "fraction of adult spend", fraction, "skewgaze arrival budget: the share of adult spend paid by rimlings; all chick costs are paid by rimlings"),
        f("arrival.hunter_take_share", "fraction of yearly prey yield", fraction, "arrival by capacity: the share of its prey's yearly yield a hunter's group may take").prov("decision"),
        f("arrival.sustain_days", "world days", nonneg, "arrival by capacity: how long a lineage must stay ready before its group arrives").prov("decision"),
        f("arrival.check_days", "world days", Range::positive(), "arrival by capacity: world days between readiness checks; production is metered over each interval").prov("decision"),
        f("arrival.rearrive", "switch", fraction, "arrival by capacity: a lineage that died out goes back on the pending roster").optional().prov("decision"),
        f("arrival.fill", "switch", fraction, "arrival by capacity: the group that arrives is what the supply carries at the take share, between arrival_group and the founding count scaled by land (off: exactly arrival_group)").optional().prov("decision"),
        f("arrival.carcass_reserve", "fraction of reserve cap", fraction, "arrival by capacity: the reserve a prey carcass carries beyond its body, for a hunter's prey yield (pyramid carcass_reserve)"),
    ]);
    rows
}

/// The cross-field rules no single row can state: the body thresholds in an order that
/// builds a living animal, and an egg-layer's clutch that can build a hatchling.
pub(crate) fn cross_rules(c: &FaunaConfig) -> Result<(), String> {
    let host_slots = Founder::Colony.manifest().modules.iter().filter(|m| m.name.starts_with("Host(")).count();
    if c.founder(Founder::Colony).intent.place_slots as usize != host_slots {
        return Err(format!("fauna.founders.colony.intent.place_slots must match the manifest's {host_slots} Host slots"));
    }
    species_rules("fauna.frondgrazer", &c.frondgrazer, false)?;
    for f in Founder::ALL {
        // LARVA: a larva lineage's egg is a larva's start, grown on leaves, not a hatchling.
        // BELLWING-LIFE: a nesting lineage's animal rule lays nothing (its eggs are the nest's,
        // grown by the mother's feeding, `nest.egg_fraction`). RS-SEAMS: nor does a lineage
        // that does not breed by the animal rule (the rimling's eggs are the soil bank's, the
        // skewgaze's the nest's).
        let p = c.founder(f);
        let not_a_hatchling = p.larva.is_some() || p.nest.is_some() || !p.core.reproduction.breeds;
        species_rules(&format!("fauna.founders.{}.core", f.name()), &c.founder(f).core, not_a_hatchling)?;
    }
    knob_rules(c)
}

/// The grouped knobs' ordered pairs: a draw's low end at most its high end, a band's
/// lower edge below its upper.
fn knob_rules(c: &FaunaConfig) -> Result<(), String> {
    let (p, l, t) = (&c.predation, &c.life, &c.teachers);
    if p.egg_footfall_min > p.egg_footfall_max {
        return Err(format!(
            "fauna.predation.egg_footfall_min {} is above egg_footfall_max {}",
            p.egg_footfall_min, p.egg_footfall_max
        ));
    }
    if l.twilight_lo > l.twilight_hi {
        return Err(format!(
            "fauna.life.twilight_lo {} is above twilight_hi {}",
            l.twilight_lo, l.twilight_hi
        ));
    }
    if t.wander_hold_min > t.wander_hold_max {
        return Err(format!(
            "fauna.teachers.wander_hold_min {} is above wander_hold_max {}",
            t.wander_hold_min, t.wander_hold_max
        ));
    }
    if t.wander_turn_samples_min > t.wander_turn_samples_max {
        return Err(format!(
            "fauna.teachers.wander_turn_samples_min {} is above wander_turn_samples_max {}",
            t.wander_turn_samples_min, t.wander_turn_samples_max
        ));
    }
    Ok(())
}

fn species_rules(at: &str, sc: &SpeciesConfig, larva: bool) -> Result<(), String> {
    if sc.body_min > sc.birth_body || sc.birth_body > sc.body_max {
        return Err(format!(
            "{at} needs body_min <= birth_body <= body_max, not {} <= {} <= {}",
            sc.body_min, sc.birth_body, sc.body_max
        ));
    }
    if sc.birth_cost < sc.body_min {
        return Err(format!(
            "{at}.birth_cost {} cannot build a newborn of body_min {}",
            sc.birth_cost, sc.body_min
        ));
    }
    let r = &sc.reproduction;
    if r.mode == BirthMode::Eggs {
        if r.clutch_size == 0 {
            return Err(format!("{at}.reproduction.clutch_size must be at least one egg"));
        }
        if r.egg_organic < sc.body_min && !larva {
            return Err(format!(
                "{at}.reproduction.egg_organic {} cannot build a hatchling of body_min {}",
                r.egg_organic, sc.body_min
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod save_defaults_tests {
    /// SAVE-DEFAULTS' guard on a default changing: the animal layer's code defaults are the
    /// values in the generated defaults record (`Registry::defaults_moved_since`); a failure asks
    /// whether saves holding the old value should follow (`Row::retired`).
    #[test]
    fn the_animal_defaults_are_the_ones_the_parameter_dump_shows() {
        let record = include_str!("../../cubarium-voxel-sim/params/defaults.txt");
        let moved = super::registry().defaults_moved_since(&crate::FaunaConfig::default(), record).unwrap();
        assert!(moved.is_empty(), "{}", moved.join("\n"));
    }

    /// A knob with retired defaults is not rescaled with the voxel.
    #[test]
    fn no_animal_knob_with_retired_defaults_is_rescaled() {
        for row in super::registry().rows().iter().filter(|r| r.has_retired_defaults()) {
            assert_eq!(row.scale, cubarium_voxel::registry::Scale::None, "`{}`", row.path);
        }
    }
}

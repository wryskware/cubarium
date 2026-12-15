//! The plant layer's parameter table (`flora.*`, package R1): one row per numeric field of
//! [`crate::FloraConfig`], the [`crate::SpeciesConfig`] rows mounted once per species, the
//! latticevine's ([`crate::VineConfig`]) and the layer-wide ones. Units, grades, provenance
//! and search ranges are the audit's `parameters.tsv` where it has a row. The generic
//! code is [`cubarium_voxel::registry`].
//!
//! The **scale tags** are the voxel rescale ([`crate::FloraConfig::rescaled_to`]): each
//! species' root box, mycelium reach and hop are distances counted in reference voxels
//! (`Scale::Length`), and the latticevine's per-face amounts follow a face's area
//! (`Scale::Area`). Everything else is a rate, a fraction or metres and stays.

use cubarium_voxel::registry::{Alias, Group, GroupKind, Range, Registry, Row, Scale, Tie};

use crate::{FloraConfig, MAX_FOLIAGE_LAYERS, Species, SpeciesConfig, VineConfig};

/// The plant layer's table.
pub fn registry() -> &'static Registry {
    static TABLE: std::sync::OnceLock<Registry> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| {
        Registry::new(
            "flora",
            rows(),
            vec![Alias {
                pattern: "flora.*.propagule_split".into(),
                names: vec!["w_frac", "p_frac", "q_frac"],
            }],
            Vec::new(),
        )
        .with_ties(ties())
        .with_groups(groups())
    })
}

/// The plant layer's `derive()` (registry §4): a seed bank's attrition is one over its
/// age limit, and dead wood and carrion rot with the litter (today's ratios kept).
pub fn ties() -> Vec<Tie> {
    vec![
        Tie::inverse("seed_attrition", "flora.*.seed_attrition_per_s", "flora.*.seed_max_age_s"),
        Tie::new("wood_decay_follows_litter", "flora.wood_decomposition", "flora.decomposition"),
        Tie::new("carrion_decay_follows_litter", "flora.carrion_decomposition", "flora.decomposition"),
    ]
}

/// The plant groups a search names, and the plant layer's share of the biological clock.
/// - `@photo`: every photosynthetic species (the glowcap is a fungus).
/// - Functional groups (audit §6): `@turf` the pioneer herbs, `@mat` the low covers,
///   `@shrub`, `@tree`.
/// - `@bio_rate` / `@bio_time` (`K_bio`, registry decision 2), derived fields left out.
fn groups() -> Vec<Group> {
    let seg = |name: &'static str, members: &[Species]| Group {
        name,
        kind: GroupKind::Segment(members.iter().map(|s| s.name().to_string()).collect()),
    };
    let paths = |name: &'static str, members: &[&str]| Group {
        name,
        kind: GroupKind::Paths(members.iter().map(|s| s.to_string()).collect()),
    };
    use Species::*;
    vec![
        seg(
            "photo",
            &[Bloomcrown, Umbrellafrond, Springturf, Stonecushion, Velvetpad, Vaulttree, Lanternberry, Siphonreed],
        ),
        seg("turf", &[Springturf, Siphonreed]),
        seg("mat", &[Velvetpad, Stonecushion]),
        seg("shrub", &[Bloomcrown, Umbrellafrond, Lanternberry]),
        seg("tree", &[Vaulttree]),
        paths(
            "bio_rate",
            &[
                "flora.*.foliage_rate",
                "flora.*.wood_rate",
                "flora.*.assimilation",
                "flora.*.maintenance",
                "flora.*.senescence",
                "flora.*.propagule_rate",
                "flora.*.substrate_uptake_per_s",
                "flora.decomposition",
                "flora.latticevine.leaf_upkeep",
                "flora.latticevine.wood_upkeep",
                "flora.latticevine.regrow_rate",
            ],
        ),
        paths(
            "bio_time",
            &[
                "flora.*.seed_max_age_s",
                "flora.*.defence_half_life_s",
                "flora.latticevine.dry_spell_s",
                "flora.latticevine.wet_spell_s",
                "flora.latticevine.bud_s",
                "flora.latticevine.flower_s",
                "flora.latticevine.fruit_s",
                "flora.latticevine.spent_s",
                "flora.latticevine.seed_max_age_s",
            ],
        ),
    ]
}

fn r(path: &str, unit: &'static str, range: Range, what: &'static str) -> Row {
    Row::new(path.to_string(), unit, range, what)
}

/// [`SpeciesConfig`]'s rows, relative to `flora.<species>`. Ground-cover species hold
/// per-face stocks that scale with face area (`Scale::Area`), so standing biomass and
/// primary production per m² stay invariant across voxel sizes.
fn species_rows(ground_cover: bool) -> Vec<Row> {
    let nonneg = Range::nonneg();
    let fraction = Range::fraction();
    // Read only as bounds by the old validator, which asked of them only finiteness.
    let finite = Range::any();
    let area = if ground_cover { Scale::Area } else { Scale::None };
    vec![
        r("substrate_uptake_per_s", "organic/s per unit mycelium", nonneg, "saprotroph: dead wood and litter withdrawn")
            .evolve().log().grade("C"),
        r("substrate_budgeted", "switch (true / false)", finite, "saprotroph uptake bounded by usable income demand").optional(),
        r("substrate_required", "switch (true / false)", finite, "saprotroph requires substrate; dark damp supplies no carbon").optional(),
        r("mycelium_graze_fraction", "fraction of living mycelium", fraction, "fungal tissue exposed to grazers after edible caps are cropped"),
        r("sun_shade_max", "fraction of open sun", fraction, "saprotroph: exposure at and below which the sun costs nothing (shade)").optional(),
        r("sun_cap_loss_per_s", "/s of cap tissue at full exposure", nonneg, "saprotroph: caps dried to litter in full sun and daylight").optional(),
        r("sun_mycelium_loss_per_s", "/s of mycelial capacity at full exposure", nonneg, "saprotroph: exposed footprint dried to litter, capped by remaining mycelium").optional(),
        r("sun_dark_shelter", "fraction of the drying", fraction, "saprotroph: its own dark habitat's shelter from the sun (drying x (1 - shelter x darkness))").optional(),
        r("sun_cap_wet_shelter", "fraction of the cap drying", fraction, "saprotroph: wet ground keeps caps in sun (cap loss x (1 - shelter x moisture))").optional(),
        r("cap_flush_dry", "moisture (0..1)", fraction, "saprotroph: moisture at and below which no cap grows").optional(),
        r("cap_flush_wet", "moisture (0..1)", fraction, "saprotroph: moisture from which caps flush at the full rate (0: off)").optional(),
        r("wood_max_per_substrate", "org of mycelium per org in the box", nonneg, "saprotroph: mycelium capacity added per unit of dead wood + litter in reach").optional(),
        r("wood_max_ceiling", "org-units", nonneg, "saprotroph: absolute ceiling on the food-grown mycelium").optional(),
        r("substrate_yield", "fraction", fraction, "saprotroph: share of the substrate taken that becomes tissue")
            .search(0.2, 0.7).grade("A"),
        r("establish_substrate_min", "org-units", nonneg, "saprotroph: substrate a spore cohort needs in its box").grade("C"),
        r("substrate_reach_up_down", "reference voxels (0.25 m)", nonneg, "saprotroph: the mycelium box's vertical reach")
            .scale(Scale::Length).evolve().grade("C"),
        r("alpha", "foliage per unit wood", nonneg, "foliage cap P_cap = alpha * W").search(0.05, 3.0).log().grade("D"),
        r("wood_max", "kg dry", Range::positive(), "the most living wood one stand holds (per reference face for ground cover)").scale(area).evolve().log().grade("D"),
        r("reserve_cap", "reserve per unit wood", nonneg, "Q_max = q_cap * W").search(0.1, 2.0).log().grade("B"),
        r("maintenance", "/s per unit wood", nonneg, "wood upkeep m_w").evolve().log().grade("B"),
        r("senescence", "/s of foliage", nonneg, "leaf fall m_p, to litter").evolve().log().grade("B"),
        r("foliage_rate", "organic/s per unit wood", nonneg, "foliage regrowth cap r_p").evolve().log().grade("D"),
        r("wood_rate", "/s per unit wood", nonneg, "wood growth cap r_w").evolve().log().grade("C"),
        r("build", "fraction", nonneg, "construction respiration c_g: a unit built costs 1 + c_g")
            .search(0.1, 0.5).log().grade("A"),
        r("dieback", "wood per unit unpaid upkeep", nonneg, "kappa: wood lost per unit maintenance not paid")
            .search(0.3, 3.0).log().grade("C"),
        r("alive_min", "kg dry", nonneg, "W_min: a stand with less wood dies (per reference face for ground cover)").scale(area).evolve().grade("C"),
        r("donor_min", "kg dry of wood", nonneg, "wood needed before sending propagules (per reference face for ground cover)").scale(area).grade("C"),
        r("donor_reserve_floor", "fraction of Q_max", nonneg, "reserve a donor keeps back").search(0.0, 0.9).grade("C"),
        r("propagule_rate", "kg dry/s gross", nonneg, "reserve set aside for seed per second (per reference face for ground cover)").scale(area).evolve().log().grade("D"),
        r("propagule_cap_share", "fraction", Range::fraction(), "share of the propagule rate that follows foliage fullness P / (alpha W): spores from the caps (0 off)")
            .search(0.0, 1.0).prov("decision"),
        r("propagule_split.*", "fraction", nonneg, "how a landed package splits into wood, foliage and reserve (sums to 1)")
            .search(0.1, 0.8).grade("C"),
        r("energy_density", "energy per org-unit", nonneg, "e_v of plant tissue").grade("D"),
        r("seed_attrition_per_s", "/s", nonneg, "a banked seed's death rate").grade("C").prov("derived"),
        r("seed_max_age_s", "s", nonneg, "dormancy: a bin older than this falls to litter").evolve().log().grade("B"),
        r("seed_cohorts_max", "bins", Range::at_least(1.0), "the bank's age resolution").grade("N").prov("numerics"),
        r("n_tissue", "mineral per org-unit", nonneg, "stoichiometry of built tissue").search(0.005, 0.05).log().grade("B"),
        r("reserve_share", "fraction", nonneg, "share of a tick's surplus to the reserve first").search(0.0, 0.6).grade("C"),
        r("reflush_below", "fraction of P_cap", nonneg, "reserve funds foliage only below this").search(0.0, 1.0).grade("C"),
        r("seedling_below", "multiple of alive_min", nonneg, "a seedling's reflush answers to its seed's leaf, not alpha, below this wood")
            .search(1.0, 5.0).grade("C"),
        r("assimilation", "organic/s per unit foliage", nonneg, "g: gross fixation at full light and moisture")
            .evolve().log().grade("B"),
        r("nutrient_half", "mineral units", nonneg, "K_N: mineral half-saturation").search(0.1, 2.0).log().grade("C"),
        r("nutrient_draw_max", "/s per unit site mineral", nonneg, "f_max: rate cap on income from the site's mineral")
            .search(0.003, 0.1).log().grade("D"),
        r("light_half", "fraction of open sky", nonneg, "light response half-saturation").search(0.05, 1.5).grade("B"),
        r("specific_leaf_area_m2_per_kg", "m2 leaf per kg leaf dry mass", Range::positive(),
            "SLA: leaf area per leaf mass; LAI = SLA * foliage_kg_per_unit * stock / disc area")
            .search(4.0, 40.0).log().grade("B").prov("literature: Wright et al. 2004 GLOPNET; Poorter et al. 2009 LMA by growth form"),
        r("foliage_kg_per_unit", "kg leaf dry mass per org-unit of foliage", Range::positive(),
            "stock-to-mass map: LAI_ref * A_closed / (SLA * alpha * W_max), A_closed the crown disc (one face for a ground cover)")
            .search(0.001, 1.0).log().grade("C").prov("derived: Asner et al. 2003 biome LAI of a closed stand of the real analog"),
        r("rooting_depth", "reference voxels (0.25 m)", nonneg, "root box depth below the support")
            .scale(Scale::Length).evolve().grade("C"),
        r("rooting_radius", "reference voxels (0.25 m)", nonneg, "root box half-width")
            .scale(Scale::Length).grade("C"),
        r("wilt_water", "available water (0 wp, 1 fc)", finite, "mu = 0 at and below").evolve().grade("B").prov("measured"),
        r("full_water", "available water", finite, "mu = 1 at and above").evolve().grade("B").prov("measured"),
        r("transpiration_m_per_s", "m/s over closed canopy", nonneg, "depth drawn per square metre of covered ground at full moisture and air demand")
            .scale(Scale::None).grade("D").prov("derived: 48 mm per game day"),
        r("establish_water_min", "available water", finite, "germination moisture gate").evolve().grade("B"),
        r("establish_light_min", "sky visibility", finite, "germination light gate").evolve().grade("C"),
        r("saturated_pore", "pore fraction of capacity", finite, "a root voxel at or above this is saturated")
            .search(0.8, 1.0).grade("B"),
        r("stress_rate_per_s", "/s fraction of gap", nonneg, "aeration stress rise").search(0.001, 0.2).log().grade("D"),
        r("relax_rate_per_s", "/s fraction of gap", nonneg, "aeration stress recovery").evolve().grade("B"),
        r("establish_saturated_max", "fraction of root box saturated", finite, "germination ceiling and adult stress onset")
            .evolve().grade("C"),
        r("establish_soil_share_max", "fraction of root box cells that are soil (1 = no gate)", fraction,
            "thin-soil germination gate: a seed starts only where soil is at most this share of its root box")
            .grade("N").prov("decision"),
        r("drown_depth_m", "m of water", nonneg, "standing water over the support that kills the stand")
            .evolve().grade("D").prov("tuned"),
        r("water_depth_min_m", "m of settled standing water", nonneg, "needed on or beside the site").evolve().grade("B"),
        r("rootstock_after_s", "s (0 = no rootstock)", nonneg,
            "rootstock: out of its water band (under water_depth_min_m, over drown_depth_m) this long, the shoots die back and the stand lies dormant instead of starving or drowning")
            .search(0.0, 2880.0),
        r("rootstock_depth_m", "m of standing water", nonneg,
            "rootstock: the deepest water a runner lays dormant rootstock under on the lake bed, where no shoot can stand")
            .search(0.5, 2.5),
        r("hop", "reference voxels (0.25 m)", nonneg, "dispersal radius / wind kernel scale")
            .scale(Scale::Length).evolve().log().grade("D"),
        r("clonal_share", "fraction of packages", fraction, "runner/rhizome share").search(0.0, 1.0).grade("C").prov("tuned"),
        r("spore_tries", "tries", Range::at_least(1.0), "a spore package's landing attempts").evolve().grade("C").prov("tuned"),
        r("seed_mass", "minimum packages", Range::at_least(1.0), "seed size and lottery weight").evolve().grade("D"),
        r("fellable", "role (true / false)", finite, "standing stands may receive colony fell orders")
            .optional().grade("N").prov("decision: FELLABLE-FLAG, HUD owner's interim role call, 2026-10-22"),
        r("overtop_per_check", "probability per check", fraction, "a seedling comes up through a ground cover overtop_covers allows")
            .evolve().grade("C").prov("tuned"),
        // A list of species names, not a number: the row documents it, and no numeric
        // leaf ever matches it (hence optional). Empty = any ground cover (the woody rule).
        r("overtop_covers", "species names ([] = any ground cover)", finite, "the ground covers a seedling may come up through")
            .optional().grade("N").prov("decision"),
        r("crown_height_m.*", "m", nonneg, "crown top above the support [min, max]").evolve().grade("B"),
        r("crown_radius_m.*", "m", nonneg, "crown half-width [min, max]").evolve().grade("B"),
        r("graze_refuge", "fraction of each layer's capacity", Range::closed(0.0, 1.0).open_hi(), "foliage no bite can take")
            .search(0.0, 0.6).grade("B"),
        r("defence_per_bite", "fraction toward 1 per bite", fraction, "induced defence rise")
            .evolve().log().grade("D").prov("measured"),
        r("defence_half_life_s", "s (<= 0: no decay)", finite, "induced defence half-life once grazing stops")
            .evolve().log().grade("D"),
        r("nectar_per_s", "org-units/s per stand", nonneg, "reserve an adult stand moves into nectar per second, in daylight")
            .grade("N").prov("decision"),
        r("nectar_cap", "org-units per stand", nonneg, "the most nectar an adult stand holds").grade("N").prov("decision"),
        r("nectar_mineral_fraction", "fraction of organic", fraction, "mineral a unit of nectar carries (pollen lumped in)").grade("N").prov("decision"),
        r("nectar_pigment_strength", "x full-strength pigment nectar", nonneg, "BELLWING-PIGMENT: a unit of this nectar counts as this many units of full-strength pigment nectar toward a feeder's nectar_pigment (0: none); the pigment itself (nectar_pigment: none, Magenta, Amber) is a switch, no row"),
        r("fruit_per_s", "org-units/s per stand", nonneg, "reserve an adult stand moves into hanging fruit per second, in daylight")
            .grade("N").prov("decision"),
        r("fruit_cap", "org-units per stand", nonneg, "the most fruit an adult stand holds").grade("N").prov("decision"),
        r("fruit_drop_s", "s", nonneg, "ripe fruit left uneaten this long falls to the litter at the stand's site").grade("N").prov("decision"),
        r("fruit_rest_s", "s", nonneg, "mean rest (exponential, per stand) after a crop falls uneaten or is eaten out before the stand flowers again; 0 none")
            .search(0.0, 14_400.0),
        r("flower_s", "s", nonneg, "FLOWER-FRUIT: a crop's flowers stand open this long (nectar, near-IR, visits counted) before the fruit sets; 0 no flowering stage, every crop sets in full")
            .search(0.0, 7200.0).prov("decision"),
        r("fruit_cost", "reserve per unit of fruit", Range::at_least(1.0), "FLOWER-FRUIT: reserve a unit of edible fruit costs; the overhead beyond the fruit is respired")
            .search(1.0, 4.0).prov("decision"),
        r("fruit_dry_water", "available water (0 wp, 1 fc)", Range::fraction(), "FRUIT-RAIN: a crop sets nothing when the root box's mean available water is at or below this (a ramp to fruit_wet_water); too dry to set, the stand rests; both 0: water never limits the set")
            .search(0.0, 0.4).prov("ECO-REBALANCE working default"),
        r("fruit_wet_water", "available water (0 wp, 1 fc)", Range::fraction(), "FRUIT-RAIN: a crop sets in full when the root box's mean available water is at or above this")
            .search(0.3, 0.8).prov("ECO-REBALANCE working default"),
        r("pollination_floor", "fraction of a full crop", fraction, "FLOWER-FRUIT: the share of a full crop a flowering no pollinator visited sets")
            .search(0.0, 0.5).prov("decision"),
        r("pollination_visits", "visits", nonneg, "FLOWER-FRUIT: pollinator visits to a flowering that set a full crop (the floor rising linearly to it); 0 any visit")
            .search(0.0, 10.0).prov("decision"),
        r("fruit_mineral_fraction", "fraction of organic", fraction, "mineral a unit of fruit carries (small, not zero)").grade("N").prov("decision"),
        r("fruit_handling", "fraction of a plain fruit's bite", Range::closed(0.0, 1.0).open_lo(), "NUTS: scales a frugivore's bite of this fruit (vaulttree nuts 1.0, SP-PROTEIN: per dry organic a squirrel's ~1 g kernel in 0.5-2 min matches pulp at several wet g/min, 75-85 % water)")
            .search(0.1, 1.0).grade("N").prov("decision"),
        r("fruit_seeds_in_gut", "switch (true / false)", finite, "NUTS: an eaten fruit's seeds ride in the gut and are voided alive (false: a nut, the seed itself, destroyed)")
            .optional().grade("N").prov("decision"),
        r("fruit_sight_m", "m (0 = no limit)", nonneg, "NUTS: an eater sees this fruit only within this of the crown's middle (vaulttree nuts 2 m: found by close search in the canopy)")
            .search(0.0, 6.0).grade("N").prov("decision"),
        r("nectar_between_share", "fraction of the rate and the cap", fraction, "BLOOMCROWN-FRUIT: nectar a species with a flowering stage makes between flowerings, this share of nectar_per_s up to this share of nectar_cap (sips there are no visits); 0 none")
            .search(0.0, 0.5).grade("N").prov("decision"),
        r("fruit_fall_seed_share", "fraction of fallen fruit organic", fraction, "BLOOMCROWN-FRUIT: share of an uneaten crop that falls as seed into the stand's own site's bank (bloomcrown 0.1, the seedporter gut's seeds_per_fruit_organic); the rest is litter")
            .search(0.0, 0.3).grade("N").prov("decision"),
        r("night_bloom_scale", "fraction of the day rate", fraction, "nectar and fruit made at night out of the night budget")
            .search(0.0, 1.0).grade("N").prov("decision"),
        r("night_floor", "fraction of reserve cap", fraction, "the reserve a stand keeps for dawn; the night budget spends only above it")
            .search(0.0, 0.8).grade("N").prov("decision"),
        r("night_min_s", "s", Range::at_least(1.0), "the night budget is spread over at least this long, so it stays bounded near dawn")
            .search(60.0, 3600.0).log().grade("N").prov("numerics"),
        r("runner_reach", "voxels (not rescaled)", nonneg, "columns sideways a runner daughter may root from its parent")
            .search(1.0, 3.0),
        r("runners_overtop", "switch (true / false)", finite, "a runner may root on a ground cover overtop_covers allows, displacing it")
            .optional().grade("N").prov("decision"),
        r("establish_light_margin", "multiple of upkeep (0 = no gate)", nonneg,
            "canopy gate: a seed or runner comes up only where its newborn's income under the light through taller foliage is this multiple of its upkeep")
            .search(0.0, 2.0).grade("N").prov("decision"),
        r("runner_support_s", "s", nonneg, "how long a parent feeds its runner daughter's shortfall (0 = none)")
            .search(0.0, 7200.0).grade("N").prov("decision"),
        r("runner_support_share", "fraction of the shortfall", fraction, "share of a supported runner daughter's shortfall its parent pays")
            .search(0.0, 1.0).grade("N").prov("decision"),
        r("dispersal", "mode (Drop, Wind, Spores, Water, Wald)", finite, "how the species' seeds travel")
            .optional().grade("N").prov("decision"),
        r("wald_mean_m", "m", nonneg, "Wald dispersal: the WALD (inverse-Gaussian) kernel's mean distance, the wind knob")
            .search(0.25, 6.0).log(),
        r("wald_shape_m", "m", nonneg, "Wald dispersal: the WALD kernel's shape lambda; CV = sqrt(mean / lambda)")
            .search(0.1, 4.0).log(),
        r("seed_release_share", "fraction of crown height (0 = fixed kernel)", fraction,
            "Wald from the crown: release height H = share * crown height; mean H*U/F, shape H/(2a)")
            .search(0.3, 1.0).grade("B").prov("anatomy: the shelves' band"),
        r("seed_fall_m_per_s", "m/s", Range::positive(), "Wald from the crown: the seed's terminal fall speed F")
            .search(0.5, 2.5).log().grade("A").prov("literature: Green 1980 samaras 0.7-1.2 m/s; Augspurger 1986"),
        r("burr_pickup", "probability per contact at coat 1", fraction, "burrs: a donor's seed latches onto an animal stepping onto its face")
            .search(0.0, 0.5),
        r("burr_retention_mean_m", "m walked", nonneg, "burrs: mean distance a seed rides before it falls off (Weibull)")
            .search(0.5, 16.0).log(),
        r("burr_retention_shape", "-", Range::positive(), "burrs: Weibull shape k of the retention curve (1 exponential, < 1 a falling detachment rate)")
            .search(0.3, 2.0),
        r("cure_water", "available water (0 wp, 1 fc)", nonneg, "curing: the root box counts as dry below this")
            .search(0.0, 0.5),
        r("cure_after_s", "s (0 = never cures)", nonneg, "curing: dry this long, the stand drops its foliage and goes dormant")
            .search(0.0, 7200.0),
        r("cure_shed", "fraction of foliage", fraction, "curing: share of the foliage dropped to the litter at once")
            .search(0.0, 1.0),
        r("cure_upkeep", "fraction of maintenance", fraction, "curing: a dormant stand's maintenance against its waking rate")
            .search(0.0, 1.0),
        r("cure_resume_water", "available water", nonneg, "curing: a dormant stand wakes and reflushes at and above this")
            .search(0.0, 1.0),
        r("cure_max_s", "s (0 = no limit)", nonneg, "curing: dormant this long, the drought kills the stand")
            .search(0.0, 86400.0),
        r("cure_cover", "cover ratio (0 = off)", nonneg, "curing: below the wake water, a stand whose usable income covers less than this of its upkeep counts as dry")
            .search(0.0, 2.0),
        r("cured_srgb", "sRGB 0x00RRGGBB (look, 0 = the species' palette)", nonneg, "the plain-voxel colour of a cured stand's crown")
            .optional().grade("N").prov("decision"),
        // Optional: empty (no row matched) for a species whose model has no states.
        r("foliage_state_below.*", "fraction of total foliage capacity (descending)", fraction, "presentation: the total foliage fraction below which each reduced foliage state of the baked model is drawn")
            .optional().grade("N").prov("decision"),
        r("foliage_state_hysteresis", "fraction of total foliage capacity", fraction, "presentation: how far above a state's threshold a stand must regrow to return to the fuller state")
            .grade("N").prov("decision"),
        r("founder_per_m2", "founders per m2 of habitat", nonneg, "founding: stands per square metre of ground the species' own gates pass on")
            .search(0.0, 10.0),
        r("founder_colony", "stands", Range::at_least(1.0), "founding: the size of one founder colony").search(1.0, 64.0),
        r("founder_cap", "stands", nonneg, "founding: the cap a world puts on this species' founders").search(0.0, 4000.0),
        r("founder_spread", "fraction (0 = colonies from the front of the habitat's order)", fraction,
            "founding: how evenly the colony anchors are spread over the species' ordered habitat")
            .grade("N").prov("decision"),
        r("dark_sky_max", "sky visibility (0 = no dark habitat)", fraction, "dark habitat: a site at or above this sky is not dark")
            .search(0.0, 0.8),
        r("dark_sky_full", "sky visibility", fraction, "dark habitat: a site at or below this sky is fully dark")
            .search(0.0, 0.4),
        r("dark_uptake_per_s", "organic/s per unit mycelium at darkness 1", nonneg, "dark habitat: seep income, with its own mineral")
            .search(0.0, 0.03).grade("D"),
        r("dark_damp", "available water (0 wp, 1 fc)", nonneg, "dark habitat: least available water a fully dark site reads")
            .search(0.0, 1.0).grade("D"),
        r("dark_establish_min", "darkness (0 = off)", fraction, "dark habitat: darkness that opens the substrate gate with no substrate")
            .search(0.0, 1.0),
        r("dark_spore_bias", "weight per unit darkness", nonneg, "dark habitat: spore landings weigh 1 + bias * darkness")
            .search(0.0, 10.0),
        r("dark_founder_share", "fraction of founders", fraction, "founding: share of founders placed on the darkest faces, no log laid")
            .search(0.0, 1.0),
        r("profile.*.wood_fraction_max", "fraction of wood_max (inf: the last stage)", Range::nonneg_or_inf(), "a stage applies up to this wood fraction")
            .evolve().grade("C"),
        r("profile.*.height_m_max", "m", Range::positive(), "a stage's crown-height ceiling (a capped seedling)")
            .optional().evolve().grade("B"),
        r("profile.*.layers.*.band.*", "fraction of crown height", Range::fraction(), "a layer's band [bottom, top]")
            .evolve().grade("C"),
        r("profile.*.layers.*.radius", "fraction of crown radius", Range::closed(0.0, 1.0).open_lo(), "a layer's radius")
            .grade("C"),
        r("profile.*.layers.*.share", "fraction of the stage's foliage", nonneg, "a foliage layer's share (a trunk's is 0)")
            .evolve().grade("C"),
        r("profile.*.layers.*.porosity", "fraction transmitted", Range::fraction(), "light a layer lets through")
            .evolve().grade("C"),
    ]
}

/// [`VineConfig`]'s rows, relative to `flora.latticevine`.
fn vine_rows() -> Vec<Row> {
    let nonneg = Range::nonneg();
    let positive = Range::positive();
    let area = Scale::Area;
    vec![
        r("rooting_depth", "reference voxels (0.25 m)", nonneg, "root box depth").scale(Scale::Length).evolve().grade("C"),
        r("rooting_radius", "reference voxels (0.25 m)", nonneg, "root box radius").scale(Scale::Length).evolve().grade("C"),
        r("transpiration_m3_per_s", "m3/s per reference face", nonneg, "water per full face").scale(area).grade("D").prov("derived"),
        r("wilt_water", "available water", nonneg, "mu = 0 at and below").evolve().grade("B"),
        r("full_water", "available water", nonneg, "mu = 1 at and above").evolve().grade("B"),
        r("dry_water", "available water", nonneg, "the root box is dry below").evolve().grade("C"),
        r("wet_water", "available water", nonneg, "and wet again above").evolve().grade("C"),
        r("dry_spell_s", "s", nonneg, "dry this long: dormant").evolve().grade("C"),
        r("wet_spell_s", "s", nonneg, "wet this long: regreens").evolve().grade("C"),
        r("leaf_fall_s", "s", positive, "a dormant face drops its leaf over this").grade("C"),
        r("assimilation", "organic/s per reference face", nonneg, "income per full face in full light")
            .scale(area).evolve().log().grade("C"),
        r("underside_light", "fraction", nonneg, "light factor on a downward face").evolve().grade("B"),
        r("leaf_mass", "org-units per reference face", positive, "leaf tissue per full face").scale(area).evolve().grade("C"),
        r("runner_mass", "org-units per reference face", nonneg, "runner tissue per face").scale(area).evolve().grade("C"),
        r("leaf_upkeep", "organic/s per reference face", nonneg, "leaf maintenance").scale(area).evolve().grade("B"),
        r("wood_upkeep", "organic/s per reference face", nonneg, "runner maintenance").scale(area).evolve().grade("B"),
        r("regrow_rate", "leafiness/s", nonneg, "a face's releafing rate").evolve().grade("B"),
        r("spread_cost", "org-units per reference face", nonneg, "a new face's cost (at least its runner)")
            .scale(area).evolve().grade("C"),
        r("spread_check_s", "s", positive, "how often a vine tries to spread").grade("C"),
        r("sister_cost", "org-units per reference face", nonneg, "a sister vine's cost").scale(area).evolve().grade("C"),
        r("sister_min_dist", "faces", nonneg, "a sister roots at least this far along the cover").evolve().grade("C"),
        r("contest_threshold", "leafiness", Range::fraction(), "a face below this is contestable").evolve().grade("C"),
        r("contest_check_s", "s", positive, "the contest wheel's period").grade("C"),
        r("spur_reserve_min", "org-units per reference face", nonneg, "reserve per face before a flowering cycle")
            .scale(area).evolve().grade("C"),
        r("spread_hold", "multiples of spur_reserve_min per face", nonneg, "reserve kept back from spreading and sisters for flowering; 0 spends it all")
            .search(0.0, 6.0),
        r("spur_share", "fraction of covered faces", Range::fraction(), "long-run share of bunches carrying a flower or fruit at once (FRUIT-BUNCH: of a bloom's bunches; with blooms off, of faces); each rests a random (exponential) time between cycles")
            .search(0.02, 0.5),
        r("bud_s", "s", nonneg, "bud phase").evolve().grade("C"),
        r("flower_s", "s", nonneg, "flower phase").evolve().grade("C"),
        r("fruit_s", "s", nonneg, "fruit phase").evolve().grade("C"),
        r("spent_s", "s", nonneg, "spent phase").evolve().grade("C"),
        r("nectar_per_face_s", "org-units/s per reference face", nonneg, "long-run nectar a covered face offers: production per unit of vine area (a flower holds this times the mean cycle)")
            .scale(area).evolve().log().grade("C"),
        r("nectar_pigment_strength", "x full-strength pigment nectar", nonneg, "BELLWING-PIGMENT: a unit of vine nectar counts as this many units of full-strength pigment nectar toward a feeder's nectar_pigment (0: none; the pigment itself is a switch, no row)"),
        r("faces_per_bloom", "covered faces", nonneg, "POLLINATION (Wrysk: 'one bloom spans about 30 faces'): the covered faces of one direction are cut into blooms of about this many, whatever the coverage (POLLINATION-3: a touching patch under twice this is one bloom, a bigger one is cut into pieces of about this many): they start together, pool their nectar, read as one flower and one visit pollinates them all; 0: every face flowers alone")
            .prov("decision"),
        r("bloom_span_m", "m (a bloom's widest side)", nonneg, "POLLINATION-2: blooms are cut from cubes this wide (the largest power of two voxels within it), so thin cover makes smaller blooms, never wider ones; at or below one voxel every face flowers alone")
            .search(1.0, 4.0),
        r("bunch_square", "covered faces (a square's side)", nonneg, "FRUIT-BUNCH (Wrysk 2026-12-07: fewer, bigger bunches): a bloom flowers and fruits only as bunches, one in each square of this many faces a side of its wall (and on its least face when it has none of those spots); each bunch makes the nectar and fruit of its share of the bloom's faces; 0: one bunch a bloom")
            .search(0.0, 8.0),
        r("bunch_handful", "ordinary bites", nonneg, "FRUIT-BUNCH: an eater's bite at a vine bunch is this many of its ordinary fruit bites (within its gut's room and the bunch's stock)")
            .search(1.0, 6.0),
        r("fruit_per_face_s", "org-units/s per reference face", nonneg, "long-run bead fruit a covered face sets: production per unit of vine area (a bunch holds this times the mean cycle) when every flower is pollinated")
            .scale(area).evolve().log().grade("C"),
        r("fruit_cost", "reserve per unit of fruit", Range::at_least(1.0), "FLOWER-FRUIT: reserve a unit of bead fruit costs; the overhead beyond the fruit is respired")
            .search(1.0, 4.0).prov("decision"),
        r("fruit_dry_water", "available water (0 wp, 1 fc)", Range::fraction(), "FRUIT-RAIN: a vine sets none of its part of a bunch when its water (mean over its faces of root box or wall, the wetter) is at or below this (a ramp to fruit_wet_water); both 0: water never limits the set")
            .search(0.0, 0.4).prov("ECO-REBALANCE working default"),
        r("fruit_wet_water", "available water (0 wp, 1 fc)", Range::fraction(), "FRUIT-RAIN: a vine sets its full part of a bunch when its water is at or above this")
            .search(0.3, 0.8).prov("ECO-REBALANCE working default"),
        r("pollination_floor", "fraction of a full bunch", Range::fraction(), "FLOWER-FRUIT: the share of a full bunch a flower no pollinator visited sets")
            .search(0.0, 0.5).prov("decision"),
        r("pollination_visits", "visits", nonneg, "FLOWER-FRUIT: pollinator visits to a flower that set a full bunch; 0 any visit")
            .search(0.0, 4.0).prov("decision"),
        r("energy_density", "energy per org-unit", nonneg, "vine tissue energy").grade("D"),
        r("mineral_fraction", "mineral per org-unit", Range::fraction(), "vine tissue mineral: the store it draws from its root, and what its leaf, nectar and fruit carry")
            .prov("decision"),
        r("founders", "vines", nonneg, "founder vines rooted on a fresh world: the floor under the area count").evolve().grade("C"),
        r("founders_per_m2", "vines per m2 of world floor", nonneg, "founder vines per square metre: max(founders, round(this * area))")
            .search(0.0, 0.25),
        r("founder_reserve", "org-units per reference face", nonneg, "each founder's starting reserve")
            .scale(area).evolve().grade("C"),
        r("founder_spacing", "voxels (not rescaled)", nonneg, "the fewest voxels between two founders' roots")
            .search(2.0, 24.0),
        r("founder_spread_m", "m of floor", nonneg, "floor distance founders keep while the walls allow it; the rest fill at founder_spacing; 0 off")
            .search(0.0, 8.0),
        r("seed_max_age_s", "s", nonneg, "a banked latticevine seed (voided from a gut) older than this at its check falls to litter")
            .evolve().log().grade("C"),
        r("seep_drinker", "switch (true / false)", Range::any(), "VINE-SEEP: faces also drink the pore water of the wall cell they cling to (the aquifer under the table), beside the root box")
            .optional().grade("N").prov("decision"),
    ]
}

/// SAVE-DEFAULTS (Wrysk 2026-11-30: "yes existing saves take new defaults"): a species'
/// past defaults, so a save holding one loads at today's ([`Row::retired`]).
/// - Stonecushion, SUCCULENT (2026-12-05): its water, store, light, defence and curing.
/// - Stonecushion, STONECUSHION-ROCK (2026-12-05): its drowning depth.
/// - Stonecushion, ROCK-FOUNDERS (2026-12-05) and STONECUSHION-2 (2026-12-08): its clonal
///   share.
/// - Siphonreed, REED-ROOTSTOCK (2026-12-08): its die-back and dormant upkeep.
/// - Springturf, ECO-REBALANCE DRY-SOIL (2026-12-11): its curing delay.
/// - Bloomcrown, FRUIT-DROP (2026-12-11): its fruit hang time and the defaults derived from the crop cycle.
/// - Every photosynthetic species, the light rule (Wrysk 2026-12-14): its basal upkeep, derived
///   at `p_world` since, at the default clocks ([`retired_maintenance`]).
fn retire_species_defaults(species: Species, row: Row) -> Row {
    if row.path.rsplit('.').next() == Some("maintenance")
        && let Some(old) = retired_maintenance(species)
    {
        return row.retired(&[old]);
    }
    let old: &[f64] = match (species, row.path.rsplit('.').next().unwrap_or("")) {
        (Species::Stonecushion, "light_half") => &[0.3],
        (Species::Stonecushion, "reserve_cap") => &[0.5],
        (Species::Stonecushion, "transpiration_m_per_s") => &[0.048 / 7200.0],
        (Species::Stonecushion, "defence_per_bite") => &[0.003],
        (Species::Stonecushion, "establish_light_min") => &[0.4],
        (Species::Stonecushion, "cure_water" | "cure_after_s" | "cure_shed" | "cure_resume_water" | "cure_cover") => &[0.0],
        (Species::Stonecushion, "cure_upkeep") => &[1.0],
        // STONECUSHION-ROCK (2026-12-05): its drowning depth. Its thin-soil gate is a new
        // knob (a save without it takes the default by serde), so it has no retired value.
        (Species::Stonecushion, "drown_depth_m") => &[0.02],
        // ROCK-FOUNDERS (2026-12-05) and STONECUSHION-2 (2026-12-08): mostly offsets (0.8),
        // from all wind seed (0, main's old default) and the trial branch's half (0.5).
        // Its founder colony and spread are read only at founding, which a loaded save is
        // past, so neither is retired.
        (Species::Stonecushion, "clonal_share") => &[0.0, 0.5],
        // REED-ROOTSTOCK (2026-12-08): the reed's shoots die back whole and its rootstock
        // sleeps at a tenth of its upkeep. Its two rootstock knobs are new (a save without
        // them takes the default by serde), so neither is retired.
        (Species::Siphonreed, "cure_shed") => &[0.0],
        (Species::Siphonreed, "cure_upkeep") => &[1.0],
        // ECO-REBALANCE DRY-SOIL (2026-12-11): turf cures after half a world day, not 1800 s.
        (Species::Springturf, "cure_after_s") => &[1800.0],
        (Species::Bloomcrown, "fruit_drop_s") => {
            return row.prov("Wrysk 2026-12-11, card 20261211-awd8e").retired(&[27_000.0]);
        }
        // The saved config carries these derived defaults too. Retire their old values
        // together with the hang time so the fruit and nectar budgets follow the new cycle.
        (Species::Bloomcrown, "fruit_cap") => &[0.20248546400090464],
        (Species::Bloomcrown, "fruit_per_s") => &[0.00006715935787758031],
        (Species::Bloomcrown, "nectar_cap") => &[0.0031480949005115774],
        (Species::Bloomcrown, "nectar_per_s") => &[0.00006296189801023155],
        _ => return row,
    };
    row.retired(old)
}

/// **A photosynthetic species' basal upkeep before the light rule** (Wrysk 2026-12-14): derived
/// at the biomass reference `P_BIOMASS_REF` = 3 at the default clocks, as every save before it
/// holds it (`derive::photo_maintenance`). The light rule derives it at `p_world` (18 at the
/// default clocks), six times these. `None` for the glowcap, whose upkeep did not move. A save
/// made at other clocks holds other values and keeps them.
pub(crate) fn retired_maintenance(species: Species) -> Option<f64> {
    Some(match species {
        Species::Bloomcrown => 0.00031752257830851516,
        Species::Umbrellafrond => 0.00026325508310669617,
        Species::Springturf => 0.0007315584531356865,
        Species::Stonecushion => 3.2369626538411804e-5,
        Species::Velvetpad => 5.725240068018416e-5,
        Species::Vaulttree => 0.00012607151849751018,
        Species::Lanternberry => 0.0002056441881079844,
        Species::Siphonreed => 0.0002957530430858711,
        Species::Glowcap => return None,
    })
}

/// [`crate::MyceliumConfig`]'s rows, relative to `flora.mycelium` (MYC-FIELD,
/// `design/glowcap-troops-plan-2026-12-14.md`, the knob table).
fn mycelium_rows() -> Vec<Row> {
    let nonneg = Range::nonneg();
    let fraction = Range::fraction();
    vec![
        r("k_litter", "kg mycelium per kg litter", nonneg, "mycelium: a face's capacity per unit of its litter").search(0.01, 0.2).log().prov("proposed"),
        r("k_wood", "kg mycelium per kg dead wood", nonneg, "mycelium: a face's capacity per unit of its dead wood").search(0.005, 0.1).log().prov("proposed"),
        r("dark_capacity_per_m2", "kg/m2 at darkness 1", nonneg, "mycelium: a dark face's capacity with no food on it").search(0.002, 0.05).log().prov("proposed"),
        r("growth_per_s", "/s at full wetness", nonneg, "mycelium: logistic growth toward the face's capacity").prov("derived: doubles in a quarter day"),
        r("upkeep_per_s", "/s", nonneg, "mycelium: upkeep, respired (paid from food first)").prov("derived: 14 % a day"),
        r("fruit_per_s", "/s at full wetness", nonneg, "mycelium: tissue paid into the network's fruiting store").prov("derived: a quarter of the mass a wet day"),
        r("uptake_per_s", "kg food per kg mycelium per s at full wetness", nonneg, "mycelium: most litter and dead wood taken").prov("derived"),
        r("food_yield", "fraction", fraction, "mycelium: share of the food taken that becomes tissue (the rest respired)").search(0.2, 0.7).grade("A"),
        r("seep_per_s", "/s at darkness 1 and full wetness", nonneg, "mycelium: drip water's food in the dark, booked seep").prov("derived"),
        r("spread_per_s", "/s at full wetness", nonneg, "mycelium: sent to each poorer neighbour").prov("derived: a 0.37 m a day front"),
        r("dry_below", "wetness (0..1)", fraction, "mycelium: a face drier than this loses mycelium; a network's wet spell breaks under it").search(0.1, 0.5),
        r("dry_death_per_s", "/s on bone-dry ground", nonneg, "mycelium: drying loss in shade, to litter").prov("derived: half in 3 days"),
        r("sun_death_per_s", "/s per unit sun on bone-dry ground", nonneg, "mycelium: extra drying loss in sun, to litter").prov("derived: a dry meadow halves in half a day"),
        r("over_death_per_s", "/s of the excess", nonneg, "mycelium: loss of mycelium over its face's capacity, to litter"),
        r("gone_per_m2", "kg/m2", nonneg, "mycelium: a losing face under this dies whole and its network clears").search(1.0e-4, 2.0e-3).log(),
        r("graze_fraction", "fraction of a face's mycelium", fraction, "mycelium: what a grazer can reach"),
        r("store_cap_share", "fraction of the network's mass", nonneg, "mycelium: a network's store cap and flush size (between troop_min_kg and troop_max_kg)").search(0.25, 1.5),
        r("flush_wet", "wetness (0..1)", fraction, "mycelium: mean wetness at which a network's wet spell grows").search(0.3, 0.9),
        r("flush_wet_s", "s", nonneg, "mycelium: wet spell before a network may flush").prov("derived: an eighth of a day"),
        r("troop_min_kg", "kg", nonneg, "mycelium: the smallest troop (and least store cap)").search(0.003, 0.03).log(),
        r("troop_max_kg", "kg", nonneg, "mycelium: the biggest troop (and most store cap)").prov("decision: Wrysk S2 2026-12-14"),
        r("troop_rise_s", "s", nonneg, "mycelium: a troop comes up from its store over this").prov("derived: a sixth of a day"),
        r("troop_life_s", "s", nonneg, "mycelium: a troop's life from its flush to its fade").prov("derived: a day"),
        r("troop_fade_s", "s", nonneg, "mycelium: a faded troop's caps die to the litter over this").prov("derived: an eighth of a day"),
        r("cap_dry_factor", "x the mycelium's drying", nonneg, "mycelium: caps on drying ground wither this much faster").search(1.0, 20.0).log(),
        r("spore_tries", "spores", nonneg, "mycelium: spores a troop casts at its peak").search(0.0, 16.0),
        r("spore_reach_m", "m", nonneg, "mycelium: farthest a spore lands from its troop").search(2.0, 30.0),
        r("inoculum_kg", "kg", nonneg, "mycelium: what a spore founds a network with, out of the caps").search(5.0e-6, 1.0e-4).log(),
        r("found_wet_min", "wetness (0..1)", fraction, "mycelium: least wetness a spore founds on"),
        r("found_spacing_m", "m", nonneg, "mycelium: least distance between a new world's networks").search(0.5, 8.0),
        r("found_radius_m", "m", nonneg, "mycelium: radius of a new world's network at capacity"),
        r("troop_radius_m.*", "m", nonneg, "mycelium: a troop's spread [smallest, healthiest], linear in its peak").prov("decision: Wrysk 2026-12-14"),
        r("cap_mass_kg.*", "kg dry", nonneg, "mycelium: a full cap's mass per model size, smallest first").prov("decision: Wrysk S2 2026-12-14"),
        r("size_counts.*", "caps", nonneg, "mycelium: most caps of each size from the biggest that fits down").grade("N").prov("numerics"),
    ]
}

fn rows() -> Vec<Row> {
    let mut rows = Vec::new();
    for s in Species::ALL {
        let at = format!("flora.{}", s.name());
        let gc = FloraConfig::default().species(s).ground_cover;
        rows.extend(species_rows(gc).into_iter().map(|row| retire_species_defaults(s, row.under(&at))));
    }
    rows.extend(vine_rows().into_iter().map(|row| row.under("flora.latticevine")));
    rows.extend(mycelium_rows().into_iter().map(|row| row.under("flora.mycelium")));
    let nonneg = Range::nonneg();
    let positive = Range::positive();
    let fraction = Range::fraction();
    rows.extend([
        r("flora.column_index", "off / index / settle", Range::any(),
            "equivalent plant-step strategies: searches and full settling, indexed lookups, or indexed lookups and touched-face settling")
            .grade("N").prov("numerics"),
        r("flora.light_extinction_k", "dimensionless", nonneg,
            "k_ext: Beer-Lambert light extinction, exp(-k_ext (1-porosity) LAI) per foliage layer")
            .search(0.3, 0.9).grade("A").prov("literature: Monsi & Saeki 1953; Jones 1992; Campbell & Norman 1998 (broadleaf 0.5-0.7)"),
        r("flora.transpiration_vpd_ref", "share of the air's capacity at the mean temperature", nonneg,
            "VPD-TRANSPIRE: transpiration rises linearly with the vapour-pressure deficit (1 - RH) C(T)/C(T_mean) to full at this deficit (0: always full)")
            .search(0.1, 0.6).grade("C").prov("literature: E = g D (Jones 1992); stomatal plateau, Monteith 1995; Oren et al. 1999 (g_s ref at 1 kPa, ~0.3 at 26 C)"),
        r("flora.transpiration_vpd_floor", "fraction of full transpiration", fraction,
            "VPD-TRANSPIRE: transpiration left in saturated air (cuticle and leaf warming)")
            .search(0.0, 0.2).grade("C").prov("literature: g_min a few % of g_max, Duursma et al. 2019"),
        r("flora.decomposition", "/s", nonneg, "k_d: litter decomposition").evolve().log().grade("B"),
        r("flora.litter_fragment_boost", "fraction", nonneg, "extra local microbial decay after shredder feeding"),
        r("flora.litter_fragment_radius_m", "m", nonneg, "radius of shredder fragmentation"),
        r("flora.litter_fragment_duration_s", "s", nonneg, "time for fragmentation to fade linearly"),
        r("flora.wood_decomposition", "/s", nonneg, "k_w: dead-wood decomposition").evolve().log().grade("C"),
        r("flora.carrion_decomposition", "/s", nonneg, "k_c: carrion decomposition").evolve().log().grade("A"),
        r("flora.litter_energy_cap", "energy per org-unit", nonneg, "retained energy cap per unit of litter").grade("C"),
        r("flora.fell_wood_fraction", "fraction of woody tissue", fraction, "felling: wood carried to the colony"),
        r("flora.fell_dead_wood_fraction", "fraction of woody tissue", fraction, "felling: stump left as dead wood; together with fell_wood_fraction at most one"),
        r("flora.spoil_seeds", "ride / rot / vanish", Range::any(), "seed banks returned with colony spoil: sprout, become litter, or leave the world").optional(),
        r("flora.initial_mineral", "mineral per site", nonneg, "mineral a site is provisioned with").evolve().log().grade("D"),
        r("flora.seed_check_s", "s", nonneg, "how often a banked site is tested").grade("N").prov("numerics"),
        r("flora.step_every", "ticks", Range::at_least(1.0), "world ticks per plant step below 2x play speed (also the headless default); the period flora.plant_slices is counted at")
            .grade("N")
            .prov("numerics"),
        r("flora.step_every_2x", "ticks", Range::at_least(1.0), "world ticks per plant step from 2x to below 3x play speed; its slices are flora.plant_slices scaled by this over flora.step_every")
            // 2026-12-13 (Wrysk): 80, from the 1x period's 40.
            .retired(&[40])
            .grade("N")
            .prov("numerics"),
        r("flora.step_every_3x", "ticks", Range::at_least(1.0), "world ticks per plant step at 3x play speed and above; its slices are flora.plant_slices scaled by this over flora.step_every").grade("N").prov("numerics"),
        r("flora.plant_slices", "slices", Range::at_least(1.0), "the plant step spread at 1x: slices of the world stepped one per clock tick (1 = whole at every speed); other speeds scale it by their period over flora.step_every, so each tick carries the same share")
            // PLANT-EVERY-TICK (branch `schedule`, 2026-11-30) moves the default from 20; until
            // it merges 20 is the default and this changes nothing.
            .retired(&[20])
            .grade("N")
            .prov("numerics"),
        r("flora.plant_slice_tile", "columns", nonneg, "the slices' shape: 0 = bands of x, n = n x n tiles dealt in a shuffle")
            .grade("N")
            .prov("numerics"),
        r("flora.upkeep_q10", "x per 10 C", positive, "Q10 of plant upkeep around the climate's mean").search(1.0, 4.0),
        r("flora.wind_tries", "tries", Range::at_least(1.0), "a wind seed's draws before the donor keeps its package")
            .search(1.0, 16.0),
        r("flora.burr_cap", "seeds per animal", nonneg, "burrs: the most seeds one animal's coat carries at once")
            .search(1.0, 20.0),
        r("flora.wind_shape", "-", positive, "wind kernel: Lomax shape k (larger is a thinner tail)").search(1.2, 4.0),
        r("flora.wind_scale_hops", "hops", positive, "wind kernel: Lomax scale a, in the species' hops").search(0.5, 8.0),
        r("flora.seed_wind_m_per_s", "m/s", nonneg, "Wald from the crown: mean wind U at release height")
            .search(0.5, 6.0).grade("B").prov("literature: Katul et al. 2005; Nathan et al. 2002 (canopy-top wind ~2 m/s)"),
        r("flora.seed_eddy_ratio", "dimensionless (K / (U H))", positive, "Wald from the crown: eddy diffusivity per unit wind and height; shape = H / (2a)")
            .search(0.03, 0.3).log().grade("B").prov("derived: K = sigma_w^2 T_L, Raupach 1988 / Katul et al. 2005"),
        r("flora.litter_kg_per_unit", "kg dry per org-unit", positive, "SIGHT-PUSH: a litter unit's dry mass, for the pile height an eye sees (springturf's leaf: it sheds 98.6% of the litter)")
            .grade("C").prov("derived: springturf foliage_kg_per_unit 0.0021"),
        r("flora.litter_bulk_density_kg_m3", "kg/m3", positive, "SIGHT-PUSH: leaf litter's bulk density; a pile blocks sight only in whole voxels")
            .grade("B").prov("literature: fresh forest-floor leaf litter 29.6 kg/m3, iForest ifor3184-013"),
        r("flora.dead_wood_kg_per_unit", "kg dry per org-unit", positive, "SIGHT-PUSH: a dead-wood unit's dry mass, for the pile height (PROPOSED: the vaulttree's leaf unit; nothing weighs a wood unit)")
            .grade("D").prov("proposed"),
        r("flora.dead_wood_bulk_density_kg_m3", "kg/m3", positive, "SIGHT-PUSH: decaying wood's density in a pile")
            .grade("B").prov("literature: coarse woody debris, middle decay classes 0.3-0.45 g/cm3, Harmon et al. 1986"),
        r("flora.carrion_kg_per_unit", "kg wet per org-unit", positive, "SIGHT-PUSH: a carrion unit's mass, for the pile height (a ~20 kg frondgrazer over its 346.1-unit body)")
            .grade("C").prov("derived: harvest budget 2026-10-19 §2 over the frondgrazer's stock scale"),
        r("flora.carrion_bulk_density_kg_m3", "kg/m3", positive, "SIGHT-PUSH: a carcass's density in a pile")
            .grade("B").prov("literature: carcass density about 1045 kg/m3 (J-STAGE youton1987 30(3):199)"),
        r("flora.min_layer_area_m2", "m2", positive, "floor on a foliage layer's area in the shade exponent")
            .search(0.01, 0.25),
        r("flora.founder_wood_fractions.*", "fraction of wood_max", fraction, "founding: a founder's starting wood, cycled in placement order")
            .search(0.1, 1.0),
        r("flora.founder_canopy_shade", "fraction of sky", fraction, "founding: sky a crown takes from the sites under it while placing")
            .search(0.2, 0.9),
        r("flora.founder_log_organic", "org-units", nonneg, "founding: dead wood laid under each glowcap founder").search(0.1, 1.0),
        r("flora.founder_patch_spacing_m", "m", nonneg, "founding: least distance between two patch centres").search(0.5, 4.0),
        r("flora.voxel_m", "m", Range::positive(), "the world's cell size, recorded (set from world.voxel_m)").prov("derived"),
        r("flora.film_max_depth_m", "m", nonneg, "glassfilm: deepest standing water a site is wet-eligible under"),
        r("flora.film_extinction_per_m", "/m", nonneg, "glassfilm: light extinction per metre of water"),
        r("flora.film_light_half", "fraction of full light", Range::closed(0.0, 0.5), "glassfilm: light share at which film grows at half its full-light rate (0.5 = linear)")
            .search(0.05, 0.5),
        r("flora.film_growth_per_s", "/s", nonneg, "glassfilm: logistic growth rate at full light"),
        r("flora.film_capacity_per_m2", "org-units per m2", nonneg, "glassfilm: carrying capacity per square metre"),
        r("flora.film_graze_refuge", "fraction of capacity", Range::fraction(), "glassfilm: share of a site's capacity a grazer cannot reach (the refuge it regrows from)")
            .search(0.0, 0.5),
        r("flora.film_land_moisture_min", "pore fill 0..1", nonneg, "glassfilm on wet ground: least face pore fill a dry-surfaced face grows film at (above 1: no land film)"),
        r("flora.film_land_growth_per_s", "/s", nonneg, "glassfilm on wet ground: logistic growth rate at full light"),
        r("flora.film_land_capacity_per_m2", "org-units per m2", nonneg, "glassfilm on wet ground: carrying capacity per square metre at its moisture floor"),
        r("flora.film_land_capacity_wet_per_m2", "org-units per m2", nonneg, "glassfilm on wet ground: carrying capacity per square metre on saturated ground (pore fill 1); linear in pore fill from the face's floor"),
        r("flora.film_shore_band_m", "m", nonneg, "glassfilm on the shore: a dry-surfaced face within this horizontal distance of standing water at or below it is land-wet from film_shore_moisture_min (0: no shore band)"),
        r("flora.film_shore_moisture_min", "pore fill 0..1", nonneg, "glassfilm on the shore: least face pore fill a face in the shore band grows film at"),
        r("flora.film_maintenance_per_s", "/s", nonneg, "glassfilm: upkeep, respired"),
        r("flora.film_spread_per_s", "/s", nonneg, "glassfilm: fragments a neighbour sends per unit of its film"),
        r("flora.film_dry_death_per_s", "/s", nonneg, "glassfilm: loss on a dry or too-deep site, to litter"),
        r("flora.film_wet_min_depth_m", "m", nonneg, "glassfilm: shallowest standing water a site is wet-eligible under (a residue is dry)"),
        r("flora.film_gone_fraction", "fraction of capacity", fraction, "glassfilm: dry film below this share of capacity dies whole to litter"),
        r("flora.film_seed_per_m2", "org-units per m2", nonneg, "glassfilm: founding film per square metre"),
        r("flora.film_n_tissue", "mineral per org-unit", nonneg, "glassfilm: mineral per unit of film tissue, from the site's pool"),
        r("flora.film_energy_density", "energy per org-unit", nonneg, "glassfilm: energy per unit of film tissue"),
        r("flora.groundcover_cover_min", "fraction of a cell", fraction, "ground-cover field: a cover stock under this share of its cell dies whole to the cell's dead wood and litter (no immortal remnants)")
            .search(0.01, 0.2).log(),
        r("flora.groundcover_drown_per_s", "/s", nonneg, "ground-cover field: share of a stock's cover (and stocks) per second that standing water deeper than its drown_depth_m kills")
            .search(1.0 / 600.0, 0.2).log(),
        r("flora.groundcover_root_side_weight", "weight vs own column", nonneg, "ground-cover field: root-access weight of each other column of the rooting_radius footprint against 1 for the face's own (moisture read and drink share)")
            .search(0.0, 1.0),
        r("flora.groundcover_founder_cover", "fraction of a face", fraction, "ground-cover field: cover one founder fills on its face, its stocks at a founder stand's per-face fill")
            .search(0.25, 1.0),
        r("flora.productivity_scale", "x", nonneg, "explicit primary-production multiplier (P_world): scales photosynthetic assimilation, foliage/wood regrowth caps, fruit/nectar output, vine growth/flowers/fruit, and film growth without changing LAI, shading, or transpiration")
            .search(0.25, 10.0).log().prov("decision"),
        r("flora.porous_crowns", "switch (true / false)", Range::any(), "light rule: a foliage layer's porosity lets light through the plants' shade law, exp(-k (1-porosity) LAI); false (the rule since 2026-12-14): a crown shades with its whole leaf area, exp(-k LAI)")
            .grade("N").prov("decision: Wrysk 2026-12-14"),
        r("flora.crown_room", "switch (true / false)", Range::any(), "light rule: two crowns cannot hold leaves in one cell; the stand with more wood (ties to the lower id) holds it, and foliage capacity is alpha * wood * the share of its crown cells a stand holds")
            .grade("N").prov("decision: Wrysk 2026-12-14"),
        r("flora.establish_grown", "switch (true / false)", Range::any(), "light rule: the canopy gate also asks whether the plant grown to wood_max on the face would pay in the light and crown room left it there")
            .grade("N").prov("decision: Wrysk 2026-12-14"),
        r("flora.income_follows_drink", "switch (true / false)", Range::any(), "root water: a stand's moisture factor mu this step is the soil's times min(1, water got / water asked); false: the soil's wetness before anyone drank")
            .grade("N").prov("decision: Wrysk 2026-12-14"),
        r("flora.roots_grow", "switch (true / false)", Range::any(), "root water: an upright plant's root box is the species' box scaled by its crown radius now over its grown crown radius, its radius widened to at least its crown radius now so it reaches the ground under its crown (radius and depth to the nearest voxel, depth at least 1); false: the species' box at every size")
            .grade("N").prov("decision: Wrysk 2026-12-14"),
        r("flora.bigger_drinks_first", "switch (true / false)", Range::any(), "root water: in a soil voxel two or more stands share, the stands' share goes to them by wood, most first (ties to the lower id), each taking its ask until spent; false: split in proportion to the asks")
            .grade("N").prov("decision: Wrysk 2026-12-14"),
    ]);
    rows
}

/// The cross-field rules no single row can state: the anatomy, the propagule split, a
/// newborn that is alive, the latticevine's water and spread thresholds.
pub(crate) fn cross_rules(c: &FloraConfig) -> Result<(), String> {
    if c.fell_wood_fraction + c.fell_dead_wood_fraction > 1.0 {
        return Err("flora.fell_wood_fraction + flora.fell_dead_wood_fraction must be at most one".into());
    }
    for s in Species::ALL {
        species_rules(&format!("flora.{}", s.name()), c.species(s))?;
    }
    vine_rules(&c.latticevine)
}

fn species_rules(at: &str, sc: &SpeciesConfig) -> Result<(), String> {
    let fail = |what: String| Err(format!("{at}: {what}"));
    // The anatomy, before anything else reads it: a stand's layer stocks are binned
    // against this the moment it is created, so a malformed profile is a world that
    // cannot conserve its own foliage rather than a number that looks odd later.
    if sc.profile.is_empty() {
        return fail("profile is empty: every species states its anatomy".into());
    }
    let mut previous = 0.0f64;
    for (i, stage) in sc.profile.iter().enumerate() {
        if stage.wood_fraction_max < previous {
            return fail(format!(
                "profile stage {i} threshold {} is below stage {}'s {previous}: the stages \
                 are read in order",
                stage.wood_fraction_max,
                i.saturating_sub(1)
            ));
        }
        previous = stage.wood_fraction_max;
        if stage.layers.is_empty() {
            return fail(format!("profile stage {i} has no layers"));
        }
        if stage.foliage_layer_count() > MAX_FOLIAGE_LAYERS {
            return fail(format!(
                "profile stage {i} has {} foliage layers, over the {MAX_FOLIAGE_LAYERS} a \
                 stand can hold stocks for",
                stage.foliage_layer_count()
            ));
        }
        let mut share = 0.0;
        for (j, layer) in stage.layers.iter().enumerate() {
            let [lo, hi] = layer.band;
            if hi <= lo {
                return fail(format!(
                    "profile stage {i} layer {j} band {:?} is not a rising interval of the \
                     crown height",
                    layer.band
                ));
            }
            if layer.kind.bears_foliage() {
                share += layer.share;
            } else if layer.share != 0.0 {
                return fail(format!(
                    "profile stage {i} layer {j} is a trunk holding a share of {}: structure \
                     is not foliage",
                    layer.share
                ));
            }
        }
        if (share - 1.0).abs() > 1e-12 {
            return fail(format!(
                "profile stage {i} foliage shares sum to {share}, not one: a stand's layers \
                 would not sum to its foliage"
            ));
        }
    }
    if sc.profile.last().expect("a non-empty profile").wood_fraction_max < 1.0 {
        return fail("the last profile stage must catch a full-grown stand (threshold >= 1)".into());
    }
    let [w_frac, p_frac, q_frac] = sc.propagule_split;
    let sum = w_frac + p_frac + q_frac;
    if (sum - 1.0).abs() > 1e-12 {
        return fail(format!(
            "propagule_split {:?} sums to {sum}, not one: a germination would create or \
             destroy organic matter",
            sc.propagule_split
        ));
    }
    if !(w_frac > 0.0) {
        return fail(format!(
            "propagule_split w_frac is {w_frac}: a species that puts nothing into wood has no \
             package size and can never germinate"
        ));
    }
    if sc.dark_sky_full > sc.dark_sky_max {
        return fail(format!(
            "dark_sky_full {} is over dark_sky_max {}: fully dark must be at least as dark as \
             not dark at all",
            sc.dark_sky_full, sc.dark_sky_max
        ));
    }
    if sc.alive_min > sc.wood_max {
        return fail(format!(
            "alive_min {} is over wood_max {}: every newborn would die on its first growth tick",
            sc.alive_min, sc.wood_max
        ));
    }
    if sc.foliage_state_below.windows(2).any(|w| w[1] > w[0]) {
        return fail(format!(
            "foliage_state_below {:?} is not descending: each reduced state is drawn below \
             the one before it",
            sc.foliage_state_below
        ));
    }
    Ok(())
}

fn vine_rules(vc: &VineConfig) -> Result<(), String> {
    if vc.wet_water <= vc.dry_water {
        return Err(format!(
            "flora.latticevine: wet_water {} must be above dry_water {}",
            vc.wet_water, vc.dry_water
        ));
    }
    if vc.spread_cost < vc.runner_mass {
        return Err(format!(
            "flora.latticevine: spread_cost {} cannot pay the runner_mass {} it builds",
            vc.spread_cost, vc.runner_mass
        ));
    }
    Ok(())
}

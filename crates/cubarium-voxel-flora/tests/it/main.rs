//! Integration tests share one executable; keep new suites as modules here.

mod bloom_nectar;
mod bloomcrown_fruit;
mod bloomcrown_fruit_indep;
mod built_ground;
mod built_ground_contract;
mod dirt_pile_ground;
mod eco_c1_units;
mod cap_spores;
mod colony_take;
mod crown_cache;
mod dark_and_tall;
mod decay_glowcap;
mod defence;
mod flora;
mod flower_fruit;
mod flowering;
mod fruit_rain_bunch_indep;
mod fragment_geometry;
mod glowcap;
mod graze_refuge;
mod harvest_export;
mod knob_wiring;
mod ladder_growth;
mod latticevine;
mod layer_iter;
mod layers;
mod leaf_turnover;
mod life_cycle;
mod model;
mod myc_switch_indep;
mod new_plants;
mod night;
mod night_factor;
mod night_germination;
mod night_upkeep;
mod nut_crop;
mod organism_budget;
mod plant_clock;
mod stand_clock;
mod stand_clock_independent;
mod clock_slices_follow_period_indep;
mod plant_finish_indep;
mod plant_spread;
mod plant_spread_indep;
mod plant_slices_work;
mod plant_every_tick;
mod plant_schedule_indep;
mod plant_clock_rates;
mod plant_water;
mod registry;
mod render_cover_indep;
mod registry_split_agree;
mod replacement;
mod round5a;
mod shade_area;
mod shade_real;
mod sky_cache;
mod small_plant_births;
mod stand_fruit;
mod torus_flora_contract;
mod vine_bloom;
mod vine_bloom_groups;
mod vine_bloom_patch_indep;
mod vine_bunch;
mod vine_patch;
mod vine_seep;
mod voxel_scale_geometry;
mod vpd_air_cut;
mod vpd_transpire;
mod sight_pile_independent;
mod vine_bunch_indep;
mod vine_bunch_owners;
mod stonecushion_succulent_indep;
mod stonecushion_clumps_saves;
mod stonecushion_runners_indep;
mod thin_soil_gate_indep;

/// A photosynthetic species' basal upkeep before the light rule (Wrysk 2026-12-14): derived at
/// the biomass reference, not at `p_world`, at the default clocks. For fixtures that test
/// something else at the old margin.
pub(crate) fn old_upkeep(config: &cubarium_voxel_flora::FloraConfig, sp: cubarium_voxel_flora::Species) -> f64 {
    use cubarium_voxel_flora::derive::{P_BIOMASS_REF, photo_maintenance, photo_spec};
    let spec = photo_spec(sp).expect("a photosynthetic species");
    photo_maintenance(config.species(sp), spec, cubarium_voxel::weather::EcologyClocks::DEFAULT, P_BIOMASS_REF)
}

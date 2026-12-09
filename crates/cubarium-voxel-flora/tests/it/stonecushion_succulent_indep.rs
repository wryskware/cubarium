//! **STONECUSHION-SUCCULENT, independent test pass** (2026-12-05, Wrysk 2026-12-03:
//! "stonecushion is actually more of a succulent"). The stonecushion's mechanisms, each on
//! the stonecushion itself under numbers set here, never its tuned defaults:
//!
//! 1. Curing: dry below `cure_water` for `cure_after_s` it goes dormant, sheds `cure_shed`
//!    of its foliage, draws no water, pays `cure_upkeep` of its upkeep, and wakes at
//!    `cure_resume_water`; a shorter dry spell does not cure it.
//! 2. Its water draw is proportional to its `transpiration_m_per_s`.
//! 3. Its seed establishes at or above `establish_light_min` of open sky and not below.
//! 4. A save from before the change, holding the old defaults, loads at the new ones; a
//!    value set to neither stays.
//!
//! Every expectation is worked from the requirement and the numbers set here. The plant
//! layer is stepped per tick (`Flora::step`, one plant step of `DT`), at noon, with the
//! temperature and night factors of upkeep held at 1 (`upkeep_q10` 1, `plant_night_factor`
//! 1), so a dormant tick's upkeep is `maintenance · cure_upkeep · wood · DT` by hand.

use cubarium_voxel::weather::DayClock;
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, DT, Material, World};
use cubarium_voxel_flora::{Command, Flora, FloraConfig, PlantStage, Site, Species, SpeciesConfig};
use serde::{Deserialize, Serialize};

const CUSHION: Species = Species::Stonecushion;
const N: u32 = 5;
/// The stand's column, the plot's middle.
const X: u32 = 2;
const Z: u32 = 2;

// Curing numbers of this file: none of them the shipped default.
const CURE_WATER: f64 = 0.5;
const RESUME_WATER: f64 = 0.9;
const CURE_SHED: f64 = 0.25;
const CURE_UPKEEP: f64 = 0.3;
const MAINTENANCE: f64 = 0.01;
/// Dry ticks before it cures: `cure_after_s` is set to `CURE_TICKS - 0.5` ticks, so the
/// clock (adding `DT` per tick) crosses it on tick `CURE_TICKS` and not a float hair away.
const CURE_TICKS: u64 = 11;

/// A 0.25 m plot at noon, `N × N` columns of soil at `y = 1` holding `available` (0 at the
/// wilting point, 1 at field capacity). No rain, no evaporation, so the soil only changes
/// by what the plant draws and what a test adds.
fn plot(available: f64) -> World {
    let mut grid = VoxelConfig {
        width: N,
        height: 8,
        depth: N,
        voxel_m: 0.25,
        seed: 1205,
        rain_m_per_s: 0.0,
        evaporation_m_per_s: 0.0,
        initial_atmosphere_m3: 0.0,
        day: DayClock { start_hour: 12.0, plant_night_factor: 1.0, ..DayClock::default() },
        ..VoxelConfig::default()
    };
    grid.climate.cc_per_c = 0.0;
    let mut world = World::empty(grid);
    for x in 0..N {
        for z in 0..N {
            // Water before material, as the other plots here do.
            world.apply(WorldCommand::AddWater { x: x.into(), y: 1, z, volume_m3: volume_for(&world, available) });
            world.apply(WorldCommand::SetMaterial { x: x.into(), y: 1, z, material: Material::Soil });
        }
    }
    world
}

/// Pore water, cubic metres, that `available` of the band between the wilting point and
/// field capacity is in one soil voxel, the wilting point's own water included.
fn volume_for(world: &World, available: f64) -> f64 {
    let m = &world.config().materials;
    let wilt = m.wilting_point(Material::Soil);
    let pore = wilt + available * (m.field_capacity(Material::Soil) - wilt);
    pore * m.pore_capacity(Material::Soil) * world.config().voxel_volume()
}

/// Raise every soil voxel's available water by `delta` (on the 0..1 scale). `AddWater`
/// fills void space only, so each voxel is opened to air (its pore water stays as free
/// water), topped up, and laid back as soil, which keeps it as pore water; all between
/// two plant steps, so no plant sees the open cell.
fn wet_by(world: &mut World, delta: f64) {
    let per = volume_for(world, delta) - volume_for(world, 0.0);
    for x in 0..N {
        for z in 0..N {
            let x = i64::from(x);
            world.apply(WorldCommand::SetMaterial { x, y: 1, z, material: Material::Air });
            let took = world.apply(WorldCommand::AddWater { x, y: 1, z, volume_m3: per });
            assert!((took - per).abs() <= 1e-12, "fixture: the open cell took {took} of {per}");
            world.apply(WorldCommand::SetMaterial { x, y: 1, z, material: Material::Soil });
        }
    }
}

/// The stand's root water as its gates read it (the root box's mean available water).
fn root_water(flora: &Flora, world: &World, site: Site) -> f64 {
    flora.view().establishment_gates(&world.view(), site, CUSHION).mean_water.expect("fixture: soil under the cushion")
}

/// A stonecushion whose curing runs on this file's numbers. Its root box is its own soil
/// voxel; its moisture is its available water (`wilt_water` 0, `full_water` 1); it earns
/// and grows nothing and makes no seed, so its foliage and wood move only by curing and
/// its reserve only by upkeep.
fn cushion_config() -> FloraConfig {
    let mut fc = FloraConfig {
        groundcover_field: false,
        transpiration_vpd_ref: 0.5,
        transpiration_vpd_floor: 0.25,
        upkeep_q10: 1.0,
        ..FloraConfig::default()
    };
    let sc = fc.species_mut(CUSHION);
    sc.rooting_depth = 1;
    sc.rooting_radius = 0;
    sc.wilt_water = 0.0;
    sc.full_water = 1.0;
    sc.assimilation = 0.0;
    sc.foliage_rate = 0.0;
    sc.wood_rate = 0.0;
    sc.senescence = 0.0;
    sc.propagule_rate = 0.0;
    sc.maintenance = MAINTENANCE;
    sc.transpiration_m_per_s = 1e-5;
    sc.cure_water = CURE_WATER;
    sc.cure_after_s = (CURE_TICKS as f64 - 0.5) * DT;
    sc.cure_shed = CURE_SHED;
    sc.cure_upkeep = CURE_UPKEEP;
    sc.cure_resume_water = RESUME_WATER;
    sc.cure_max_s = 0.0;
    // The budget clock off: only `cure_water` starts the clock, which is the rule under test.
    sc.cure_cover = 0.0;
    fc
}

fn planted(config: FloraConfig, available: f64) -> (World, Flora, Site) {
    let world = plot(available);
    let mut flora = Flora::new(config);
    let wood = flora.view().config.species(CUSHION).wood_max;
    assert!(flora.apply(&world, Command::Seed { x: X.into(), z: Z, species: CUSHION, wood }), "fixture: the cushion");
    let site = flora.view().stands[0].site;
    (world, flora, site)
}

fn tick(flora: &mut Flora, world: &mut World) {
    world.step();
    flora.step(world);
}

fn cushion(flora: &Flora, site: Site) -> cubarium_voxel_flora::Stand {
    *flora.view().stand_at(site).expect("the cushion is alive")
}

fn drunk(flora: &Flora) -> f64 {
    flora.view().ledger.transpired_m3
}

/// Steps a cushion on soil at 0.3 (below `CURE_WATER`) until the tick it cures, checking
/// on the way that it stays green and drinks; returns its foliage just before curing.
fn dry_until_cured(flora: &mut Flora, world: &mut World, site: Site) -> f64 {
    let before = cushion(flora, site).foliage;
    assert!(before > 0.0, "fixture: a cushion in leaf");
    for k in 1..CURE_TICKS {
        let was = drunk(flora);
        tick(flora, world);
        let s = cushion(flora, site);
        assert!(!s.cured, "cured on dry tick {k}, before cure_after_s ({CURE_TICKS} ticks)");
        assert!(drunk(flora) > was, "a green cushion on soil at 0.3 drew no water on tick {k}");
        assert_eq!(s.foliage, before, "fixture: foliage moved on green tick {k}");
    }
    tick(flora, world);
    assert!(cushion(flora, site).cured, "not cured on dry tick {CURE_TICKS}, past cure_after_s");
    before
}

/// **Item 1: a dry cushion cures when its dry spell reaches `cure_after_s`, drops
/// `cure_shed` of its foliage, draws nothing while dormant and pays `cure_upkeep` of its
/// maintenance.** Hand-worked: foliage after = (1 − 0.25) · before; per dormant tick the
/// reserve falls by 0.01 · 0.3 · wood · DT and the transpired total does not move.
///
/// Catches: curing off or keyed to another species (never cures); a clock that cures
/// early or late; the shed share ignored or inverted (foliage ×1 or ×0.25); a cured
/// cushion still transpiring (leaf area kept); dormant upkeep at the full rate (×1/0.3) or
/// at `1 − cure_upkeep` (×0.7/0.3).
#[test]
fn a_dry_cushion_cures_on_time_sheds_its_share_stops_drinking_and_pays_its_dormant_upkeep() {
    let (mut world, mut flora, site) = planted(cushion_config(), 0.3);
    let water = root_water(&flora, &world, site);
    assert!(water < CURE_WATER && water > 0.0, "fixture: root water {water} is under cure_water and drinkable");

    let before = dry_until_cured(&mut flora, &mut world, site);
    let s = cushion(&flora, site);
    let want = (1.0 - CURE_SHED) * before;
    assert!((s.foliage - want).abs() <= 1e-12 * before, "foliage {} after curing, want (1 - cure_shed) x {before} = {want}", s.foliage);

    let wood = s.wood;
    let per_tick = MAINTENANCE * CURE_UPKEEP * wood * DT;
    let mut reserve = s.reserve;
    assert!(reserve > 40.0 * per_tick, "fixture: the reserve pays the dormant ticks below");
    let drunk_at_cure = drunk(&flora);
    for k in 1..=30 {
        tick(&mut flora, &mut world);
        let s = cushion(&flora, site);
        assert!(s.cured, "woke on dormant tick {k} with dry soil");
        assert_eq!(drunk(&flora), drunk_at_cure, "a cured cushion transpired on dormant tick {k}");
        assert_eq!(s.wood, wood, "dieback with a reserve to pay from, dormant tick {k}");
        // The only other sink is the reserve's own float arithmetic: 1e-9 of the step.
        let paid = reserve - s.reserve;
        assert!(
            (paid - per_tick).abs() <= 1e-9 * per_tick + 4.0 * f64::EPSILON * reserve,
            "dormant tick {k}: paid {paid:e} from the reserve, want maintenance x cure_upkeep x wood x DT = {per_tick:e}"
        );
        reserve = s.reserve;
    }
}

/// **Item 1, waking: a cured cushion stays dormant while its water is between `cure_water`
/// and `cure_resume_water`, and wakes, and drinks again, once it reaches
/// `cure_resume_water`.** Root water 0.3 → 0.7 (in the band) → 0.95 (above 0.9).
///
/// Catches: waking at `cure_water` instead of the resume level (wakes at 0.7); never
/// waking; a woken cushion whose leaves still draw nothing.
#[test]
fn a_cured_cushion_wakes_at_resume_water_and_not_at_cure_water() {
    let (mut world, mut flora, site) = planted(cushion_config(), 0.3);
    dry_until_cured(&mut flora, &mut world, site);
    let dormant = root_water(&flora, &world, site);

    wet_by(&mut world, 0.7 - dormant);
    let band = root_water(&flora, &world, site);
    assert!(band > CURE_WATER && band < RESUME_WATER, "fixture: root water {band} between cure and resume water");
    for k in 1..=10 {
        tick(&mut flora, &mut world);
        assert!(cushion(&flora, site).cured, "woke at root water {band}, under cure_resume_water {RESUME_WATER}, tick {k}");
    }

    let gap = 0.95 - root_water(&flora, &world, site);
    wet_by(&mut world, gap);
    let wet = root_water(&flora, &world, site);
    assert!(wet >= RESUME_WATER && wet < 1.0, "fixture: root water {wet} at or above resume water, under field capacity");
    tick(&mut flora, &mut world);
    assert!(!cushion(&flora, site).cured, "still cured at root water {wet} >= cure_resume_water {RESUME_WATER}");
    let was = drunk(&flora);
    tick(&mut flora, &mut world);
    assert!(drunk(&flora) > was, "a woken cushion in leaf drew no water");
}

/// **Item 1, the boundary: a dry spell shorter than `cure_after_s` does not cure.** Dry
/// for `CURE_TICKS − 1` ticks (just under `cure_after_s`), then wet above the resume
/// level and stepped twice `cure_after_s` more: it never cures and keeps all its leaves.
///
/// Catches: a cushion curing the moment it is dry (any timer ignored); a dry clock that
/// keeps running, or curing, once the water is back.
#[test]
fn a_dry_spell_shorter_than_cure_after_s_does_not_cure() {
    let (mut world, mut flora, site) = planted(cushion_config(), 0.3);
    let leaves = cushion(&flora, site).foliage;
    for k in 1..CURE_TICKS {
        tick(&mut flora, &mut world);
        assert!(!cushion(&flora, site).cured, "cured after {k} dry ticks, under cure_after_s");
    }
    let gap = 0.95 - root_water(&flora, &world, site);
    wet_by(&mut world, gap);
    assert!(root_water(&flora, &world, site) >= RESUME_WATER, "fixture: wet again");
    for k in 1..=2 * CURE_TICKS {
        tick(&mut flora, &mut world);
        let s = cushion(&flora, site);
        assert!(!s.cured, "cured {k} ticks after the water came back from a short dry spell");
        assert_eq!(s.foliage, leaves, "shed leaves without curing, tick {k}");
    }
}

/// **Item 2: per unit of foliage, at the same moisture and light, a cushion's draw is in
/// proportion to its `transpiration_m_per_s`.** Two identical plots, one cushion each at
/// root water 0.8, the rates `r` and `r / 4`: the first tick's draws stand at 4 : 1 (the
/// demand is the rate times the leaf area, the moisture, the air's cut and `DT`, every
/// other factor the same in both, and a tick's draw is a sliver of the voxel's water).
///
/// Catches: the cushion's own rate not read (a shared or another species' rate: equal
/// draws); a rate that does not scale the draw linearly.
#[test]
fn a_cushions_water_draw_is_in_proportion_to_its_transpiration_rate() {
    let rate = 1e-5;
    let mut draws = Vec::new();
    for r in [rate, rate / 4.0] {
        let mut c = cushion_config();
        c.species_mut(CUSHION).transpiration_m_per_s = r;
        c.species_mut(CUSHION).cure_after_s = 0.0;
        let (mut world, mut flora, site) = planted(c, 0.8);
        let was = drunk(&flora);
        tick(&mut flora, &mut world);
        let took = drunk(&flora) - was;
        let receipt = cushion(&flora, site).water_m3;
        assert!(took > 0.0, "a cushion at rate {r:e} drew no water");
        // The ledger and the stand's receipt are the same draw (the only plant).
        assert!((took - receipt).abs() <= 1e-12 * took, "ledger {took:e} against the receipt {receipt:e}");
        assert!(took < 0.01 * volume_for(&world, 0.8), "fixture: supply is not the limit");
        draws.push(took);
    }
    let ratio = draws[1] / draws[0];
    assert!((ratio - 0.25).abs() <= 1e-9, "draw at r/4 over draw at r: {ratio}, want 0.25 ({draws:?})");
}

/// A plot whose middle face is shaded by a rock column beside it: a sky share strictly
/// between 0 and 1. Root water 0.5 (wet, not waterlogged).
fn shaded_plot() -> World {
    let mut world = plot(0.5);
    for y in 2..=5 {
        world.apply(WorldCommand::SetMaterial { x: i64::from(X) + 1, y, z: Z, material: Material::Rock });
    }
    world
}

/// **Item 3: a stonecushion seed establishes where the open-sky share is at or above
/// `establish_light_min` and not where it is below.** One seed on the shaded face; the gate
/// set exactly at the face's sky share (passes: at or above), then one float step above
/// it (the sky is below the gate). Every other gate opened (water floor 0, saturation 1,
/// canopy margin 0), the bank checked each tick with no arming wait, at noon.
///
/// Catches: a strict `>` gate (no seedling at the boundary); the cushion's gate not read
/// or read off another species (a seedling under its own gate); a light gate that never
/// opens.
#[test]
fn a_cushion_seed_comes_up_at_establish_light_min_and_not_below_it() {
    const TICKS: u32 = 20;
    let sky = {
        let world = shaded_plot();
        let flora = Flora::new(cushion_config());
        let g = flora.view().establishment_gates(&world.view(), Site { x: X, y: 1, z: Z }, CUSHION);
        assert!(g.sky_visibility > 0.0 && g.sky_visibility < 1.0, "fixture: a part-shaded face, sky {}", g.sky_visibility);
        g.sky_visibility
    };
    let mut came_up = Vec::new();
    for gate in [sky, sky.next_up()] {
        let mut c = cushion_config().drop_seeds_checked_each_tick();
        let sc: &mut SpeciesConfig = c.species_mut(CUSHION);
        sc.establish_light_min = gate;
        sc.establish_water_min = 0.0;
        sc.establish_saturated_max = 1.0;
        sc.establish_soil_share_max = 1.0;
        sc.establish_light_margin = 0.0;
        let mut world = shaded_plot();
        let mut flora = Flora::new(c);
        let site = Site { x: X, y: 1, z: Z };
        let g = flora.view().establishment_gates(&world.view(), site, CUSHION);
        assert!(g.pore_ok && g.aeration_ok && g.depth_ok && g.ground_ok && g.soil_ok, "fixture: every gate but light open: {g:?}");
        flora.place_plant(&world, CUSHION, site, PlantStage::Seed).expect("fixture: a seed on the face");
        let mut at = None;
        for k in 1..=TICKS {
            tick(&mut flora, &mut world);
            if flora.view().stand_at(site).is_some_and(|s| s.species == CUSHION) {
                at = Some(k);
                break;
            }
        }
        came_up.push(at);
    }
    assert!(came_up[0].is_some(), "no seedling in {TICKS} ticks with establish_light_min equal to the sky {sky}");
    assert_eq!(came_up[1], None, "a seedling came up with establish_light_min {} above the sky {sky}", sky.next_up());
}

// ------------------------------------------------------------------ saves

/// The plant layer's saved envelope, field for field as `snapshot::encode` writes it
/// (`schema`, `config`, `explicit_retired`, `flora`). Here only to write the save a build
/// before the change wrote: one whose `explicit_retired` does not list the stonecushion's
/// knobs, because they were not retired yet.
#[derive(Serialize, Deserialize)]
struct Envelope {
    schema: u32,
    #[serde(with = "cubarium_voxel::statecodec::bytes")]
    config: Vec<u8>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    explicit_retired: Vec<String>,
    flora: Flora,
}

/// `flora` saved by a build from before the change: today's bytes with no knob marked as
/// deliberately set to a retired value.
fn old_save(flora: &Flora) -> Vec<u8> {
    let bytes = cubarium_voxel_flora::snapshot::encode(flora);
    let mut env: Envelope = cubarium_voxel::statecodec::decode(&bytes).expect("fixture: the envelope reads");
    env.explicit_retired.clear();
    cubarium_voxel::statecodec::encode(&env)
}

/// The stonecushion's defaults before the change, from the defaults record at its parent
/// (`git show cf14217b1^:crates/cubarium-voxel-sim/params/defaults.txt`): history, not a
/// tuned number of today's.
fn at_old_defaults(sc: &mut SpeciesConfig) {
    sc.light_half = 0.3;
    sc.reserve_cap = 0.5;
    sc.transpiration_m_per_s = 0.048 / 7200.0;
    sc.defence_per_bite = 0.003;
    sc.establish_light_min = 0.4;
    sc.cure_water = 0.0;
    sc.cure_after_s = 0.0;
    sc.cure_shed = 0.0;
    sc.cure_upkeep = 1.0;
    sc.cure_resume_water = 0.0;
    sc.cure_cover = 0.0;
}

/// The knobs the change moved, by name, read off a species config.
fn moved_knobs(sc: &SpeciesConfig) -> [(&'static str, f64); 11] {
    [
        ("light_half", sc.light_half),
        ("reserve_cap", sc.reserve_cap),
        ("transpiration_m_per_s", sc.transpiration_m_per_s),
        ("defence_per_bite", sc.defence_per_bite),
        ("establish_light_min", sc.establish_light_min),
        ("cure_water", sc.cure_water),
        ("cure_after_s", sc.cure_after_s),
        ("cure_shed", sc.cure_shed),
        ("cure_upkeep", sc.cure_upkeep),
        ("cure_resume_water", sc.cure_resume_water),
        ("cure_cover", sc.cure_cover),
    ]
}

/// **Item 4: a world saved before the change, its stonecushion at the old defaults, loads
/// at today's defaults, knob by knob.** Expected: each of the eleven moved knobs reads
/// `FloraConfig::default()`'s stonecushion value after the load (compared, never pinned).
///
/// Catches: a knob missing from the retired list (it loads at its old value); a retired
/// float that does not match the saved one bit for bit (the transpiration rate, 0.048 /
/// 7200, is the one most likely to); retirement that runs only on a live config and not
/// on a load.
#[test]
fn a_save_from_before_the_change_loads_the_cushion_at_its_new_defaults() {
    let today = FloraConfig::default();
    let new = moved_knobs(today.species(CUSHION));
    let mut config = FloraConfig::default();
    at_old_defaults(config.species_mut(CUSHION));
    let old = moved_knobs(config.species(CUSHION));
    for ((name, was), (_, now)) in old.iter().zip(&new) {
        assert_ne!(was, now, "fixture: {name}'s old default equals today's, so this test cannot see it move");
    }
    let back = cubarium_voxel_flora::snapshot::decode(&old_save(&Flora::new(config))).expect("the old save loads");
    let got = moved_knobs(back.config().species(CUSHION));
    let wrong: Vec<String> = got
        .iter()
        .zip(&new)
        .zip(&old)
        .filter(|(((_, g), (_, n)), _)| g != n)
        .map(|(((name, g), (_, n)), (_, o))| format!("{name}: loaded {g}, today's default {n}, old {o}"))
        .collect();
    assert!(wrong.is_empty(), "knobs that did not take today's default:\n{}", wrong.join("\n"));
}

/// **Item 4, the boundary: a value the player set to neither the old default nor the new
/// one survives the load**, on the stonecushion and on another species whose knob holds a
/// stonecushion's old default (springturf `light_half` 0.3, not its own default). The
/// untouched old-default knobs in the same save still move.
///
/// Catches: a load that resets every stonecushion knob to today's default (a custom value
/// lost); retirement that is not keyed to the stonecushion (springturf's 0.3 moves).
#[test]
fn a_custom_cushion_value_and_another_species_value_survive_the_load() {
    let today = FloraConfig::default();
    let mut config = FloraConfig::default();
    at_old_defaults(config.species_mut(CUSHION));
    let custom = [("light_half", 0.77), ("transpiration_m_per_s", 3e-6), ("cure_after_s", 120.0)];
    {
        let sc = config.species_mut(CUSHION);
        sc.light_half = custom[0].1;
        sc.transpiration_m_per_s = custom[1].1;
        sc.cure_after_s = custom[2].1;
    }
    let turf_light = 0.3;
    assert_ne!(today.species(Species::Springturf).light_half, turf_light, "fixture: springturf's own default is not 0.3");
    config.species_mut(Species::Springturf).light_half = turf_light;

    let back = cubarium_voxel_flora::snapshot::decode(&old_save(&Flora::new(config))).expect("the save loads");
    let sc = back.config().species(CUSHION);
    for ((name, set), got) in custom.iter().zip([sc.light_half, sc.transpiration_m_per_s, sc.cure_after_s]) {
        assert_eq!(got, *set, "stonecushion {name}: set to {set}, loaded {got}");
    }
    assert_eq!(back.config().species(Species::Springturf).light_half, turf_light, "springturf's light_half 0.3 moved on load");
    // The rest of the same save still moves: the custom values did not stop the load.
    assert_eq!(sc.reserve_cap, today.species(CUSHION).reserve_cap, "reserve_cap at its old default did not move");
    assert_eq!(sc.cure_upkeep, today.species(CUSHION).cure_upkeep, "cure_upkeep at its old default did not move");
}

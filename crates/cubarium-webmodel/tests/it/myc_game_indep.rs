//! MYC-WEBMODEL-TESTS (independent): the web model's zone mycelium pool against the game's
//! own mycelium (`cubarium-voxel-flora`, `mycelium.rs`), and the census that carries one
//! into the other.
//!
//! **The world.** A 5 × 5 torus of dry soil under a rock roof: every soil face reads sky 0,
//! so darkness 1, and the cave damp gives every face the same wetness `w = 0.8`. Five
//! networks are founded with a disc of one voxel's radius, the plus-shaped five-face
//! pentomino, centred on `(0,0) (2,1) (4,2) (1,3) (3,4)`: those five crosses tile the 5 × 5
//! torus exactly, so every face holds a network's mycelium at its capacity and every
//! network has five faces. No litter: the seep pays everything.
//!
//! **What the zone aggregation loses, and why this world loses none of it.** The web model
//! keeps one pool per zone in place of the game's faces and networks, so it loses
//! (a) the spread: the game's mycelium moves face to face and grows on each face toward that
//! face's capacity, the pool grows logistically toward the whole zone's; (b) per-face
//! wetness: each network flushes on its own faces' mean, the pool on the zone's;
//! (c) unequal networks under the `troop_min_kg` / `troop_max_kg` clamps, since the pool's
//! cap is `nets · store_cap(mass / nets)`; (d) timing, if the two stepped at different
//! lengths. Here every face sits at its capacity and its neighbours are its own network's at
//! the same level or another network's (so the game neither grows nor spreads), darkness and
//! wetness are uniform, the networks are equal (and their store cap is clamped at
//! `troop_max_kg`, so a pool that clamped the whole zone's mass instead would flush at a
//! fifth of the size), and both models step the same `dt`. Every rule is then linear in the
//! mycelium, so the two must agree to float rounding: sums over 25 faces and 45 steps carry
//! relative errors near 1e-15, and the tolerance is 1e-9 of the quantity, well under one
//! step's fruiting (3e-3 of the caps) or one network's troop (a fifth of them).
//!
//! Every knob the tests read is set here; expectations are worked by hand from them.

use std::path::PathBuf;

use cubarium_voxel::{Material, World, fixture, weather::DayMode};
use cubarium_voxel_flora::{Flora, FloraConfig, MyceliumConfig, Provision, Site, Species};
use cubarium_webmodel::flora::census::{self, Census, Face};
use cubarium_webmodel::flora::climate::DayModel;
use cubarium_webmodel::flora::kernel::{Kernel, RunnerBox};
use cubarium_webmodel::flora::model::{Model, NS, Params, Weather};
use cubarium_webmodel::flora::zones;

const SIDE: u32 = 5;
const V: f64 = 0.125;
const AREA: f64 = V * V;
/// Ticks per plant step: `40 · DT` = 2 s, the game's plant step at 1x.
const TICKS: u32 = 40;
const DT_S: f64 = TICKS as f64 * cubarium_voxel::DT;
/// The networks' centres: five plus-pentominoes tile the 5 × 5 torus.
const CENTRES: [(u32, u32); 5] = [(0, 0), (2, 1), (4, 2), (1, 3), (3, 4)];
const NETS: f64 = 5.0;

// The knobs (per second; kg).
const DARK_CAP: f64 = 0.32;
/// A face's capacity: `dark_capacity_per_m2 · area · darkness` = 0.32 / 64.
const K_FACE: f64 = DARK_CAP * AREA;
const WET: f64 = 0.8;
const UPKEEP: f64 = 2.0e-4;
const GROWTH: f64 = 0.004;
const FRUIT: f64 = 0.0045;
const SEEP: f64 = 0.01;
const SHARE: f64 = 0.75;
const TROOP_MIN: f64 = 0.001;
/// Under one network's `SHARE · mass` (0.01875), so each network's store cap is this.
const TROOP_MAX: f64 = 0.012;
const FLUSH_WET_S: f64 = 20.0;
const RISE_S: f64 = 8.0;
const LIFE_S: f64 = 600.0;
const N_T: f64 = 0.125;
const E_T: f64 = 4.0;

fn myc_config() -> MyceliumConfig {
    MyceliumConfig {
        // No capacity from litter or wood: a store's spill at the flush falls as litter on
        // its network's home face, and with `k_litter > 0` that one face's capacity would
        // rise and it would grow there while the pool grows over the whole zone (the logistic
        // of a sum is not the sum of the logistics). That is aggregation loss (b), not what
        // this test measures; with the first run's `k_litter = 0.1` it was 7e-10 kg, 6e-9 of
        // the mycelium, from step 35.
        k_litter: 0.0,
        k_wood: 0.0,
        dark_capacity_per_m2: DARK_CAP,
        growth_per_s: GROWTH,
        upkeep_per_s: UPKEEP,
        fruit_per_s: FRUIT,
        uptake_per_s: 0.012,
        food_yield: 0.4,
        seep_per_s: SEEP,
        spread_per_s: 8.0e-4,
        dry_below: 0.3,
        dry_death_per_s: 3.2e-4,
        sun_death_per_s: 0.003,
        over_death_per_s: 0.002,
        gone_per_m2: 5.0e-4,
        graze_fraction: 0.5,
        store_cap_share: SHARE,
        flush_wet: 0.6,
        flush_wet_s: FLUSH_WET_S,
        troop_min_kg: TROOP_MIN,
        troop_max_kg: TROOP_MAX,
        troop_rise_s: RISE_S,
        troop_life_s: LIFE_S,
        troop_fade_s: 60.0,
        cap_dry_factor: 6.0,
        // The web model has no spores (decided); in this world every face is owned, so the
        // game's would land on owned ground and do nothing anyway.
        spore_tries: 0,
        spore_reach_m: 1.0,
        inoculum_kg: 1.5e-5,
        found_wet_min: 0.3,
        found_spacing_m: 0.0,
        // One voxel: the plus-shaped disc of five faces.
        found_radius_m: V,
        troop_radius_m: [0.125, 0.6],
        cap_mass_kg: vec![0.0004, 0.003, 0.009, 0.067],
        size_counts: vec![1, 2, 4, 4],
    }
}

fn flora_config() -> FloraConfig {
    let mut c = FloraConfig::for_voxel_size(V);
    c.step_every = TICKS;
    c.step_every_2x = TICKS;
    c.step_every_3x = TICKS;
    c.plant_slices = 1;
    c.provision = Provision::Lazy;
    c.initial_mineral = 0.0;
    c.decomposition = 0.0;
    c.wood_decomposition = 0.0;
    c.carrion_decomposition = 0.0;
    c.litter_energy_cap = 16.0;
    c.groundcover_field = false;
    c.film_seed_per_m2 = 0.0;
    let g = c.species_mut(Species::Glowcap);
    g.n_tissue = N_T;
    g.energy_density = E_T;
    g.dark_sky_full = 0.1;
    g.dark_sky_max = 0.45;
    // Dry soil (available water 0): the cave damp alone, `dark_damp · darkness` = 0.8, read
    // through the ramp `wilt 0, full 1`, is the wetness.
    g.dark_damp = WET;
    g.wilt_water = 0.0;
    g.full_water = 1.0;
    c.mycelium = myc_config();
    c
}

/// Bedrock, two rows of dry soil, an air gap and a rock roof, on a torus.
fn world() -> World {
    let mut c = fixture::torus(SIDE, 6, SIDE);
    c.voxel_m = V;
    c.seed = 31;
    c.day.mode = DayMode::Off;
    c.year.distance_light_effect = 0.0;
    c.soil_hold_deg = 0.0;
    fixture::shaped(c, |_, y, _| match y {
        1 | 2 => Material::Soil,
        4 => Material::Rock,
        _ => Material::Air,
    })
}

fn soil_face(x: u32, z: u32) -> Site {
    Site { x, y: 2, z }
}

fn soil_faces() -> impl Iterator<Item = Site> {
    (0..SIDE).flat_map(|z| (0..SIDE).map(move |x| soil_face(x, z)))
}

/// The founded world: five equal networks covering every soil face at capacity.
fn founded() -> (World, Flora) {
    let w = world();
    let mut f = Flora::in_world(&w, flora_config());
    let gsc = f.config().species(Species::Glowcap).clone();
    for s in soil_faces() {
        let sky = w.view().sky_visibility(i64::from(s.x), s.y, s.z);
        let dark = gsc.darkness(sky);
        assert_eq!(dark, 1.0, "fixture: {s:?} under the roof reads sky {sky}");
        let wet = cubarium_voxel_flora::face_wetness(&w.view(), &gsc, s, dark);
        assert!((wet - WET).abs() < 1e-12, "fixture: {s:?} wetness {wet}");
    }
    for (x, z) in CENTRES {
        assert!(f.found_network(&w, soil_face(x, z)).is_some(), "fixture: a network founds at ({x}, {z})");
    }
    for s in soil_faces() {
        let g = f.view().ground_at(s).expect("fixture: every soil face holds mycelium");
        assert!(g.net != 0 && (g.myc - K_FACE).abs() < 1e-15, "fixture: {s:?} at capacity: {} of {K_FACE} (net {})", g.myc, g.net);
    }
    let ids: Vec<u32> = f.view().network_ids().collect();
    assert_eq!(ids.len(), 5, "fixture: five networks");
    for s in soil_faces() {
        let mine = f.view().ground_at(s).unwrap().net;
        assert_eq!(soil_faces().filter(|t| f.view().ground_at(*t).unwrap().net == mine).count(), 5, "fixture: five faces a network");
    }
    (w, f)
}

/// One plant step of the game: `TICKS` world ticks, the plant step on the plant clock.
fn game_step(f: &mut Flora, w: &mut World) {
    for _ in 0..TICKS {
        w.advance_tick();
        f.step_clocked(w, 1);
    }
}

/// The game's glowcap read off the layer itself (not through the census): mycelium, store,
/// caps, networks, and networks with a troop standing.
#[derive(Debug, Clone, Copy)]
struct GameTotals {
    myc: f64,
    store: f64,
    caps: f64,
    nets: usize,
    in_fruit: usize,
}

fn game_totals(f: &Flora) -> GameTotals {
    let v = f.view();
    let mut myc = 0.0;
    for z in 0..SIDE {
        for x in 0..SIDE {
            for y in [2, 4] {
                if let Some(g) = v.ground_at(Site { x, y, z }) {
                    myc += g.myc;
                }
            }
        }
    }
    let ids: Vec<u32> = v.network_ids().collect();
    let store = ids.iter().filter_map(|&i| v.network(i)).map(|n| n.store.organic).sum();
    let caps = v.troops().map(|(_, t)| t.caps.organic).sum();
    let in_fruit = v.troops().count();
    GameTotals { myc, store, caps, nets: ids.len(), in_fruit }
}

/// The census of the game world now.
fn census_of(w: &World, f: &Flora) -> Vec<Face> {
    census::census(w, f, Some(f.config()))
}

/// The web model on `faces`: its zones from that one census, the weather frozen at it, one
/// plant step of `DT_S`.
fn model_of(fc: &FloraConfig, faces: &[Face]) -> Model {
    let z = zones::build(fc, &[faces.to_vec()]);
    let nz = z.zones.len();
    let eye: Vec<Vec<f64>> = (0..nz).map(|i| (0..nz).map(|j| if i == j { 1.0 } else { 0.0 }).collect()).collect();
    let k = (0..NS).map(|_| Kernel { land: eye.clone(), lost: vec![0.0; nz] }).collect();
    let rb = (0..NS).map(|_| RunnerBox { faces: 8.0, same_zone: 1.0 }).collect();
    let p = cubarium_voxel_sim::params::Params::defaults();
    let mp = Params { dt: DT_S, weather: Weather::Frozen, ..Params::default() };
    Model::new(fc.clone(), DayModel::of(&p.world, fc.upkeep_q10), z, k, rb, faces, 0.0, mp)
}

/// The one zone holding the glowcap.
fn fungus_zone(m: &Model) -> usize {
    let held: Vec<usize> = (0..m.z.len()).filter(|&i| m.z[i].fungus.organic() > 0.0).collect();
    assert_eq!(held.len(), 1, "fixture: one zone holds the glowcap, got {held:?}");
    held[0]
}

#[track_caller]
fn near(label: &str, got: f64, want: f64, scale: f64) {
    let tol = 1e-9 * scale;
    assert!((got - want).abs() <= tol, "{label}: got {got:.15e}, want {want:.15e} (tolerance {tol:.1e})");
}

/// **The zone pool keeps step with the game through a wet spell to a flush.**
///
/// Worked by hand from the knobs: each network holds `5 · K_FACE` = 0.025 kg, so its store
/// cap is `min(max(0.001, 0.75 · 0.025), 0.012)` = 0.012 and it starts half full (rule 9).
/// The seep pays the upkeep and the fruiting (`0.01 · 1 · 0.8` > `2e-4 + 0.0045 · 0.8`), so
/// each step a network's store gains `0.0045 · 0.8 · 0.025 · 2` = 1.8e-4: it passes its cap
/// on step 34 (0.006 / 1.8e-4 = 33.3), long after the spell passed `flush_wet_s` (step 10),
/// so the five troops come up on step 34 with the store at its cap, and rise over 4 steps to
/// 5 × 0.012 = 0.06 kg of caps after step 37. Every face is at its capacity with the seep
/// paying, so the mycelium holds at 25 × 0.005 = 0.125 kg. The web model, started from the
/// census of the founded world and stepped the same `dt`, must show the same troops (five,
/// one per network in fruit), the same caps and store every step, and the same mycelium.
#[test]
fn the_zone_pool_keeps_step_with_the_game_through_a_wet_spell_to_a_flush() {
    let (mut w, mut f) = founded();
    let fc = f.config().clone();
    let mut m = model_of(&fc, &census_of(&w, &f));
    let zi = fungus_zone(&m);
    assert_eq!(m.zones.zones[zi].area, 25.0, "fixture: the soil faces are one zone");
    let mu = m.zones.zones[zi].frozen()[Species::Glowcap.index()].mu_held;
    assert!((mu - WET).abs() < 1e-12, "fixture: the zone's glowcap wetness is the faces' ({mu})");
    let cap_net = TROOP_MAX;
    let (mut game_flush, mut web_flush) = (None, None);
    for step in 1..=45u32 {
        game_step(&mut f, &mut w);
        m.step();
        let g = game_totals(&f);
        let p = &m.z[zi].fungus;
        let fc4 = m.fungus_census()[zi];
        if g.in_fruit > 0 && game_flush.is_none() {
            game_flush = Some(step);
        }
        if p.troop.is_some() && web_flush.is_none() {
            web_flush = Some(step);
        }
        // Troops: one per network in fruit.
        assert_eq!(g.nets, 5, "step {step}: the game's networks");
        assert_eq!(fc4[2], g.in_fruit as f64, "step {step}: troops, web {} vs the game's networks in fruit {}", fc4[2], g.in_fruit);
        assert_eq!(fc4[1], NETS, "step {step}: the pool stands for the five networks");
        near(&format!("step {step}: caps"), p.caps.organic, g.caps, NETS * cap_net);
        near(&format!("step {step}: store"), p.store.organic, g.store, NETS * cap_net);
        near(&format!("step {step}: mycelium"), p.myc.organic, g.myc, 25.0 * K_FACE);
    }
    // Against the hand-worked numbers.
    assert_eq!((game_flush, web_flush), (Some(34), Some(34)), "the flush step");
    let g = game_totals(&f);
    assert_eq!(g.in_fruit, 5);
    near("the game's caps after the rise", g.caps, NETS * cap_net, NETS * cap_net);
    near("the web's caps after the rise", m.z[zi].fungus.caps.organic, NETS * cap_net, NETS * cap_net);
    near("the game's mycelium", g.myc, 25.0 * K_FACE, 25.0 * K_FACE);
    near("the web's mycelium", m.z[zi].fungus.myc.organic, 25.0 * K_FACE, 25.0 * K_FACE);
}

fn scratch(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("wm-myc-indep-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

/// The game world part-way through its troops' rise (step 35 of the test above: two of the
/// four rise steps taken), so the stores, the caps and the troops are all non-zero.
fn mid_rise() -> (World, Flora) {
    let (mut w, mut f) = founded();
    for _ in 0..35 {
        game_step(&mut f, &mut w);
    }
    let g = game_totals(&f);
    assert!(g.in_fruit == 5 && g.caps > 0.0 && g.store > 0.0 && g.caps < NETS * TROOP_MAX, "fixture: mid-rise, {g:?}");
    (w, f)
}

/// **A census file (format 2) written from a game state reads back with each zone's
/// networks, mycelium, caps and store as the game held them**, and the web model starts from
/// them: the pool holds the game's mycelium, store and caps at the glowcap's tissue mineral
/// per unit, stands for the game's five networks, and its troops stand.
#[test]
fn a_format_2_census_of_a_game_state_carries_its_networks_mycelium_caps_and_store() {
    let (w, f) = mid_rise();
    let g = game_totals(&f);
    let fc = f.config().clone();
    let c = Census { width: SIDE, depth: SIDE, minute: 70.0 / 60.0, faces: census_of(&w, &f) };
    let dir = scratch("v2");
    census::write_census(&dir, &c, &toml::to_string(&fc).unwrap(), "myc indep").unwrap();
    let text = std::fs::read_to_string(dir.join("faces.tsv")).unwrap();
    assert_eq!(text.lines().next(), Some(census::CENSUS_MAGIC), "written as the current format");
    let back = census::read_census(&dir).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    // The file's columns, summed: what the game held.
    let sum = |k: fn(&Face) -> f64| back.faces.iter().map(k).sum::<f64>();
    near("file myc", sum(|x| x.myc), g.myc, g.myc);
    near("file caps", sum(|x| x.caps), g.caps, g.caps);
    near("file store", sum(|x| x.store), g.store, g.store);
    assert_eq!(back.faces.iter().map(|x| x.troops).sum::<u32>(), 5, "five troops in the file");
    let mut nets: Vec<u32> = back.faces.iter().filter(|x| x.myc > 0.0).map(|x| x.net).collect();
    nets.sort_unstable();
    nets.dedup();
    let mut want: Vec<u32> = f.view().network_ids().collect();
    want.sort_unstable();
    assert_eq!(nets, want, "the file's networks are the game's");
    // The model's start: the zone's pool is the game's.
    let m = model_of(&fc, &back.faces);
    let zi = fungus_zone(&m);
    let p = &m.z[zi].fungus;
    near("pool myc", p.myc.organic, g.myc, g.myc);
    near("pool caps", p.caps.organic, g.caps, g.caps);
    near("pool store", p.store.organic, g.store, g.store);
    assert_eq!(p.nets, NETS, "the pool stands for the census's networks");
    assert!(p.troop.is_some(), "the census's troops stand");
    for (label, t) in [("myc", p.myc), ("caps", p.caps), ("store", p.store)] {
        near(&format!("{label} mineral"), t.mineral, N_T * t.organic, t.organic);
        near(&format!("{label} energy"), t.energy, E_T * t.organic, t.organic);
    }
    assert_eq!(m.fungus_census()[zi][2], NETS, "five troops standing");
}

/// The census row of format 1 (`git show 8735c5c92^:crates/cubarium-webmodel/src/flora/census.rs`,
/// `face_row`): after the plant's name and nine-field record (columns 0 to 25), a glowcap
/// stand's flag and nine-field record where format 2 has its five glowcap columns; and at the
/// end, after the plant's nectar, fruit and their ages, the glowcap stand's four.
fn as_format_1(row: &str, stand: bool) -> String {
    let v2: Vec<&str> = row.split('\t').collect();
    let mut v1: Vec<String> = v2[..26].iter().map(|s| s.to_string()).collect();
    if stand {
        v1.push("1".into());
        v1.extend(["0.004", "0.002", "0.001", "0.3", "0.8", "0", "0", "0.002", "0.0003"].map(String::from));
    } else {
        v1.push("0".into());
        v1.extend(["0"; 9].map(String::from));
    }
    v1.extend(v2[31..].iter().map(|s| s.to_string()));
    v1.extend(if stand { ["0.0001", "0.0002", "5", "7"] } else { ["0", "0", "0", "0"] }.map(String::from));
    v1.join("\t")
}

/// **A format 1 census file reads with no mycelium**: the same game state written in the old
/// layout (a glowcap stand on some faces) starts a web model with no glowcap in any zone,
/// and with every other pool (litter, site mineral) as the format 2 file's.
#[test]
fn a_format_1_census_starts_the_web_model_with_no_mycelium() {
    let (w, f) = mid_rise();
    let fc = f.config().clone();
    let faces = census_of(&w, &f);
    let dir = scratch("v1");
    std::fs::create_dir_all(&dir).unwrap();
    let mut text = format!("{}\n{}\n", census::CENSUS_MAGIC_V1, census::face_header());
    for (i, face) in faces.iter().enumerate() {
        text.push_str(&as_format_1(&census::face_row(face), i % 3 == 0));
        text.push('\n');
    }
    std::fs::write(dir.join("faces.tsv"), text).unwrap();
    std::fs::write(dir.join("meta"), format!("width={SIDE}\ndepth={SIDE}\nminute=1\n")).unwrap();
    let back = census::read_census(&dir).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(back.faces.len(), faces.len());
    assert!(back.faces.iter().all(|x| x.myc == 0.0 && x.net == 0 && x.troops == 0 && x.caps == 0.0 && x.store == 0.0), "format 1 carries no mycelium");
    let m1 = model_of(&fc, &back.faces);
    let m2 = model_of(&fc, &faces);
    for (zi, zs) in m1.z.iter().enumerate() {
        let p = &zs.fungus;
        assert!(p.organic() == 0.0 && p.mineral() == 0.0 && p.nets == 0.0 && p.troop.is_none(), "zone {zi}: no glowcap from format 1, {p:?}");
        assert_eq!(m1.fungus_census()[zi], [0.0; 4]);
        assert_eq!(zs.litter, m2.z[zi].litter, "zone {zi}: litter as format 2's");
        assert_eq!(zs.pool, m2.z[zi].pool, "zone {zi}: site mineral as format 2's");
    }
    assert!(m2.z.iter().any(|zs| zs.fungus.myc.organic > 0.0), "fixture: the format 2 census holds mycelium");
}

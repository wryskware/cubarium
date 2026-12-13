//! **SPORE-PLAN, independent pass: the spore shortcut reads what the full gates read.**
//!
//! [`spore_gate`] skips a face's sky ray when the face would fail at any sky, on the claim
//! that darkness only opens gates. The oracle is the full reading, [`ground_gates`], on the
//! same world, ground and species: the verdict must match, and a passing face's darkness
//! must match to the bit (a failing face's darkness is unspecified and not read here).
//! [`spore_reread`] must give the landing [`landing`] gives.
//!
//! The species settings through which darkness reaches the gates (the dark habitat, the
//! cave damp on the water gate, the legacy seep on the substrate gate, the dark bias, both
//! trophic kinds) are drawn from a fixed-seed keyed stream and crossed with every support
//! face of a small hand-built world: open floor, a long rock roof (dark floor, part-lit
//! mouths, the roof's own bare rock top), dry, moist and waterlogged soil, standing water
//! in the open and in the cave, and dead wood and litter on some faces. The hand-worked
//! cases pin the boundaries: the seep and the damp exactly at a part-lit face's darkness
//! and one ulp past it, and the substrate exactly met and one ulp short.

use super::*;
use crate::Trophic;
use cubarium_voxel::{Command as WorldCommand, Material, Topology, fixture};

const WIDTH: u32 = 20;
const DEPTH: u32 = 6;
/// The rock roof covers columns `x < ROOF_END` at row `ROOF_Y`; the floor's faces are `y = 2`.
const ROOF_END: u32 = 9;
const ROOF_Y: u32 = 5;
const FLOOR_Y: u32 = 2;

/// One soil voxel holding `pore` of its pore space: cleared to air, water added, turned back
/// to soil (the water in first, so nothing is displaced).
fn soak(w: &mut World, x: u32, y: u32, z: u32, pore: f64) {
    let (x, cap) = (i64::from(x), w.config().materials.pore_capacity(Material::Soil) * w.config().voxel_volume());
    w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Air });
    if pore > 0.0 {
        w.apply(WorldCommand::AddWater { x, y, z, volume_m3: pore * cap });
    }
    w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
}

/// The sweep's world, torus `20 × 10 × 6` at 0.25 m: soil at rows 1..=2 everywhere, a rock
/// roof at row 5 over `x < 9` (a tunnel through `z`, open at both `x` ends), so the floor
/// under it runs from part-lit at the mouths to dark inside. Soil water by column band:
/// dry at the wilting point (`x % 4 == 0`), field capacity (`x % 4 == 1`), saturated
/// (`x % 4 == 2`), as built (`x % 4 == 3`). Two cells of standing water on `x = 15, 16`,
/// `z < 3` in the open, and one on `x = 3`, `z = 4` under the roof.
fn cave_world() -> World {
    let mut c = fixture::config(WIDTH, 10, DEPTH, Topology::Torus);
    c.seed = 41;
    let mut w = fixture::shaped(c, |x, y, _| match y {
        1 | 2 => Material::Soil,
        ROOF_Y if x < ROOF_END => Material::Rock,
        _ => Material::Air,
    });
    let m = w.config().materials.clone();
    let (wp, fc) = (m.wilting_point(Material::Soil), m.field_capacity(Material::Soil));
    for x in 0..WIDTH {
        let pore = match x % 4 {
            0 => Some(wp),
            1 => Some(fc),
            2 => Some(1.0),
            _ => None,
        };
        if let Some(pore) = pore {
            for z in 0..DEPTH {
                for y in 1..=FLOOR_Y {
                    soak(&mut w, x, y, z, pore);
                }
            }
        }
    }
    for x in [15i64, 16] {
        for z in 0..3 {
            fixture::pour(&mut w, x, z, 2.0);
        }
    }
    fixture::pour(&mut w, 3, 4, 1.0);
    w
}

/// Litter on the floor faces where `(x + z) % 3 == 0`, dead wood where `x % 5 == 2`, and
/// litter on the roof's top at `x = 4`: some boxes hold both, some one, many none.
fn cave_ground() -> Vec<Ground> {
    let mut ground = Vec::new();
    for x in 0..WIDTH {
        for z in 0..DEPTH {
            let mut g = Ground::new(Site { x, y: FLOOR_Y, z }, 0.0);
            if (x + z) % 3 == 0 {
                g.litter = 0.25;
            }
            if x % 5 == 2 {
                g.dead_wood = 0.5;
            }
            if g.litter > 0.0 || g.dead_wood > 0.0 {
                ground.push(g);
            }
        }
    }
    for z in 0..DEPTH {
        let mut g = Ground::new(Site { x: 4, y: ROOF_Y, z }, 0.0);
        g.litter = 0.4;
        ground.push(g);
    }
    ground.sort_by_key(|g| g.site);
    ground
}

fn faces(view: &VoxelView<'_>) -> Vec<Site> {
    let mut out = Vec::new();
    for x in 0..WIDTH {
        for z in 0..DEPTH {
            for y in view.supports_in_column(i64::from(x), z) {
                out.push(Site { x, y, z });
            }
        }
    }
    out
}

/// A spore species with every value the gates, the tries and the pick read set here, so
/// nothing rides on a tuned default. Each case below changes only what it names.
fn base(w: &World) -> SpeciesConfig {
    let c = FloraConfig::for_voxel_size(w.config().voxel_m);
    let mut s = c.species(Species::Glowcap).clone();
    s.trophic = Trophic::Saprotroph;
    s.dispersal = Dispersal::Spores;
    s.hop = 3;
    s.spore_tries = 4;
    s.rooting_depth = 2;
    s.rooting_radius = 1;
    s.substrate_reach_up_down = 0;
    s.substrate_required = true;
    s.establish_substrate_min = 0.0;
    s.establish_water_min = 0.0;
    s.establish_saturated_max = 1.0;
    s.saturated_pore = 0.99;
    s.establish_light_min = 0.0;
    s.establish_light_margin = 0.0;
    s.drown_depth_m = 1.0;
    s.water_depth_min_m = 0.0;
    s.establish_soil_share_max = 1.0;
    s.dark_sky_max = 0.0;
    s.dark_sky_full = 0.0;
    s.dark_damp = 0.0;
    s.dark_establish_min = 0.0;
    s.dark_spore_bias = 0.0;
    s
}

/// One drawn species setting: the dark-habitat ramp (none, ordinary, a step, an inverted
/// pair, a ramp past open sky), the damp, the seep, the substrate and water thresholds and
/// the other gates' knobs, each from a short list that holds its off value and its edges.
fn drawn(w: &World, rng: &mut Rng) -> SpeciesConfig {
    fn pick<T: Copy>(rng: &mut Rng, xs: &[T]) -> T {
        xs[rng.below(xs.len())]
    }
    let mut s = base(w);
    s.trophic = pick(rng, &[Trophic::Saprotroph, Trophic::Saprotroph, Trophic::Saprotroph, Trophic::Photo]);
    s.dark_sky_max = pick(rng, &[0.0, 0.0, 0.3, 0.6, 0.9, 1.0, 1.5]);
    s.dark_sky_full = pick(rng, &[0.0, 0.0, 0.1, -0.2, s.dark_sky_max, s.dark_sky_max + 0.2]);
    s.dark_damp = pick(rng, &[0.0, 0.0, 0.3, 1.0, 3.0]);
    s.establish_water_min = pick(rng, &[0.0, 0.0, 0.2, 0.5, 1.0, 2.0]);
    s.substrate_required = pick(rng, &[true, false, false]);
    s.dark_establish_min = pick(rng, &[0.0, 0.2, 0.5, 0.9, 1.0, 1.01]);
    s.establish_substrate_min = pick(rng, &[0.0, 0.1, 0.25, 0.5, 0.75, 1.0, 5.0]);
    s.dark_spore_bias = pick(rng, &[0.0, 0.0, 1.0, 4.0]);
    s.rooting_radius = pick(rng, &[0, 1, 2]);
    s.rooting_depth = pick(rng, &[1, 2, 3]);
    s.substrate_reach_up_down = pick(rng, &[0, 1, 3]);
    s.establish_saturated_max = pick(rng, &[1.0, 1.0, 0.5, 0.0]);
    s.drown_depth_m = pick(rng, &[1.0, 1.0, 0.3, 0.0]);
    s.water_depth_min_m = pick(rng, &[0.0, 0.0, 0.0, 0.1]);
    s.establish_soil_share_max = pick(rng, &[1.0, 1.0, 0.5]);
    s.hop = pick(rng, &[2, 4]);
    s.spore_tries = pick(rng, &[1, 4, 8]);
    s
}

const SETTINGS: u64 = 160;
const SWEEP_SEED: u64 = 0x5907_E0A7;

fn settings(w: &World) -> Vec<SpeciesConfig> {
    let mut rng = Rng::keyed(0x5B0E, SWEEP_SEED, 0, 0);
    (0..SETTINGS).map(|_| drawn(w, &mut rng)).collect()
}

fn describe(s: &SpeciesConfig) -> String {
    format!(
        "trophic {:?}, dark_sky_max {}, dark_sky_full {}, dark_damp {}, establish_water_min {}, substrate_required {}, \
         dark_establish_min {}, establish_substrate_min {}, dark_spore_bias {}, rooting r{} d{}, reach {}, \
         saturated_max {}, drown {}, water_depth_min {}, soil_share_max {}, hop {}, tries {}",
        s.trophic, s.dark_sky_max, s.dark_sky_full, s.dark_damp, s.establish_water_min, s.substrate_required,
        s.dark_establish_min, s.establish_substrate_min, s.dark_spore_bias, s.rooting_radius, s.rooting_depth,
        s.substrate_reach_up_down, s.establish_saturated_max, s.drown_depth_m, s.water_depth_min_m,
        s.establish_soil_share_max, s.hop, s.spore_tries
    )
}

/// R1 at one face: the shortcut's verdict is the full gates', and a pass's darkness is
/// theirs to the bit.
fn assert_same_gate(view: &VoxelView<'_>, ground: &[Ground], site: Site, sc: &SpeciesConfig, label: &str) -> Gates {
    let full = ground_gates(view, ground, site, sc);
    let (passes, darkness) = spore_gate(view, ground, site, sc);
    assert_eq!(
        passes,
        full.passes(),
        "{label}: spore_gate's verdict differs from ground_gates' at {site:?} (sky {}, darkness {}, full gates {full:?}) for {}",
        full.sky_visibility,
        full.darkness,
        describe(sc)
    );
    if passes {
        assert_eq!(
            darkness.to_bits(),
            full.darkness.to_bits(),
            "{label}: a passing face's darkness differs at {site:?}: spore_gate {darkness}, ground_gates {} for {}",
            full.darkness,
            describe(sc)
        );
    }
    full
}

/// **R1, swept**: 160 drawn species settings × every support face of the cave world, the
/// shortcut's verdict and a passing face's darkness are the full gates'. The sweep must
/// hold every class that can tell the two apart: passes, substrate failures, failures on
/// another gate, part-dark passes, faces that pass with no sky but fail at their own (where
/// an early return would be wrong), and passes only the seep or the damp opened (where a
/// pre-filter at the wrong darkness would be wrong).
#[test]
fn spore_gate_gives_the_full_gates_verdict_for_every_drawn_species_and_face() {
    let w = cave_world();
    let view = w.view();
    let ground = cave_ground();
    let sites = faces(&view);
    let (mut pass, mut fail_substrate, mut fail_other, mut part_dark) = (0usize, 0usize, 0usize, 0usize);
    let (mut shut_by_sky, mut seep_opened, mut damp_opened, mut photo_pass, mut dark_species) = (0usize, 0usize, 0usize, 0usize, 0usize);
    for (k, sc) in settings(&w).iter().enumerate() {
        dark_species += usize::from(sc.dark_sky_max > 0.0);
        let dry = SpeciesConfig { dark_damp: 0.0, ..sc.clone() };
        for &site in &sites {
            let full = assert_same_gate(&view, &ground, site, sc, &format!("setting {k}"));
            // The same face at no sky at all, as an independent reading of the gates.
            let no_sky = Gates { light_ok: true, ..establishment_gates_with_sky(&view, site, sc, 0.0, full.dead_wood, full.litter) };
            // The same face with no cave damp: whether the damp is what opened its water gate.
            let undamped = establishment_gates_with_sky(&view, site, &dry, full.sky_visibility, full.dead_wood, full.litter);
            if full.passes() {
                pass += 1;
                part_dark += usize::from(full.darkness > 0.0 && full.darkness < 1.0);
                photo_pass += usize::from(sc.trophic == Trophic::Photo);
                seep_opened += usize::from(sc.trophic == Trophic::Saprotroph && full.substrate() < sc.establish_substrate_min);
                damp_opened += usize::from(!undamped.pore_ok);
            } else if !full.substrate_ok {
                fail_substrate += 1;
            } else {
                fail_other += 1;
            }
            shut_by_sky += usize::from(no_sky.passes() && !full.passes());
        }
    }
    let n = SETTINGS as usize * sites.len();
    eprintln!(
        "{} settings ({dark_species} with a dark habitat) x {} faces = {n}: pass {pass} (part-dark {part_dark}, \
         seep-opened {seep_opened}, damp-opened {damp_opened}, photo {photo_pass}), fail on substrate {fail_substrate}, \
         fail elsewhere {fail_other}, pass at no sky but shut at their own {shut_by_sky}",
        SETTINGS,
        sites.len()
    );
    assert_eq!(pass + fail_substrate + fail_other, n);
    for (count, what) in [
        (pass, "faces that pass"),
        (fail_substrate, "faces that fail on substrate"),
        (fail_other, "faces that fail on another gate"),
        (part_dark, "passing faces part dark"),
        (shut_by_sky, "faces open at no sky and shut at their own"),
        (seep_opened, "passes the seep opened"),
        (damp_opened, "passes the damp opened"),
        (photo_pass, "photo passes"),
    ] {
        assert!(count > 0, "the sweep is vacuous: no {what}");
    }
}

/// **R2, swept**: for every drawn setting and every support face as the donor's home, on
/// two ticks, the re-read landing is [`landing`]'s: the same variant and site. The sweep must
/// bank, lose and bank under a roof (a dark spore's lower face), with the dark bias on and off.
#[test]
fn spore_reread_lands_where_landing_lands_for_every_drawn_species_and_home() {
    let w = cave_world();
    let view = w.view();
    let ground = cave_ground();
    let sites = faces(&view);
    let config = FloraConfig::for_voxel_size(w.config().voxel_m);
    let (mut bank, mut lost, mut retry, mut under_roof, mut biased) = (0usize, 0usize, 0usize, 0usize, 0usize);
    for (k, sc) in settings(&w).iter().enumerate() {
        let dark = sc.dark_spore_bias > 0.0 && sc.dark_sky_max > 0.0;
        for &home in &sites {
            for tick in [3u64, 1_000_003] {
                let want = landing(&view, &ground, &config, sc, home, 1.0, w.config().seed, tick);
                let got = spore_reread(&view, &ground, sc, home, w.config().seed, tick);
                assert_eq!(got, want, "setting {k}: re-read landing from {home:?} on tick {tick} for {}", describe(sc));
                match want {
                    Landing::Bank(s) => {
                        bank += 1;
                        biased += usize::from(dark);
                        let top = view.supports_in_column(i64::from(s.x), s.z).last().copied();
                        under_roof += usize::from(top != Some(s.y));
                    }
                    Landing::Lost(_) => lost += 1,
                    Landing::Retry => retry += 1,
                }
            }
        }
    }
    eprintln!("landings: bank {bank} (dark-biased {biased}, under a roof {under_roof}), lost {lost}, retry {retry}");
    assert!(bank > 0 && lost > 0, "the sweep is vacuous: bank {bank}, lost {lost}");
    assert!(under_roof > 0, "the sweep never banked a spore under the roof");
    assert!(biased > 0 && biased < bank, "the sweep must bank with the dark bias both on and off");
}

/// A part-lit floor face at the cave's mouth: sky strictly between the dark inside and the
/// open floor. The deep face and the open face come with it.
fn mouth(view: &VoxelView<'_>) -> (Site, Site, Site) {
    let sky = |s: Site| view.sky_visibility(i64::from(s.x), s.y, s.z);
    let deep = Site { x: ROOF_END / 2, y: FLOOR_Y, z: 0 };
    let mouth = Site { x: ROOF_END - 1, y: FLOOR_Y, z: 0 };
    let open = Site { x: 13, y: FLOOR_Y, z: 0 };
    assert!(sky(deep) < sky(mouth) && sky(mouth) < sky(open), "fixture: deep {} mouth {} open {}", sky(deep), sky(mouth), sky(open));
    // Above the 0.9 `dark_sky_max` the hand-worked cases use: no darkness there for them.
    assert!(sky(open) > 0.9, "fixture: the open floor sees nearly the whole sky ({})", sky(open));
    (deep, mouth, open)
}

/// **The seep opens the substrate gate exactly as dark as the face is, and no further.** A
/// saprotroph that does not require substrate, with no substrate in reach, and its seep
/// threshold set to the part-lit mouth face's own darkness: that face passes, with that
/// darkness; one ulp more and it fails, though it would pass with no sky. The open face
/// fails, and the deep face passes.
#[test]
fn the_seep_opens_a_part_lit_face_only_up_to_its_own_darkness() {
    let w = cave_world();
    let view = w.view();
    let (deep, mouth_face, open) = mouth(&view);
    let mut sc = base(&w);
    sc.substrate_required = false;
    sc.establish_substrate_min = 1e9;
    sc.dark_sky_max = 0.9;
    sc.dark_sky_full = 0.05;
    let d = sc.darkness(view.sky_visibility(i64::from(mouth_face.x), mouth_face.y, mouth_face.z));
    assert!(d > 0.0 && d < 1.0, "fixture: the mouth face is part dark ({d})");
    let none: Vec<Ground> = Vec::new();
    sc.dark_establish_min = d;
    assert_eq!(spore_gate(&view, &none, mouth_face, &sc), (true, d), "seep at exactly the face's darkness");
    assert_same_gate(&view, &none, mouth_face, &sc, "seep met");
    assert!(spore_gate(&view, &none, deep, &sc).0, "the deep face is darker and passes");
    assert!(!spore_gate(&view, &none, open, &sc).0, "the open face has no darkness to open it");
    sc.dark_establish_min = d.next_up();
    assert!(!spore_gate(&view, &none, mouth_face, &sc).0, "seep one ulp past the face's darkness");
    assert_same_gate(&view, &none, mouth_face, &sc, "seep missed");
    // The seep switched off by requiring substrate: the dark no longer opens it.
    sc.dark_establish_min = d;
    sc.substrate_required = true;
    assert!(!spore_gate(&view, &none, deep, &sc).0, "a species that requires substrate gets no seep");
}

/// **The cave damp opens the water gate exactly as far as the face is dark.** On dry soil (at
/// the wilting point: available water 0) at the mouth face, with damp 1, a water threshold
/// equal to the face's darkness passes with that darkness, and one ulp more fails; with no
/// damp it fails, and with no dark habitat the damp does nothing.
#[test]
fn the_cave_damp_opens_a_dry_part_lit_face_only_up_to_its_own_darkness() {
    let w = cave_world();
    let view = w.view();
    let (_, mouth_face, _) = mouth(&view);
    assert_eq!(mouth_face.x % 4, 0, "fixture: the mouth column is the dry band");
    let mut sc = base(&w);
    sc.rooting_radius = 0;
    sc.dark_sky_max = 0.9;
    sc.dark_sky_full = 0.05;
    sc.dark_damp = 1.0;
    let d = sc.darkness(view.sky_visibility(i64::from(mouth_face.x), mouth_face.y, mouth_face.z));
    assert!(d > 0.0 && d < 1.0, "fixture: the mouth face is part dark ({d})");
    let none: Vec<Ground> = Vec::new();
    sc.establish_water_min = d;
    assert_eq!(spore_gate(&view, &none, mouth_face, &sc), (true, d), "water threshold at exactly the damp");
    assert_same_gate(&view, &none, mouth_face, &sc, "damp met");
    sc.establish_water_min = d.next_up();
    assert!(!spore_gate(&view, &none, mouth_face, &sc).0, "water threshold one ulp above the damp");
    assert_same_gate(&view, &none, mouth_face, &sc, "damp missed");
    sc.establish_water_min = d;
    sc.dark_damp = 0.0;
    assert!(!spore_gate(&view, &none, mouth_face, &sc).0, "no damp: dry soil fails a positive threshold");
    sc.dark_damp = 1.0;
    sc.dark_sky_max = 0.0;
    assert!(!spore_gate(&view, &none, mouth_face, &sc).0, "no dark habitat: no darkness, no damp");
    assert_same_gate(&view, &none, mouth_face, &sc, "no dark habitat");
}

/// **The substrate gate at its threshold, in the dark and in the open, with and without a dark
/// habitat**: the face's own box substrate as the threshold passes, one ulp more fails (the
/// seep off), and the shortcut agrees with the full gates each time.
#[test]
fn substrate_just_met_passes_and_just_missed_fails_dark_or_open() {
    let w = cave_world();
    let view = w.view();
    let ground = cave_ground();
    let (deep, mouth_face, open) = mouth(&view);
    for dark_max in [0.0, 0.9] {
        for site in [deep, mouth_face, open] {
            let mut sc = base(&w);
            sc.dark_sky_max = dark_max;
            sc.dark_sky_full = 0.05;
            sc.dark_damp = 1.0;
            let (dw, lit) = substrate_pools_in_box(&view, &ground, site, &sc);
            let s = dw + lit;
            assert!(s > 0.0, "fixture: substrate in reach of {site:?}");
            sc.establish_substrate_min = s;
            let label = format!("dark_sky_max {dark_max} at {site:?}, substrate {s}");
            assert!(spore_gate(&view, &ground, site, &sc).0, "{label}: threshold just met");
            assert_same_gate(&view, &ground, site, &sc, &label);
            sc.establish_substrate_min = s.next_up();
            assert!(!spore_gate(&view, &ground, site, &sc).0, "{label}: threshold just missed");
            assert_same_gate(&view, &ground, site, &sc, &label);
        }
    }
}

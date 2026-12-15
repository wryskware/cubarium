//! **MYC-PAIR-TESTS, package 3 (independent)**: a glowcap troop drawn as its caps
//! (`design/glowcap-troops-plan-2026-12-14.md`, "Drawing"; MYC-DRAW's "Decided"). CPU only: the
//! encoder and the repository's baked models, no device.
//!
//! - Today's glowcap stands pick only today's two steps (s00, s01) at every wood.
//! - Each cap size draws its own step, and the fine model at that step stands at the size Wrysk
//!   chose: a button about 8 cm, today's 16.4 and 22.7 cm caps, a 45 cm centrepiece (measured
//!   from the fine voxels, 7.8125 mm each).
//! - Cap draw ids are a range of their own: never a tuft's, never a stand's.
//! - The sparse walk and the full walk keep the same caps through eating, a second troop, a
//!   troop eaten bare and its fade.
//! - A network with no standing caps draws nothing.

use super::*;
use crate::voxel::tufts::{is_tuft, tuft_id};
use cubarium_voxel::{Command as Edit, Config, Material, World};
use cubarium_voxel_fauna::{Fauna, FaunaConfig};
use cubarium_voxel_flora::{CapDraw, Deposit, DepositKind, Flora, FloraConfig, Site};

const VOXEL_M: f64 = 0.125;
const HOME: Site = Site { x: 16, y: 1, z: 16 };
const OTHER: Site = Site { x: 7, y: 1, z: 7 };

/// A littered soil floor (support faces at `y = 1`), 4 m square at 0.125 m.
fn floor() -> (World, Flora) {
    let c = Config { width: 32, height: 10, depth: 32, voxel_m: VOXEL_M, soil_hold_deg: 0.0, ..Default::default() };
    let mut world = World::empty(c);
    for z in 0..32 {
        for x in 0..32 {
            world.apply(Edit::SetMaterial { x, y: 0, z, material: Material::Bedrock });
            world.apply(Edit::SetMaterial { x, y: 1, z, material: Material::Soil });
        }
    }
    let mut flora = Flora::new(FloraConfig { voxel_m: VOXEL_M, ..Default::default() });
    for z in 3..29 {
        for x in 3..29 {
            let litter = Deposit { kind: DepositKind::Litter, organic: 0.05, mineral: 0.0, energy: 0.0 };
            assert!(flora.deposit(Site { x, y: 1, z }, litter));
        }
    }
    (world, flora)
}

fn library() -> Arc<ModelLibrary> {
    Arc::new(ModelLibrary::load(&crate::manifest_dir().join("../../assets/voxel-models"), VOXEL_M).unwrap())
}

fn encoder(lib: &Arc<ModelLibrary>) -> Encoder {
    let mut cfg = VoxelConfig::default();
    cfg.sim.world = Config { width: 32, height: 10, depth: 32, voxel_m: VOXEL_M, ..Default::default() };
    cfg.render.fine.plants = vec![Species::Glowcap.name().into()];
    Encoder::new(&cfg, lib.clone()).unwrap()
}

fn caps(flora: &Flora) -> Vec<CapDraw> {
    let mut out = Vec::new();
    flora.view().troop_caps(&mut out);
    out
}

/// Every troop cap the encoder holds a slot for: draw id → (model step, leaving).
fn held_caps(enc: &Encoder) -> BTreeMap<u64, (u32, bool)> {
    enc.live
        .values()
        .map(|l| l.rec)
        .filter(|r| stand::is_cap(r.stand_id()))
        .map(|r| (r.stand_id(), (enc.shapes.fine_shape(r.shape).expect("a model shape").model.1, r.leaving())))
        .collect()
}

use std::collections::BTreeMap;

// ------------------------------------------------------------------ 9. today's stands

/// **Today's glowcap stands pick only today's two steps.** At every wood from a seedling to
/// the species' most, and for several stand ids, the stand's pick is s00 or s01, never one of
/// the troop's own steps; the smallest stand picks s00 and the biggest s01, as before.
#[test]
fn todays_glowcap_stands_pick_only_s00_and_s01() {
    let lib = library();
    let m = lib.plant(Species::Glowcap).expect("the glowcap model");
    assert!(m.steps.len() >= 4, "fixture: the troop's steps are baked ({} steps)", m.steps.len());
    let sc = FloraConfig { voxel_m: VOXEL_M, ..Default::default() }.species(Species::Glowcap).clone();
    let mut seen = std::collections::BTreeSet::new();
    for k in 1..=64 {
        let wood = sc.wood_max * f64::from(k) / 64.0;
        let (h, r) = (sc.crown_height_m_at(wood), sc.crown_radius_m_at(wood));
        for id in [1u64, 2, 99, 1 << 40] {
            let (step, _) = m.pick_sized(h, r, id).expect("a step");
            assert!(step < 2, "wood {wood}: a stand picked step {step}");
            seen.insert(step);
            assert!(m.select(h, id).is_some());
        }
    }
    let pick = |wood: f64| m.pick_sized(sc.crown_height_m_at(wood), sc.crown_radius_m_at(wood), 1).unwrap().0;
    assert_eq!(pick(sc.wood_max / 64.0), 0, "a small stand draws s00");
    assert_eq!(pick(sc.wood_max), 1, "a full stand draws s01");
    assert_eq!(seen.len(), 2);
}

// ------------------------------------------------------------------ 10. cap sizes and steps

/// **Each cap size draws its own step, at its size.** The steps for sizes 0..3 are distinct;
/// sizes 1 and 2 are today's s00 and s01; the button and the centrepiece are new steps. The
/// fine model at each step, measured in its 7.8125 mm voxels, stands: the button about 8 cm
/// (6 to 10), s00 16.4 cm and s01 22.7 cm (within one fine voxel), the centrepiece about 45 cm
/// (40 to 50); every variant of a step within one voxel of its first.
#[test]
fn each_cap_size_draws_its_own_step_at_wrysks_heights() {
    let lib = library();
    let m = lib.plant(Species::Glowcap).expect("the glowcap model");
    let steps: Vec<usize> = (0..4u8).map(|s| m.pick_cap(s, 7).expect("a cap step").0).collect();
    assert_eq!((steps[1], steps[2]), (0, 1), "the 16 and 23 cm caps are today's s00 and s01: {steps:?}");
    assert!(steps[0] >= 2 && steps[3] >= 2 && steps[0] != steps[3], "the button and centrepiece are new steps: {steps:?}");

    let pack = crate::voxel::fine::FinePack::open(&crate::manifest_dir().join("../../assets/voxel-models/fine/glowcap.fvp")).unwrap();
    const FINE_M: f64 = 0.0078125;
    let height = |name: &str| -> f64 {
        let f = pack.read(name).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(f64::from(f.voxel_m), FINE_M, "{name}: the game's fine voxel");
        let ys: Vec<i32> = f.cells.iter().map(|c| c.p()[1]).collect();
        f64::from(ys.iter().max().unwrap() - ys.iter().min().unwrap() + 1) * FINE_M
    };
    let bands = [(0.06, 0.10), (0.164 - FINE_M, 0.164 + FINE_M), (0.227 - FINE_M, 0.227 + FINE_M), (0.40, 0.50)];
    for (size, (&step, (lo, hi))) in steps.iter().zip(bands).enumerate() {
        let h0 = height(&format!("s{step:02}-v0-k0"));
        eprintln!("size {size}: step {step}, {h0:.4} m tall");
        assert!((lo..=hi).contains(&h0), "size {size} (step {step}) stands {h0:.4} m, not in {lo:.4}..{hi:.4}");
        for v in 1..3 {
            let name = format!("s{step:02}-v{v}-k0");
            if pack.names().any(|n| n == name) {
                assert!((height(&name) - h0).abs() <= FINE_M + 1e-12, "{name} against v0");
            }
        }
    }
}

// ------------------------------------------------------------------ 11. a range of their own

/// **Cap draw ids never meet tuft ids or stand ids.** Over the edges of every field (networks
/// 1 to `u32::MAX`, slots 0 to 255; tuft faces at 0, 1 and the top of each field, every
/// species; stand ids up to 2^62): `is_tuft` is false for every cap id and true for every
/// tuft id; `is_cap` the reverse; no id is in two sets; a cap id names its network back.
#[test]
fn cap_draw_ids_are_a_range_no_tuft_or_stand_reaches() {
    let mut cap_ids = std::collections::HashSet::new();
    for net in [1u32, 2, 255, 256, 65_535, 1 << 20, u32::MAX - 1, u32::MAX] {
        for slot in [0u64, 1, 10, 254, 255] {
            // The flora's id, as `CapDraw::id` is made (the plan: `1 << 63 | net << 8 | slot`).
            let flora_id = (1u64 << 63) | (u64::from(net) << 8) | slot;
            let id = stand::cap_draw_id(flora_id);
            assert!(!is_tuft(id), "cap {net}/{slot}: {id:#x} reads as a tuft");
            assert!(stand::is_cap(id));
            assert_eq!(stand::cap_net(id), Some(net));
            assert!(cap_ids.insert(id), "two caps share {id:#x}");
        }
    }
    let mut tufts = 0;
    for x in [0u32, 1, 47, 0xFF_FFFF] {
        for y in [0u32, 1, 0xFFFF] {
            for z in [0u32, 1, 0xFFFF] {
                for sp in Species::ALL {
                    let id = tuft_id(Site { x, y, z }, sp);
                    assert!(is_tuft(id), "tuft {x},{y},{z} {sp:?}: {id:#x}");
                    assert!(!stand::is_cap(id) && stand::cap_net(id).is_none(), "tuft {id:#x} reads as a cap");
                    assert!(!cap_ids.contains(&id));
                    tufts += 1;
                }
            }
        }
    }
    assert!(tufts > 0);
    for id in [0u64, 1, 2, 1000, u64::from(u32::MAX), (1 << 62) - 1] {
        assert!(!stand::is_cap(id) && !is_tuft(id), "stand id {id:#x}");
    }
    // A real troop's caps, through the flora's own ids.
    let (world, mut flora) = floor();
    let net = flora.found_network(&world, HOME).unwrap();
    let peak = flora.config().mycelium.troop_max_kg;
    assert!(flora.pose_troop(&world, net, peak, peak, 0.0));
    let drawn = caps(&flora);
    assert!(!drawn.is_empty());
    for c in &drawn {
        let id = stand::cap_draw_id(c.id);
        assert!(!is_tuft(id) && stand::cap_net(id) == Some(net));
    }
}

// ------------------------------------------------------------------ 12. sparse and full walks

/// **The sparse walk and the full walk keep the same caps.** Two encoders over one sequence:
/// one given no flora description every version (the full walk), the other a quiet one after
/// its first (the sparse walk: no stand moved). The sequence: the healthiest troop; 60 % of it
/// eaten; a second network's troop; the first eaten bare; past the fade. At each version both
/// hold the same caps on the same steps, leaving alike, and the caps not leaving are exactly the
/// flora's list.
#[test]
fn the_sparse_and_full_walks_hold_the_same_caps() {
    let (world, mut flora) = floor();
    let fauna = Fauna::new(FaunaConfig::default());
    let lib = library();
    let (mut full, mut sparse) = (encoder(&lib), encoder(&lib));
    let quiet = StandChanges::default();
    let fade = f64::from(life_timing(&VoxelConfig::default()).window());
    let one = flora.found_network(&world, HOME).unwrap();
    let peak = flora.config().mycelium.troop_max_kg;
    assert!(flora.pose_troop(&world, one, peak, peak, 0.0));
    let mut now = 0.0;
    let mut check = |flora: &Flora, now: f64, first: bool, what: &str| {
        full.encode_since(&world.view(), flora.view(), fauna.view(), now, None);
        let out = sparse.encode_since(&world.view(), flora.view(), fauna.view(), now, (!first).then_some(&quiet));
        assert!(first || out.sparse, "{what}: the second encoder walked sparse");
        let (a, b) = (held_caps(&full), held_caps(&sparse));
        assert_eq!(a, b, "{what}: full against sparse");
        let standing: Vec<u64> = a.iter().filter(|(_, v)| !v.1).map(|(id, _)| *id).collect();
        let mut want: Vec<u64> = caps(flora).iter().map(|c| stand::cap_draw_id(c.id)).collect();
        want.sort_unstable();
        assert_eq!(standing, want, "{what}: the caps drawn are the flora's");
        a
    };
    let whole = check(&flora, now, true, "the healthiest troop");
    assert!(whole.len() >= 3);

    now += 0.1;
    flora.take_caps(one, 0.6 * peak).unwrap();
    let eaten = check(&flora, now, false, "60 % eaten");
    assert!(eaten.values().any(|v| v.1), "an eaten cap leaves");

    now += 0.1;
    let two = flora.found_network(&world, OTHER).unwrap();
    assert!(flora.pose_troop(&world, two, 0.5 * peak, 0.5 * peak, 0.0));
    check(&flora, now, false, "a second troop");

    now += 0.1;
    flora.take_caps(one, f64::MAX).unwrap();
    check(&flora, now, false, "the first eaten bare");

    now += fade + 1.0;
    let left = check(&flora, now, false, "past the fade");
    assert!(left.keys().all(|&id| stand::cap_net(id) == Some(two)), "only the second troop's caps remain");
}

// ------------------------------------------------------------------ 13. no troop, nothing drawn

/// **A network with no standing caps draws nothing.** Two networks, one with a troop: every cap
/// held is the troop's network's, as many as the flora lists. A troop posed with no caps left
/// and then the network with no troop at all draw nothing, once the fade has passed, while
/// both networks still live.
#[test]
fn a_network_without_standing_caps_draws_none() {
    let (world, mut flora) = floor();
    let fauna = Fauna::new(FaunaConfig::default());
    let lib = library();
    let mut enc = encoder(&lib);
    let fade = f64::from(life_timing(&VoxelConfig::default()).window());
    let one = flora.found_network(&world, HOME).unwrap();
    let two = flora.found_network(&world, OTHER).unwrap();
    let peak = flora.config().mycelium.troop_max_kg;
    assert!(flora.pose_troop(&world, one, peak, peak, 0.0));
    assert!(flora.view().network(two).unwrap().troop.is_none());
    enc.encode_since(&world.view(), flora.view(), fauna.view(), 0.0, None);
    let held = held_caps(&enc);
    assert_eq!(held.len(), caps(&flora).len());
    assert!(held.keys().all(|&id| stand::cap_net(id) == Some(one)), "no cap of the troopless network");

    assert!(flora.pose_troop(&world, one, peak, 0.0, 0.0));
    assert!(flora.view().network(one).unwrap().troop.is_some(), "fixture: a troop holding nothing");
    enc.encode_since(&world.view(), flora.view(), fauna.view(), 0.1, None);
    enc.encode_since(&world.view(), flora.view(), fauna.view(), fade + 1.0, None);
    assert!(held_caps(&enc).is_empty(), "a troop with no caps draws none");
    assert!(enc.fine_ids().iter().all(|&id| !stand::is_cap(id)));
    assert!(flora.view().network(one).is_some() && flora.view().network(two).is_some());
}

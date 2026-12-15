//! MYC-DRAW (implementer checks): a glowcap troop is drawn as its caps, each a draw-only
//! glowcap after the stands at its own size (`design/glowcap-troops-plan-2026-12-14.md`,
//! "Drawing"), on a small hand-built world with the repository's baked 125 mm models. No device
//! is opened.
//!
//! Expectations come from the plan: one instance per cap the flora lists, in a range no stand
//! or tuft uses; the cap sizes on the four model sizes in order of height (a button, today's two,
//! the 45 cm centrepiece), today's stands still picking among today's two; nothing for a network
//! without a troop; a troop's lost caps leave through the fade, the sparse walk following.

use super::*;
use cubarium_voxel::{Command as Edit, Config, Material, World};
use cubarium_voxel_fauna::{Fauna, FaunaConfig};
use cubarium_voxel_flora::{CapDraw, Deposit, DepositKind, Flora, FloraConfig, Site};

const VOXEL_M: f64 = 0.125;
const HOME: Site = Site { x: 16, y: 1, z: 16 };

/// A littered soil floor (support faces at y = 1) and one glowcap network founded on it, no
/// troop yet.
fn fixture() -> (World, Flora, u32) {
    let c = Config { width: 32, height: 10, depth: 32, voxel_m: VOXEL_M, soil_hold_deg: 0.0, ..Default::default() };
    let mut world = World::empty(c);
    for z in 0..32 {
        for x in 0..32 {
            world.apply(Edit::SetMaterial { x, y: 0, z, material: Material::Bedrock });
            world.apply(Edit::SetMaterial { x, y: 1, z, material: Material::Soil });
        }
    }
    let mut flora = Flora::new(FloraConfig { voxel_m: VOXEL_M, ..Default::default() });
    for z in 4..28 {
        for x in 4..28 {
            let litter = Deposit { kind: DepositKind::Litter, organic: 0.05, mineral: 0.0, energy: 0.0 };
            assert!(flora.deposit(Site { x, y: 1, z }, litter), "fixture: litter on ({x}, {z})");
        }
    }
    let net = flora.found_network(&world, HOME).expect("fixture: a network on the litter");
    (world, flora, net)
}

fn encoder() -> (Encoder, Arc<ModelLibrary>) {
    let lib = Arc::new(ModelLibrary::load(&crate::manifest_dir().join("../../assets/voxel-models"), VOXEL_M).unwrap());
    let mut cfg = VoxelConfig::default();
    cfg.sim.world = Config { width: 32, height: 10, depth: 32, voxel_m: VOXEL_M, ..Default::default() };
    cfg.render.fine.plants = vec![Species::Glowcap.name().into()];
    (Encoder::new(&cfg, lib.clone()).unwrap(), lib)
}

fn caps(flora: &Flora) -> Vec<CapDraw> {
    let mut out = Vec::new();
    flora.view().troop_caps(&mut out);
    out
}

/// The live record of each cap draw id, by id.
fn cap_records(enc: &Encoder) -> Vec<(u64, Instance)> {
    let mut v: Vec<(u64, Instance)> = enc.live.values().map(|l| (l.rec.stand_id(), l.rec)).filter(|(id, _)| stand::is_cap(*id)).collect();
    v.sort_by_key(|e| e.0);
    v
}

fn step_of(enc: &Encoder, shape: u32) -> u32 {
    enc.shapes.fine_shape(shape).expect("a model shape").model.1
}

#[test]
fn a_troops_caps_each_draw_at_their_size_in_a_range_of_their_own() {
    let (world, mut flora, net) = fixture();
    let fauna = Fauna::new(FaunaConfig::default());
    let (mut enc, lib) = encoder();
    let peak = flora.config().mycelium.troop_max_kg;
    assert!(flora.pose_troop(&world, net, peak, peak, 0.0));
    let want = caps(&flora);
    assert_eq!(want.len(), 11, "fixture: the healthiest troop holds 1 + 2 + 4 + 4 caps");
    let out = enc.encode_since(&world.view(), flora.view(), fauna.view(), 0.0, None);
    let got = cap_records(&enc);
    let mut ids: Vec<u64> = want.iter().map(|c| stand::cap_draw_id(c.id)).collect();
    ids.sort_unstable();
    assert_eq!(got.iter().map(|e| e.0).collect::<Vec<_>>(), ids, "one instance per cap the flora lists");
    assert_eq!(out.upserts.len(), 11, "nothing else in the world draws");
    for (id, _) in &got {
        assert!(!crate::voxel::tufts::is_tuft(*id), "a cap's draw id is no tuft's");
        assert_eq!(stand::cap_net(*id), Some(net));
    }
    // Each size on its own model step, taller with the size; the stands' growth steps are
    // today's two, and only the button and the centrepiece are the troop's own.
    let m = lib.plant(Species::Glowcap).expect("the glowcap model");
    let mut by_size: [Option<u32>; 4] = [None; 4];
    for c in &want {
        let r = got.iter().find(|e| e.0 == stand::cap_draw_id(c.id)).expect("drawn").1;
        let step = step_of(&enc, r.shape);
        let held = by_size[usize::from(c.size)].get_or_insert(step);
        assert_eq!(*held, step, "every cap of size {} on one step", c.size);
    }
    let heights: Vec<f64> = by_size.iter().map(|s| m.steps[s.expect("each size drawn") as usize].height_m).collect();
    assert!(heights.windows(2).all(|w| w[0] < w[1]), "sizes rise with their step's height: {heights:?}");
    assert_eq!(m.grown_steps().len(), 2, "today's two glowcap steps grow");
    assert_eq!((by_size[1], by_size[2]), (Some(0), Some(1)), "the 16 and 23 cm caps are today's two steps");
    // A cap's lip glows full (`CapDraw::lit`); look's lip bits sit above wilt's.
    assert!(want.iter().all(|c| c.lit));
}

#[test]
fn todays_glowcap_stands_still_pick_todays_two_steps() {
    let (_, lib) = encoder();
    let m = lib.plant(Species::Glowcap).expect("the glowcap model");
    let today = model::PlantModel { steps: m.steps[..2].to_vec(), states: m.states.clone(), ..Default::default() };
    let fc = FloraConfig { voxel_m: VOXEL_M, ..Default::default() };
    let sc = fc.species(Species::Glowcap).clone();
    for k in 0..=40 {
        let wood = sc.wood_max * f64::from(k) / 40.0;
        let (h, r) = (sc.crown_height_m_at(wood), sc.crown_radius_m_at(wood));
        for id in [1u64, 7, 12345] {
            assert_eq!(m.pick_sized(h, r, id), today.pick_sized(h, r, id), "wood {wood}");
        }
    }
}

#[test]
fn a_network_without_a_troop_draws_no_cap() {
    let (world, flora, net) = fixture();
    let fauna = Fauna::new(FaunaConfig::default());
    let (mut enc, _) = encoder();
    assert!(flora.view().network(net).is_some_and(|n| n.troop.is_none()), "fixture: no troop yet");
    let out = enc.encode_since(&world.view(), flora.view(), fauna.view(), 0.0, None);
    assert!(out.upserts.is_empty() && cap_records(&enc).is_empty());
    assert!(enc.fine_ids().is_empty());
}

#[test]
fn a_fading_troop_loses_its_edge_caps_through_the_fade_on_the_sparse_walk() {
    let (world, mut flora, net) = fixture();
    let fauna = Fauna::new(FaunaConfig::default());
    let (mut enc, _) = encoder();
    let peak = flora.config().mycelium.troop_max_kg;
    assert!(flora.pose_troop(&world, net, peak, peak, 0.0));
    enc.encode_since(&world.view(), flora.view(), fauna.view(), 0.0, None);
    let full = cap_records(&enc);
    assert_eq!(enc.fine_ids(), {
        let mut v: Vec<u64> = caps(&flora).iter().map(|c| stand::cap_draw_id(c.id)).collect();
        v.sort_unstable();
        v
    }, "the fine pass draws the caps (in the flora's order, which is by id here)");
    // A third left: the middle caps stay, the edge ones go.
    assert!(flora.pose_troop(&world, net, peak, 0.35 * peak, 3600.0));
    let left: Vec<u64> = caps(&flora).iter().map(|c| stand::cap_draw_id(c.id)).collect();
    assert!(!left.is_empty() && left.len() < full.len());
    let quiet = StandChanges::default();
    let out = enc.encode_since(&world.view(), flora.view(), fauna.view(), 0.1, Some(&quiet));
    assert!(out.sparse, "the caps ride the sparse walk");
    let gone: Vec<u32> = full.iter().filter(|e| !left.contains(&e.0)).map(|e| e.1.slot).collect();
    assert!(!gone.is_empty());
    for slot in &gone {
        let r = out.upserts.iter().find(|r| r.slot == *slot).expect("a gone cap is sent");
        assert!(r.leaving(), "a gone cap leaves through its fade");
    }
    assert!(out.removes.is_empty(), "nothing is removed before its fade");
    let end = f64::from(life_timing(&VoxelConfig::default()).window()) + 1.0;
    let out = enc.encode_since(&world.view(), flora.view(), fauna.view(), end, Some(&quiet));
    assert!(out.sparse);
    let mut removed = out.removes.clone();
    removed.sort_unstable();
    let mut gone = gone;
    gone.sort_unstable();
    assert_eq!(removed, gone, "the gone caps' slots freed once their fade passed");
    assert_eq!(cap_records(&enc).iter().map(|e| e.0).collect::<Vec<_>>(), {
        let mut l = left.clone();
        l.sort_unstable();
        l
    });
    // The troop gone whole: every cap leaves.
    flora.pose_troop(&world, net, peak, 0.0, 7200.0);
    let out = enc.encode_since(&world.view(), flora.view(), fauna.view(), end + 0.1, Some(&quiet));
    assert!(caps(&flora).is_empty());
    assert_eq!(out.upserts.iter().filter(|r| r.leaving()).count(), left.len());
}

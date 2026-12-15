//! **FRUIT-RAIN on a bunch two vines share, the independent pass** (FRUIT-TESTS; brief
//! `/build/scratch/ECO-REBALANCE/fruit-rain/tests-brief.md`). A bunch stands for faces of
//! both vines, and each vine pays its own faces' part (BUNCH-FIX); under FRUIT-RAIN each
//! vine's part follows its **own** roots' water, so a wet vine and a dry vine on one bunch
//! set only the wet one's part, whichever owns the bunch face. The thresholds are the vine
//! table's own.
//!
//! The fixture: a rock wall at `x = 6`, its west faces `y = 3..=6`, `z = 1..=4` (16 faces, one
//! patch, one bloom, one bunch on the bloom's name face). Vine A roots at `z = 1` and covers
//! `z = 1..=2`, vine B roots at `z = 4` and covers `z = 3..=4`: their root boxes (radius 1)
//! hold the soil of `z = 0..=2` and `z = 3..=5`, each wetted here to its own available water.
//! The vines drink nothing, so the soil holds. The bunch face is put in flower and stepped
//! until it closes. Every knob read is set here; expectations are the same bunch with both
//! vines wet, as fractions of faces owned.

use cubarium_voxel::weather::DayClock;
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, DT, Material, World};
use cubarium_voxel_flora::{Face, FaceDir, Flora, FloraConfig, Site, SpurPhase, VineId, VineSeed};

const V: f64 = 0.25;
const DEPTH: u32 = 8;

fn wf(y: u32, z: u32) -> Face {
    Face::new(6, y, z, FaceDir::NegX)
}

/// Soil at `y = 1..=2` everywhere, at available water `a_lo` for `z <= 2`, `a_hi` for
/// `z = 3..=5` and 0 beyond; the rock wall over it; the day at noon.
fn world(a_lo: f64, a_hi: f64) -> World {
    let mut w = World::empty(VoxelConfig {
        width: 10,
        height: 12,
        depth: DEPTH,
        voxel_m: V,
        seed: 9,
        day: DayClock { start_hour: 12.0, ..DayClock::default() },
        soil_hold_deg: 0.0, ..VoxelConfig::default()
    });
    let m = cubarium_voxel::Materials::DEFAULT;
    let cap = m.pore_capacity(Material::Soil) * w.config().voxel_volume();
    let (wp, fc) = (m.wilting_point(Material::Soil), m.field_capacity(Material::Soil));
    for z in 0..DEPTH {
        let a = match z {
            0..=2 => a_lo,
            3..=5 => a_hi,
            _ => 0.0,
        };
        for x in 0..10i64 {
            for y in 1..=2 {
                w.apply(WorldCommand::AddWater { x, y, z, volume_m3: (wp + a * (fc - wp)) * cap });
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
        for y in 1..=8 {
            w.apply(WorldCommand::SetMaterial { x: 6, y, z, material: Material::Rock });
        }
    }
    w
}

/// No spreading, sisters, drinking or dormancy; one bloom of the 16 faces with one bunch; a
/// visit-free flower sets the full bunch; a short flowering and a bunch far below the reserve.
fn config() -> FloraConfig {
    let mut c = FloraConfig { decomposition: 0.0, wood_decomposition: 0.0, carrion_decomposition: 0.0, ..FloraConfig::default() };
    c.step_every = 1;
    let v = &mut c.latticevine;
    v.spread_cost = 1e12;
    v.sister_cost = 1e12;
    v.transpiration_m3_per_s = 0.0;
    v.seep_drinker = false;
    v.dry_spell_s = 1e9;
    v.spur_reserve_min = 1e-9;
    v.spur_share = 1.0;
    v.bud_s = 1.0;
    v.flower_s = 1.0;
    v.fruit_s = 60.0;
    v.spent_s = 1.0;
    v.nectar_per_face_s = 1e-6;
    v.fruit_per_face_s = 1e-5;
    v.pollination_floor = 1.0;
    v.pollination_visits = 1.0;
    v.faces_per_bloom = 16.0;
    v.bloom_span_m = 8.0 * V;
    v.bunch_square = 0;
    c
}

/// Vine A over `z = 1..=2`, vine B over `z = 3..=4`, both rich.
fn two_vines(c: &FloraConfig, w: &World) -> (Flora, VineId, VineId) {
    let mut flora = Flora::new(c.clone());
    let vine = |flora: &mut Flora, root_z: u32, zs: [u32; 2]| {
        let first = wf(3, root_z);
        let id = flora.seed_vine(w, VineSeed { root: Site { x: 5, y: 2, z: root_z }, first, reserve: 100.0, lineage: None }).expect("fixture: the vine roots");
        for z in zs {
            for y in 3..=6 {
                if wf(y, z) != first {
                    assert!(flora.cover_face(w, id, wf(y, z), 1.0), "fixture: cover {:?}", wf(y, z));
                }
            }
        }
        id
    };
    let a = vine(&mut flora, 1, [1, 2]);
    let b = vine(&mut flora, 4, [3, 4]);
    (flora, a, b)
}

fn closes(flora: &Flora, when: &str) {
    let v = flora.view();
    for (name, got, want) in [
        ("organic", v.organic(), v.ledger.expected_organic()),
        ("mineral", v.mineral(), v.ledger.expected_mineral()),
        ("energy", v.energy(), v.ledger.expected_energy()),
    ] {
        assert!((got - want).abs() <= 1e-9 * got.abs().max(1.0), "{when}: the {name} ledger closes: {got} against {want}");
    }
}

/// The bloom's one bunch face and the vine owning it (a function of the cover alone).
fn the_bunch() -> (Face, bool) {
    let c = config();
    let mut w = world(1.0, 1.0);
    let (mut flora, a, b) = two_vines(&c, &w);
    flora.step(&mut w);
    let cover = &flora.view().cover;
    let mut bunches = Vec::new();
    for id in [a, b] {
        for cf in cover.faces_of(id) {
            let s = cover.slot(cf.face).expect("a slot");
            if cover.bunch_carry(s) > 0.0 {
                assert_eq!(cover.bloom_of(cf.face), cover.bloom_of(wf(3, 1)), "fixture: one bloom");
                assert_eq!(cover.bloom_of(cf.face), cover.bloom_of(wf(6, 4)), "fixture: one bloom");
                assert!((cover.bunch_carry(s) - 16.0).abs() < 1e-12, "fixture: one bunch for 16 faces");
                bunches.push((cf.face, id == a));
            }
        }
    }
    assert_eq!(bunches.len(), 1, "fixture: one bunch: {bunches:?}");
    bunches[0]
}

/// The bunch's fruit once its flower closes, with the owner's roots at `owner` and the other
/// vine's at `other` (available water), and each vine's water as the vine read it.
fn bunch_set(c: &FloraConfig, owner: f64, other: f64) -> (f64, f64, f64) {
    let (bunch, a_owns) = the_bunch();
    let (a_water, b_water) = if a_owns { (owner, other) } else { (other, owner) };
    let mut w = world(a_water, b_water);
    let (mut flora, a, b) = two_vines(c, &w);
    let (own_id, other_id) = if a_owns { (a, b) } else { (b, a) };
    assert!(flora.set_spur(bunch, SpurPhase::Flower, 0.0), "fixture: the bunch in flower");
    closes(&flora, "in flower");
    let limit = (c.latticevine.flower_s / DT).ceil() as usize + 5;
    let mut closed = false;
    for k in 0..limit {
        flora.step(&mut w);
        closes(&flora, &format!("owner {owner}, other {other}, tick {k}"));
        if flora.view().cover.face(bunch).expect("covered").spur != SpurPhase::Flower {
            closed = true;
            break;
        }
    }
    assert!(closed, "fixture: the flower closed within {limit} ticks");
    let v = flora.view();
    assert_eq!(v.cover.face(bunch).expect("covered").spur, SpurPhase::Fruit);
    let water = |id: VineId| v.cover.vine(id).expect("the vine lives").water;
    assert!(!v.cover.vine(own_id).unwrap().dormant && !v.cover.vine(other_id).unwrap().dormant, "fixture: no dormancy");
    (v.cover.face(bunch).expect("covered").fruit, water(own_id), water(other_id))
}

fn near(got: f64, want: f64, full: f64, what: &str) {
    assert!((got - want).abs() <= 1e-12 * full, "{what}: {got} against {want} (full {full})");
}

/// **A wet vine and a dry vine on one bunch set only the wet one's part.** Each vine owns
/// half the bloom's faces. Both wet: the full bunch, as with the rule off. Owner wet, other
/// dry: the owner's half; owner dry, other wet: the other's half; both dry: nothing. With the
/// rule off the dry pair sets the full bunch (the dryness acts only through the rule). The
/// books close every tick. Catches each vine's part scaled by the bunch owner's water (or
/// the other's not scaled at all), and a dry vine's unpaid part booked anyway.
#[test]
fn a_shared_bunch_sets_only_the_wet_vines_part() {
    let c = config();
    let vc = &c.latticevine;
    assert!(vc.fruit_dry_water > 0.0 && vc.fruit_wet_water < 1.0, "fixture: the shipped ramp lies inside 0..1");
    let mut off = c.clone();
    off.latticevine.fruit_dry_water = 0.0;
    off.latticevine.fruit_wet_water = 0.0;

    let (full, own_w, other_w) = bunch_set(&c, 1.0, 1.0);
    assert!(full > 0.0, "fixture: the wet bunch sets");
    assert!(full < 0.01 * 100.0 / vc.fruit_cost.max(1.0), "fixture: the bunch is far below what the reserve pays");
    assert!(own_w >= vc.fruit_wet_water && other_w >= vc.fruit_wet_water, "fixture: both wet ({own_w}, {other_w})");
    near(bunch_set(&off, 1.0, 1.0).0, full, full, "both wet, rule off");

    let (half_own, own_w, other_w) = bunch_set(&c, 1.0, 0.0);
    assert!(own_w >= vc.fruit_wet_water && other_w <= vc.fruit_dry_water, "fixture: owner wet, other dry ({own_w}, {other_w})");
    near(half_own, 0.5 * full, full, "owner wet, other dry: the owner's half");

    let (half_other, own_w, other_w) = bunch_set(&c, 0.0, 1.0);
    assert!(own_w <= vc.fruit_dry_water && other_w >= vc.fruit_wet_water, "fixture: owner dry, other wet ({own_w}, {other_w})");
    near(half_other, 0.5 * full, full, "owner dry, other wet: the other's half");

    assert_eq!(bunch_set(&c, 0.0, 0.0).0, 0.0, "both dry: nothing sets");
    near(bunch_set(&off, 0.0, 0.0).0, full, full, "both dry, rule off: the full bunch");
}

/// **The vine's ramp is the vine table's.** With only the vine's thresholds moved to 0.6 and
/// 0.9 (the stands' left as shipped), both vines at 0.5 set nothing, at 0.75 half the bunch
/// and at 0.95 all of it, whichever face pays. Catches the vine reading the stands' table or
/// a baked-in threshold, in the owner's step and in the other vine's settle.
#[test]
fn the_bunch_follows_the_vine_tables_thresholds() {
    let mut c = config();
    c.latticevine.fruit_dry_water = 0.6;
    c.latticevine.fruit_wet_water = 0.9;
    let (full, own_w, other_w) = bunch_set(&c, 0.95, 0.95);
    assert!(full > 0.0 && own_w >= 0.9 && other_w >= 0.9, "fixture: both wet ({own_w}, {other_w})");
    let (none, own_w, other_w) = bunch_set(&c, 0.5, 0.5);
    assert!((own_w - 0.5).abs() < 0.05 && (other_w - 0.5).abs() < 0.05, "fixture: the vines read about 0.5 ({own_w}, {other_w})");
    assert_eq!(none, 0.0, "at 0.5, below the configured dry line, nothing sets");
    let (half, own_w, other_w) = bunch_set(&c, 0.75, 0.75);
    let want = 0.5 * (((own_w - 0.6) / 0.3) + ((other_w - 0.6) / 0.3)) * full;
    near(half, want, full, "at 0.75: each half scaled by its own vine's ramp");
    assert!((half - 0.5 * full).abs() <= 0.1 * full, "at 0.75 about half the bunch: {half} of {full}");
}

//! **BLOOMCROWN-FRUIT-TESTS**: independent checks of the bloomcrown's one big fruit through
//! the flora's public interface (`Flora::step`, `visit_stand`, `take_stand_fruit`,
//! `take_stand_nectar`, `Stand::crop_look`, the ledger and the ground).
//!
//! Expectations are hand-worked from the requirements (the pitch's §3 stage table and the
//! set law `cap · (floor + (1 − floor) · min(1, visits / pollination_visits))`), on short
//! explicit crop numbers set here, never the shipped ones. The plain is held at noon and only
//! the flora is stepped: light is constant and fruit grows at `fruit_per_s` every tick.

use cubarium_voxel::weather::DayClock;
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::{Command, CropPhase, CropStage, DT, Flora, FloraConfig, Site, Species, SpeciesConfig, Stand};

/// The crop numbers every fixture starts from: a 0.05 fruit cap made at 1e-3 a second (a full
/// set swells 50 s, the floor's 0.2 of it 10 s), flowers open 30 s, a crop falls 300 s after
/// it sets, a mean 100 s rest after it.
const CAP: f64 = 0.05;
const RATE: f64 = 1e-3;
const FLOWER_S: f64 = 30.0;
const DROP_S: f64 = 300.0;
const REST_S: f64 = 100.0;
const FLOOR: f64 = 0.2;
const FULL_AT: f64 = 3.0;
const NECTAR_CAP: f64 = 0.01;

fn ticks(seconds: f64) -> usize {
    (seconds / DT).round() as usize
}

/// A 0.25 m soil plain, 16 × 8 columns, at field capacity, held at noon.
fn plain() -> World {
    let (width, depth) = (16u32, 8u32);
    let mut w = World::empty(VoxelConfig {
        width,
        height: 10,
        depth,
        voxel_m: 0.25,
        seed: 41,
        day: DayClock { start_hour: 12.0, ..DayClock::default() },
        ..VoxelConfig::default()
    });
    let m = cubarium_voxel::Materials::DEFAULT;
    let cap = m.pore_capacity(Material::Soil) * w.config().voxel_volume();
    let fc = m.field_capacity(Material::Soil);
    for z in 0..depth {
        for x in 0..i64::from(width) {
            for y in 1..=2 {
                w.apply(WorldCommand::AddWater { x, y, z, volume_m3: fc * cap });
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    w
}

/// The short crop on one species' config.
fn crop(sc: &mut SpeciesConfig) {
    sc.wood_max = 0.6;
    sc.transpiration_m_per_s = 0.0;
    sc.propagule_rate = 0.0;
    sc.fruit_per_s = RATE;
    sc.fruit_cap = CAP;
    sc.fruit_drop_s = DROP_S;
    sc.fruit_rest_s = REST_S;
    sc.flower_s = FLOWER_S;
    sc.fruit_cost = 2.0;
    sc.pollination_floor = FLOOR;
    sc.pollination_visits = FULL_AT;
    sc.fruit_mineral_fraction = 0.01;
    sc.nectar_per_s = 1e-3;
    sc.nectar_cap = NECTAR_CAP;
    sc.nectar_between_share = 0.0;
    sc.fruit_fall_seed_share = 0.0;
}

fn config(tune: impl Fn(&mut FloraConfig)) -> FloraConfig {
    let mut c = FloraConfig::default();
    crop(&mut c.bloomcrown);
    tune(&mut c);
    c
}

/// A full-grown stand of `species` on column `(x, 3)`; its site.
fn grown(flora: &mut Flora, w: &World, species: Species, x: i64) -> Site {
    let wood = flora.config().species(species).wood_max;
    assert!(flora.apply(w, Command::Seed { x, z: 3, species, wood }), "fixture: seed a {species:?}");
    let site = Site { x: x as u32, y: 2, z: 3 };
    assert!(flora.view().stand_at(site).is_some(), "fixture: the {species:?} stands at {site:?}");
    site
}

fn stand(flora: &Flora, site: Site) -> Stand {
    flora.view().stand_at(site).expect("the stand lives").clone()
}

fn phase(flora: &Flora, site: Site) -> CropPhase {
    stand(flora, site).crop.phase
}

/// Step until the stand's crop is in `want`, at most `seconds`; the ticks taken.
fn step_until(flora: &mut Flora, w: &mut World, site: Site, want: CropPhase, seconds: f64) -> usize {
    let mut k = 0;
    while phase(flora, site) != want {
        flora.step(w);
        k += 1;
        assert!(k <= ticks(seconds), "the crop reaches {want:?} within {seconds} s");
    }
    k
}

fn closes(flora: &Flora, when: &str) {
    let v = flora.view();
    for (name, got, want) in [
        ("organic", v.organic(), v.ledger.expected_organic()),
        ("mineral", v.mineral(), v.ledger.expected_mineral()),
        ("energy", v.energy(), v.ledger.expected_energy()),
    ] {
        assert!((got - want).abs() <= 1e-8 * got.abs().max(1.0), "{when}: the {name} books close: {got} against {want}");
    }
}

/// **Visits count only while the flowers are open, and each flowering starts from none.**
/// With a trickle on (half the cap between flowerings), the crown holds nectar while its crop
/// swells and while it rests, and that nectar can be drunk — but a visit then counts nothing
/// (`visit_stand` false, no visit booked). A first flowering visited 5 times sets a full crop;
/// the next, visited by no one, sets the floor's 0.2 of the cap, not a crop carried over from
/// the last flowering or from the sips between. The ledger books one crop of each kind.
#[test]
fn visits_count_only_in_flower_and_each_flowering_sets_from_its_own() {
    let mut w = plain();
    let mut flora = Flora::new(config(|c| c.bloomcrown.nectar_between_share = 0.5));
    let site = grown(&mut flora, &w, Species::Bloomcrown, 5);
    step_until(&mut flora, &mut w, site, CropPhase::Flower, 10.0);
    for _ in 0..5 {
        assert!(flora.visit_stand(site), "a visit to open flowers counts");
    }
    step_until(&mut flora, &mut w, site, CropPhase::Fruit, FLOWER_S + 1.0);
    let set = stand(&flora, site).crop_look(&flora.config().bloomcrown).set;
    assert!((set - 1.0).abs() <= 1e-9, "5 visits (full at 3) set the whole cap: {set}");
    let booked = flora.view().ledger.flower_visits[0];
    // Between flowerings: sip and visit every 2 s until the next flowering opens.
    let (mut sipped_in_fruit, mut sipped_in_rest) = (false, false);
    let mut k = 0;
    while phase(&flora, site) != CropPhase::Flower {
        if k % ticks(2.0) == 0 {
            let p = phase(&flora, site);
            if flora.take_stand_nectar(site, 1e-5).is_some() {
                sipped_in_fruit |= p == CropPhase::Fruit;
                sipped_in_rest |= p == CropPhase::Idle;
            }
            assert!(!flora.visit_stand(site), "tick {k} ({p:?}): a visit out of flower counts nothing");
        }
        flora.step(&mut w);
        k += 1;
        assert!(k <= ticks(DROP_S + 20.0 * REST_S), "the stand flowers again");
    }
    assert!(sipped_in_fruit && sipped_in_rest, "fixture: the trickle could be drunk in fruit ({sipped_in_fruit}) and at rest ({sipped_in_rest})");
    assert_eq!(flora.view().ledger.flower_visits[0], booked, "no visit booked between flowerings");
    assert_eq!(stand(&flora, site).crop.visits, 0, "a new flowering opens with no visits");
    step_until(&mut flora, &mut w, site, CropPhase::Fruit, FLOWER_S + 1.0);
    let set = stand(&flora, site).crop_look(&flora.config().bloomcrown).set;
    assert!((set - FLOOR).abs() <= 1e-9, "an unvisited flowering sets the floor, {FLOOR} of the cap: {set}");
    let i = Species::Bloomcrown.index();
    assert_eq!(flora.view().ledger.crops_set_by[i], [1, 1], "one unvisited and one visited crop booked");
    closes(&flora, "two crops");
}

/// **One crop makes its set once, even eaten as it swells.** A full set (5 visits, full at 3)
/// is eaten to nothing every tick while it hangs: in all the stand hangs exactly the cap, 0.05,
/// never more (a crop that refilled what was eaten, or set again, would hang more), the set
/// never reads above the cap and the hanging fruit never above the set; eaten out once made, the
/// crop is over and no fruit hangs again until the stand has flowered again. The ledger's
/// `fruit_made` books the 0.05.
#[test]
fn a_crop_hangs_its_set_once_even_eaten_as_it_swells() {
    let mut w = plain();
    let mut flora = Flora::new(config(|_| {}));
    let site = grown(&mut flora, &w, Species::Bloomcrown, 5);
    step_until(&mut flora, &mut w, site, CropPhase::Flower, 10.0);
    for _ in 0..5 {
        assert!(flora.visit_stand(site));
    }
    step_until(&mut flora, &mut w, site, CropPhase::Fruit, FLOWER_S + 1.0);
    let sc = flora.config().bloomcrown.clone();
    let mut eaten = 0.0;
    let mut k = 0;
    while phase(&flora, site) == CropPhase::Fruit {
        let l = stand(&flora, site).crop_look(&sc);
        assert!(l.set <= 1.0 + 1e-12, "tick {k}: the set {} never above the cap", l.set);
        assert!(l.fill <= l.set + 1e-12, "tick {k}: the fill {} never above the set {}", l.fill, l.set);
        if let Some(t) = flora.take_stand_fruit(site, 1.0) {
            eaten += t.organic;
        }
        flora.step(&mut w);
        k += 1;
        assert!(k <= ticks(DROP_S) + 2, "the crop ends");
    }
    assert!((eaten - CAP).abs() <= 1e-12, "the crop hung exactly its set, {CAP}: {eaten}");
    assert!(k < ticks(DROP_S), "the crop ended eaten out ({k} ticks), not by falling");
    assert!(
        (flora.view().ledger.fruit_made[Species::Bloomcrown.index()] - CAP).abs() <= 1e-12,
        "fruit_made books the one crop: {}",
        flora.view().ledger.fruit_made[Species::Bloomcrown.index()]
    );
    // Over: nothing hangs again before the next flowering.
    let mut k = 0;
    while phase(&flora, site) != CropPhase::Flower {
        assert!(!(stand(&flora, site).fruit > 0.0), "tick {k} after the crop: no second fruit before a flowering");
        flora.step(&mut w);
        k += 1;
        assert!(k <= ticks(20.0 * REST_S), "the stand flowers again");
    }
    closes(&flora, "an eaten crop");
}

/// **`crop_look` follows the crop tick by tick.** Unvisited (set = the floor, 0.01 of fruit),
/// at 1e-3 a second the fruit takes 10 s to make: the look is Flower (nothing hanging or set)
/// for the 30 s the flowers stand open, Swelling (fill below a set of 0.2) for those 10 s —
/// not Ripe while fruit is still being made — then Ripe (fill = set) until the crop falls
/// 300 s after it set, then Spent or Bare with nothing hanging. `fill` is always the hanging
/// fruit over the cap.
#[test]
fn crop_look_matches_the_crop_every_tick() {
    let mut w = plain();
    let mut flora = Flora::new(config(|_| {}));
    let site = grown(&mut flora, &w, Species::Bloomcrown, 5);
    let sc = flora.config().bloomcrown.clone();
    let mut entered: Vec<(CropStage, usize)> = Vec::new();
    for t in 0..ticks(FLOWER_S + DROP_S + 5.0) {
        flora.step(&mut w);
        let st = stand(&flora, site);
        let l = st.crop_look(&sc);
        assert!((l.fill - st.fruit / CAP).abs() <= 1e-12, "tick {t}: fill {} is the fruit {} over the cap", l.fill, st.fruit);
        match l.stage {
            CropStage::Flower => assert!(l.fill == 0.0 && l.set == 0.0, "tick {t}: in flower nothing hangs or is set: {l:?}"),
            CropStage::Swelling => {
                assert!((l.set - FLOOR).abs() <= 1e-9, "tick {t}: swelling toward the floor's set: {l:?}");
                assert!(l.fill < l.set, "tick {t}: swelling, the fruit is not all made: {l:?}");
            }
            CropStage::Ripe => assert!(l.fill > 0.0 && (l.fill - l.set).abs() <= 1e-12, "tick {t}: ripe, the whole set hangs: {l:?}"),
            CropStage::Spent | CropStage::Bare => assert!(l.fill == 0.0 && l.set == 0.0, "tick {t}: no crop, nothing hangs: {l:?}"),
        }
        if entered.last().map(|e| e.0) != Some(l.stage) {
            entered.push((l.stage, t));
        }
    }
    let stages: Vec<CropStage> = entered.iter().map(|e| e.0).collect();
    use CropStage::*;
    assert_eq!(&stages[..4], &[Flower, Swelling, Ripe, Spent], "the stages in order: {entered:?}");
    let secs = |a: usize, b: usize| (entered[b].1 - entered[a].1) as f64 * DT;
    let swell = FLOOR * CAP / RATE;
    assert!((secs(0, 1) - FLOWER_S).abs() <= 2.0 * DT, "in flower {} s, want {FLOWER_S}", secs(0, 1));
    assert!((secs(1, 2) - swell).abs() <= 2.0 * DT, "swelling {} s, want the set over the rate, {swell} s", secs(1, 2));
    assert!((secs(1, 3) - DROP_S).abs() <= 2.0 * DT, "set to fall {} s, want {DROP_S}", secs(1, 3));
}

/// **A fallen crop is split, not doubled or lost, and only by its own species' share.** Two
/// worlds differ only in the bloomcrown's `fruit_fall_seed_share` (0 and 0.3); a lanternberry
/// with its own share 0 grows beside it in both. On the tick each crop falls, the bloomcrown's
/// site gains 0.3 of the fallen fruit as bloomcrown seed in the second world and that much
/// less litter than in the first (the litter difference between the worlds is exactly the
/// seed); the ledger's `fruit_sown` books it. The lanternberry's fall sows nothing in either
/// world. The books close in both.
#[test]
fn a_fallen_crop_splits_into_seed_and_litter_by_its_own_species_share() {
    const SHARE: f64 = 0.3;
    struct Fall {
        fell: f64,
        litter: f64,
        seed: f64,
        lb_seed: f64,
        lb_fell: f64,
    }
    let run = |share: f64| -> (Fall, Flora) {
        let mut w = plain();
        let mut flora = Flora::new(config(|c| {
            c.bloomcrown.fruit_fall_seed_share = share;
            crop(&mut c.lanternberry);
        }));
        let bc = grown(&mut flora, &w, Species::Bloomcrown, 4);
        let lb = grown(&mut flora, &w, Species::Lanternberry, 12);
        let (ib, il) = (Species::Bloomcrown.index(), Species::Lanternberry.index());
        let ground = |f: &Flora, s: Site, sp: Species| f.view().ground_at(s).map_or((0.0, 0.0), |g| (g.litter, g.seed_organic(sp)));
        let mut fall = None;
        let mut lb_fall = None;
        for _ in 0..ticks(FLOWER_S + DROP_S + 5.0) {
            let (fell0, lb_fell0) = (flora.view().ledger.fruit_fell[ib], flora.view().ledger.fruit_fell[il]);
            let ((litter0, seed0), (_, lb_seed0)) = (ground(&flora, bc, Species::Bloomcrown), ground(&flora, lb, Species::Lanternberry));
            flora.step(&mut w);
            let fell = flora.view().ledger.fruit_fell[ib] - fell0;
            if fell > 0.0 {
                let (litter1, seed1) = ground(&flora, bc, Species::Bloomcrown);
                fall = Some((fell, litter1 - litter0, seed1 - seed0));
            }
            let lb_fell = flora.view().ledger.fruit_fell[il] - lb_fell0;
            if lb_fell > 0.0 {
                lb_fall = Some((lb_fell, ground(&flora, lb, Species::Lanternberry).1 - lb_seed0));
            }
        }
        let (fell, litter, seed) = fall.expect("the bloomcrown's crop fell");
        let (lb_fell, lb_seed) = lb_fall.expect("the lanternberry's crop fell");
        closes(&flora, &format!("share {share}"));
        (Fall { fell, litter, seed, lb_seed, lb_fell }, flora)
    };
    let (none, _) = run(0.0);
    let (some, flora) = run(SHARE);
    assert!((none.fell - some.fell).abs() <= 1e-12 && none.fell > 0.0, "fixture: the same crop fell in both: {} and {}", none.fell, some.fell);
    assert_eq!(none.seed, 0.0, "share 0: no seed from the fall");
    assert!((some.seed - SHARE * some.fell).abs() <= 1e-12, "share {SHARE}: {} sown of {} fallen", some.seed, some.fell);
    let less_litter = none.litter - some.litter;
    assert!(
        (less_litter - SHARE * some.fell).abs() <= 1e-9 * some.fell,
        "the seed came out of the litter: {less_litter} less litter, {} sown",
        some.seed
    );
    let led = &flora.view().ledger;
    assert!((led.fruit_sown[Species::Bloomcrown.index()] - SHARE * led.fruit_fell[Species::Bloomcrown.index()]).abs() <= 1e-12, "fruit_sown books the seed");
    assert!(some.lb_fell > 0.0 && none.lb_fell > 0.0, "fixture: the lanternberry's crop fell");
    assert_eq!((some.lb_seed, none.lb_seed), (0.0, 0.0), "the lanternberry (share 0) sows nothing whatever the bloomcrown's share");
    assert_eq!(led.fruit_sown[Species::Lanternberry.index()], 0.0, "no lanternberry fruit booked sown");
}

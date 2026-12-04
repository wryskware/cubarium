//! **CAPGNAWER-STAGE: the giving-up offer counts the stand's induced defence**
//! (`teachers.give_up_defence_weight`, `step::act::founder_feed`). A stand that has raised its
//! grazing defence `d` gives each bite `(1 − d)` of the ask, so a forager weighing the patch by
//! its stock alone sat at a defended cap for life. Hand-built inputs, every number read from
//! the config the case sets: no default, ratio or population is asserted.
//!
//! - A hungry capgnawer holding still at a cap whose defence takes all but a sliver of each
//!   bite gives the patch up after its least stay.
//! - At the same cap undefended it is not pushed off.
//! - With the weight 0 (the stock-only offer) it is not pushed off the defended cap either:
//!   the defence in the offer is what moves it.

use super::predation_fixture::*;
use crate::{Fauna, FaunaConfig, Food, Founder, StartingStores, Steer};
use cubarium_voxel::World;
use cubarium_voxel_flora::{Command as FloraCommand, FaceLayer, Flora, FloraConfig, Site, Species};

const GNAWER: Founder = Founder::Capgnawer;

fn config(weight: f64) -> FaunaConfig {
    let mut c = FaunaConfig::default();
    c.founders[GNAWER.index()].senses.live = false;
    let t = &mut c.teachers;
    t.give_up_fraction = 0.5;
    t.give_up_min_s = 1.0;
    t.give_up_window_s = 0.25;
    t.give_up_shun_s = 30.0;
    t.give_up_defence_weight = weight;
    c
}

fn ticks(s: f64) -> u64 {
    cubarium_voxel::ticks_at_least_one(s)
}

/// A hungry adult capgnawer on its heuristic beside a full-grown glowcap, its mouth over the
/// cap from the next column (not the fungus's own face, where a bite tops up from the
/// mycelium), and the glowcap's site.
fn beside_a_cap(cfg: FaunaConfig) -> (Fauna, World, Flora, u64, Site) {
    let world = clock_off(53);
    let mut flora = Flora::new(FloraConfig::default());
    let wood = flora.config().species(Species::Glowcap).wood_max;
    let (gx, gz) = (8i64, 6u32);
    assert!(flora.apply(&world, FloraCommand::Seed { x: gx, z: gz, species: Species::Glowcap, wood }));
    let cap = Site { x: gx as u32, y: SURFACE_Y, z: gz };
    assert!(flora.view().fungus_at(cap).expect("a glowcap").foliage > 0.0, "fixture: caps");
    let mut fauna = Fauna::new(cfg);
    let s = introduce(&mut fauna, &world, GNAWER, StartingStores { body: 1.0, reserve: 0.3 });
    // Facing east from the column west of the glowcap: step the body east until its mouth
    // reaches the cap while it still stands on the next column.
    let mut placed = false;
    for k in 0..40 {
        let x_m = (gx as f64 - 1.0) * VOXEL_M + 0.02 * f64::from(k);
        place(&mut fauna, s, x_m, (f64::from(gz) + 0.5) * VOXEL_M, EAST);
        let a = animal(&fauna, s);
        if a.site == cap {
            break;
        }
        let shape = crate::body_of(fauna.config(), &a).expect("a body");
        let cols = crate::body::mouth_columns(&world.view(), &a.pose, &shape);
        let meal = crate::body::mouth_meal(&flora.view(), &world.view(), &cols, a.site.y, &shape, crate::Diet::only(Food::CapTissue));
        if matches!(meal, Some((crate::body::Meal::Stand { root, .. }, _, _)) if root == cap) {
            placed = true;
            break;
        }
    }
    assert!(placed, "fixture: no placement beside the glowcap reaches its cap");
    animal_mut(&mut fauna, s).eating = true;
    let teachers = fauna.config.teachers;
    fauna.controllers.set(s, crate::controller::heuristic(GNAWER, teachers));
    (fauna, world, flora, s, cap)
}

/// Raise the cap's induced defence through the plant layer's own bites (each that takes
/// anything moves it `defence_per_bite` of the way to 1) until a bite there yields under a
/// quarter of the give-up line: `(1 − d) · offer < give_up_fraction / 4`, the offer the
/// body's own gut makes of the undefended stock.
fn defend(fauna: &Fauna, flora: &mut Flora, s: u64, cap: Site) -> f64 {
    let a = animal(fauna, s);
    let phys = fauna.config.founder(GNAWER);
    let period = GNAWER.manifest().controller_period_s;
    let stock = flora.view().edible_foliage(flora.view().fungus_at(cap).unwrap());
    let full = super::forage::offer(&a, phys, Food::CapTissue, period, 1.0, stock);
    let line = 0.25 * fauna.config.teachers.give_up_fraction;
    assert!(full > 2.0 * fauna.config.teachers.give_up_fraction, "fixture: the undefended cap is rich ({full})");
    let tiny = 1e-6 * stock;
    let mut d = flora.view().fungus_at(cap).unwrap().defence;
    let mut n = 0;
    while (1.0 - d) * full >= line {
        flora.take_foliage_of(cap, FaceLayer::Fungus, tiny, &(i64::MIN..=i64::MAX)).expect("a bite of the cap");
        d = flora.view().fungus_at(cap).unwrap().defence;
        n += 1;
        assert!(n < 1_000_000, "the defence does not rise");
    }
    d
}

/// Steps `span` ticks; the tick of the first sample the give-up layer walked the body off.
fn first_leave(fauna: &mut Fauna, world: &World, flora: &mut Flora, s: u64, span: u64) -> Option<u64> {
    let mut first = None;
    for t in 0..span {
        fauna.step_with(world, flora, 1);
        if first.is_none() && fauna.steer_of(s) == Some(Steer::Leave) {
            first = Some(t + 1);
        }
    }
    first
}

#[test]
fn a_forager_leaves_a_cap_that_defends_itself_and_keeps_one_that_does_not() {
    let probe = |weight: f64, defended: bool| -> (Option<u64>, u64, FaunaConfig) {
        let cfg = config(weight);
        let (mut fauna, world, mut flora, s, cap) = beside_a_cap(cfg.clone());
        if defended {
            defend(&fauna, &mut flora, s, cap);
        }
        let period = GNAWER.manifest().cadence_ticks();
        for _ in 0..(3 * period) {
            fauna.step_with(&world, &mut flora, 1);
        }
        // The precondition: it tastes the cap as food worth stopping for, and holds still.
        let held = animal(&fauna, s).founder_state.held;
        assert_eq!(held.feed, 1.0, "weight {weight} defended {defended}: it feeds at the cap: {held:?}");
        assert_eq!(held.forward, cfg.teachers.forage_stay_forward, "and holds still on it");
        let tc = cfg.teachers;
        let span = ticks(tc.give_up_min_s) + ticks(8.0 * tc.give_up_window_s) + 4 * period;
        let left = first_leave(&mut fauna, &world, &mut flora, s, span).map(|t| t + 3 * period);
        assert_closes(&fauna, "after the stay");
        (left, fauna.forage_tally()[GNAWER.index()].give_ups, cfg)
    };

    let (left, give_ups, cfg) = probe(1.0, true);
    let left = left.expect("it gave the defended cap up");
    assert!(left >= ticks(cfg.teachers.give_up_min_s), "not before its least stay: tick {left}");
    assert!(give_ups >= 1);

    let (left, give_ups, _) = probe(1.0, false);
    assert_eq!(left, None, "the undefended cap is kept");
    assert_eq!(give_ups, 0);

    let (left, give_ups, _) = probe(0.0, true);
    assert_eq!(left, None, "weight 0: the stock-only offer keeps the defended cap");
    assert_eq!(give_ups, 0);
}

// ============================================================================ independent pass

/// **Independent test pass** (written from the spec, not the implementation): one bite at a
/// time through `act::founder_feed`, its offer read back through the giving-up layer
/// (`forage::leave` sampling one interval into the forage tally). Each case's arms are built
/// from the same deterministic fixture and differ only in `give_up_defence_weight`, so their
/// stands, stocks and defences before the bite are identical (asserted) and the weight is the
/// only thing that can move the offer.
///
/// The spec's law: the offer of a bite at a stand with induced defence `d` is
/// `(1 − w·d)` of the stock-only offer; except a cap bite topped up from the fungus's
/// undefended mycelium, which does not count `d`. Every defence level, weight and give-up line
/// is the case's own; no shipped number is asserted.
mod offer_scaling {
    use super::super::act::founder_feed;
    use super::super::predation_fixture::{animal, SURFACE_Y, VOXEL_M};
    use crate::controller::Actions;
    use crate::{Command, Fauna, FaunaConfig, Food, Founder, StartingStores};
    use cubarium_voxel::weather::{DayClock, DayMode};
    use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
    use cubarium_voxel_flora::{Command as FloraCommand, FaceLayer, Flora, FloraConfig, Site, Species, Stand};

    const GNAWER: Founder = Founder::Capgnawer;
    const FG: Founder = Founder::Browser;
    const LS: Founder = Founder::Loftstrider;
    const EAST: f64 = std::f64::consts::FRAC_PI_2;
    const ALL: std::ops::RangeInclusive<i64> = i64::MIN..=i64::MAX;
    /// The case's defence rise per bite (no decay), so the fixture reaches each level in a
    /// few dozen bites.
    const RISE: f64 = 0.2;
    const WEIGHTS: [f64; 3] = [0.0, 0.25, 1.0];
    const LEVELS: [f64; 4] = [0.0, 0.3, 0.6, 0.9];

    /// Watered soil at `y = 1..=2`, the support face `y = 2`, day clock off.
    fn world() -> World {
        let c = VoxelConfig {
            width: 40,
            height: 64,
            depth: 16,
            voxel_m: VOXEL_M,
            seed: 7,
            day: DayClock { mode: DayMode::Off, ..DayClock::default() },
            ..VoxelConfig::default()
        };
        let mut w = World::empty(c);
        let c = w.config().clone();
        let m = cubarium_voxel::Materials::DEFAULT;
        let cap = m.pore_capacity(Material::Soil) * c.voxel_volume();
        let fc = m.field_capacity(Material::Soil);
        for z in 0..c.depth {
            for x in 0..i64::from(c.width) {
                for y in 1..=SURFACE_Y {
                    w.apply(WorldCommand::AddWater { x, y, z, volume_m3: fc * cap });
                    w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
                }
            }
        }
        w
    }

    fn flora() -> Flora {
        let mut c = FloraConfig::default();
        c.vaulttree.fruit_per_s = 0.0;
        c.vaulttree.fruit_cap = 0.0;
        for sp in Species::ALL {
            c.species_mut(sp).defence_per_bite = RISE;
            c.species_mut(sp).defence_half_life_s = 0.0;
        }
        Flora::new(c)
    }

    fn config(weight: f64) -> FaunaConfig {
        let mut c = FaunaConfig::default();
        // The fixture's one stand feeds a loftstrider at the common mass scale (as LS-BROWSE).
        let k = crate::COMMON_MASS_SCALE / c.founders[LS.index()].mass_scale;
        c.founders[LS.index()].scale_mass(k);
        for f in Founder::ALL {
            c.founders[f.index()].senses.live = false;
        }
        c.teachers.give_up_defence_weight = weight;
        c
    }

    fn seed(flora: &mut Flora, world: &World, species: Species, x: i64, z: u32) {
        let wood = flora.config().species(species).wood_max;
        assert!(flora.apply(world, FloraCommand::Seed { x, z, species, wood }), "fixture: seed {species:?}");
    }

    fn body(fauna: &mut Fauna, world: &World, founder: Founder, x: i64, z: u32) -> u64 {
        let stores = StartingStores { body: 1.0, reserve: 0.0 };
        assert!(fauna.apply(world, Command::IntroduceFounder { x, z, founder, stores, heading_rad: EAST }));
        let id = fauna.animals().last().expect("introduced").id;
        fauna.body_mut(id).eating = true;
        id
    }

    fn index(fauna: &Fauna, id: u64) -> usize {
        fauna.animals().iter().position(|a| a.id == id).expect("alive")
    }

    /// The meal at body `id`'s mouth, as the bite resolves it: `(meal, stock)`.
    fn meal(fauna: &Fauna, world: &World, flora: &Flora, id: u64) -> Option<(crate::body::Meal, f64)> {
        let a = animal(fauna, id);
        let shape = crate::body_of(fauna.config(), &a)?;
        let phys = fauna.config().founder(a.founder?);
        let view = world.view();
        let cols = crate::body::mouth_columns(&view, &a.pose, &shape);
        crate::body::mouth_meal_worth(&flora.view(), &[], &view, &cols, a.site.y, &shape, phys.eating_diet(), &phys.mouth_weigh(), None)
            .map(|(m, s, _)| (m, s))
    }

    fn stand(flora: &Flora, root: Site, layer: FaceLayer) -> Stand {
        *flora.view().stand_in(root, layer).expect("the stand")
    }

    /// Raise the stand's defence with the plant layer's own tiny bites until it reaches
    /// `target` (0: untouched): the defence it ends at.
    fn defend(flora: &mut Flora, root: Site, layer: FaceLayer, target: f64) -> f64 {
        let tiny = 1e-7 * flora.view().edible_foliage(&stand(flora, root, layer));
        let mut n = 0;
        while stand(flora, root, layer).defence < target {
            flora.take_foliage_of(root, layer, tiny, &ALL).expect("fixture: a defending bite");
            n += 1;
            assert!(n < 10_000, "fixture: the defence does not rise");
        }
        stand(flora, root, layer).defence
    }

    /// A stay opened, one bite, the interval sampled: that bite's offer (the tally's one
    /// new sample).
    fn one_bite(fauna: &mut Fauna, world: &World, flora: &mut Flora, id: u64) -> f64 {
        let i = index(fauna, id);
        let a = animal(fauna, id);
        let f = a.founder.expect("a founder");
        let stop = Actions { forward: fauna.config.teachers.forage_stay_forward, turn: 0.0, feed: 1.0 };
        let ring = world.config().wrap_m();
        fauna.body_mut(id).founder_state.held = stop;
        assert!(crate::step::forage::leave(fauna, i, stop, ring).is_none(), "opening the stay");
        let before = fauna.forage_tally()[f.index()];
        let manifest = fauna.config.manifest(f);
        let phys = *fauna.config.founder(f);
        let geometry = crate::body_of(fauna.config(), &a).expect("a body");
        let fed = fauna.lane(|cx| founder_feed(cx, i, &world.view(), flora, &manifest, &geometry, &phys, 1.0));
        assert!(fed, "fixture: the bite takes something");
        assert!(crate::step::forage::leave(fauna, i, stop, ring).is_none(), "no give-up inside the least stay");
        let after = fauna.forage_tally()[f.index()];
        assert_eq!(after.offer_samples, before.offer_samples + 1, "one sampled interval");
        after.offer_sum - before.offer_sum
    }

    /// What one arm saw before and at its bite.
    #[derive(Clone, Copy, Debug)]
    struct Arm {
        defence: f64,
        stock: f64,
        offer: f64,
        mycelium: f64,
    }

    /// Lineage `founder` at a stand of `species` (seeded at `(sx, 8)`, the body at
    /// `(bx, 8)` facing east), the stand's defence raised to `level`, one bite under
    /// `weight`.
    fn plant_arm(founder: Founder, species: Species, sx: i64, bx: i64, level: f64, weight: f64) -> Option<Arm> {
        let world = world();
        let mut flora = flora();
        seed(&mut flora, &world, species, sx, 8);
        let mut fauna = Fauna::new(config(weight));
        let id = body(&mut fauna, &world, founder, bx, 8);
        let (crate::body::Meal::Stand { root, place, food: Food::Foliage }, _) = meal(&fauna, &world, &flora, id)? else {
            return None;
        };
        let defence = defend(&mut flora, root, place, level);
        let (_, stock) = meal(&fauna, &world, &flora, id)?;
        let offer = one_bite(&mut fauna, &world, &mut flora, id);
        Some(Arm { defence, stock, offer, mycelium: 0.0 })
    }

    /// A capgnawer on a full glowcap's own site (the cap at its mouth), the cap's defence
    /// raised to `level`; with `remnant`, the edible caps then cropped to that share of a
    /// bite's worth so the bite finishes them and tops up from the mycelium.
    fn cap_arm(level: f64, weight: f64, remnant: Option<f64>) -> Arm {
        let world = world();
        let mut flora = flora();
        let mut fauna = Fauna::new(config(weight));
        let id = body(&mut fauna, &world, GNAWER, 8, 6);
        let at = animal(&fauna, id).site;
        seed(&mut flora, &world, Species::Glowcap, i64::from(at.x), at.z);
        let cap = Site { y: at.y, ..at };
        let (m, _) = meal(&fauna, &world, &flora, id).expect("fixture: a meal at the cap");
        assert!(
            matches!(m, crate::body::Meal::Stand { root, food: Food::CapTissue, .. } if root == cap),
            "fixture: the cap on the body's own site is at its mouth: {m:?}"
        );
        let defence = defend(&mut flora, cap, FaceLayer::Fungus, level);
        if let Some(share) = remnant {
            let d = stand(&flora, cap, FaceLayer::Fungus).defence;
            let e = flora.view().edible_foliage(&stand(&flora, cap, FaceLayer::Fungus));
            let left = share * e;
            flora.take_foliage_of(cap, FaceLayer::Fungus, (e - left) / (1.0 - d), &ALL).expect("fixture: crop the caps");
            let s = stand(&flora, cap, FaceLayer::Fungus);
            assert!(flora.view().edible_foliage(&s) > 0.0, "fixture: a remnant of caps is left");
        }
        let defence = if remnant.is_some() { stand(&flora, cap, FaceLayer::Fungus).defence } else { defence };
        let (m, stock) = meal(&fauna, &world, &flora, id).expect("fixture: still a meal");
        assert!(matches!(m, crate::body::Meal::Stand { .. }), "fixture: still the cap stand: {m:?}");
        let before = fauna.ledger.eaten_mycelium_by_founder[GNAWER.index()];
        let offer = one_bite(&mut fauna, &world, &mut flora, id);
        let mycelium = fauna.ledger.eaten_mycelium_by_founder[GNAWER.index()] - before;
        Arm { defence, stock, offer, mycelium }
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() <= 1e-12 * a.abs().max(b.abs()).max(1e-300)
    }

    /// Checks one level's arms (`WEIGHTS` order) against the law: the same stand state in
    /// every arm, and each offer `(1 − w·d)` of the weight-0 offer. Returns the weight-1
    /// arm's share of the weight-0 offer.
    fn law(what: &str, arms: &[Arm]) -> f64 {
        let base = arms[0];
        assert!(base.offer > 0.0, "{what}: the stock-only offer is positive: {base:?}");
        for (w, a) in WEIGHTS.iter().zip(arms) {
            assert_eq!((a.defence, a.stock), (base.defence, base.stock), "{what}: arms differ before the bite");
            let want = (1.0 - w * base.defence) * base.offer;
            assert!(
                close(a.offer, want),
                "{what}: weight {w} at defence {:.4}: offer {} != (1 - w d) x stock-only {} = {want}",
                base.defence,
                a.offer,
                base.offer
            );
        }
        arms[2].offer / base.offer
    }

    /// **The offer at a defended cap is `(1 − w·d)` of the stock-only offer, and weight 0 is
    /// the stock-only offer itself.** A capgnawer at a glowcap whose caps outlast the bite
    /// (no mycelium top-up), at defences 0 to ~0.9 and weights 0, 0.25, 1. Higher defence
    /// never reads better.
    /// Catches: the weight inverted (`1 − (1−w)·d`) or ignored, the factor put on the gut's
    /// bite instead of the offer, the defence counted at weight 0, the cap exception taken on
    /// the fungus's own face whether or not the bite reaches the mycelium.
    #[test]
    fn a_defended_cap_offers_one_minus_weight_times_defence_of_its_stock_offer() {
        let mut shares = Vec::new();
        for level in LEVELS {
            let arms: Vec<Arm> = WEIGHTS.iter().map(|&w| cap_arm(level, w, None)).collect();
            assert!(arms.iter().all(|a| a.mycelium == 0.0), "fixture: no top-up while caps remain: {arms:?}");
            let share = law(&format!("cap level {level}"), &arms);
            // Weight 0 is the old rule: the stock-only offer of this mouth at this stock.
            let cfg = config(0.0);
            let mut fauna = Fauna::new(cfg.clone());
            let id = body(&mut fauna, &world(), GNAWER, 8, 6);
            let a = animal(&fauna, id);
            let stock_only = crate::step::forage::offer(&a, cfg.founder(GNAWER), Food::CapTissue, GNAWER.manifest().controller_period_s, 1.0, arms[0].stock);
            assert!(close(arms[0].offer, stock_only), "level {level}: weight 0 offer {} != stock-only {stock_only}", arms[0].offer);
            shares.push((arms[0].defence, share));
        }
        assert_eq!(shares[0], (0.0, 1.0), "an undefended cap reads at its stock");
        assert!(shares.last().unwrap().0 > 0.85, "fixture: the top level is high: {shares:?}");
        for p in shares.windows(2) {
            assert!(p[1].0 > p[0].0 && p[1].1 < p[0].1, "higher defence must read poorer: {shares:?}");
        }
    }

    /// **A cap bite that finishes the caps and tops up from the undefended mycelium does not
    /// count the defence** (the spec's exception): a capgnawer at a cap defended to ~0.9 whose
    /// edible caps are a sliver of one bite. The bite is checked to reach the mycelium; its
    /// offer is then the same at every weight.
    /// Catches: the exception missing, so the forager reads a place that feeds it fully as
    /// defended.
    #[test]
    fn a_cap_bite_topped_up_from_mycelium_does_not_count_the_defence() {
        let arms: Vec<Arm> = WEIGHTS.iter().map(|&w| cap_arm(0.9, w, Some(1e-6))).collect();
        assert!(arms[0].defence > 0.85, "fixture: a defended cap: {arms:?}");
        assert!(arms.iter().all(|a| a.mycelium > 0.0), "fixture: the bite reaches the mycelium: {arms:?}");
        for (w, a) in WEIGHTS.iter().zip(&arms) {
            assert_eq!((a.defence, a.stock), (arms[0].defence, arms[0].stock));
            assert!(
                close(a.offer, arms[0].offer),
                "weight {w}: a topped-up cap bite's offer {} counted the defence {:.4} (weight 0: {})",
                a.offer,
                a.defence,
                arms[0].offer
            );
        }
    }

    /// **Every grazing lineage's offer counts the defence, with no cap exception at a plant
    /// stand**: a frondgrazer and a loftstrider at a foliage stand defended to each level obey
    /// the same `(1 − w·d)` law, and higher defence reads poorer.
    /// Catches: the scaling keyed to the capgnawer or to cap tissue alone; the mycelium
    /// exception applied to a stand that has no mycelium.
    #[test]
    fn frondgrazer_and_loftstrider_offers_count_their_stands_defence() {
        // The frondgrazer's stand: the first of these its mouth reaches from the next column.
        let fg_species = [Species::Bloomcrown, Species::Umbrellafrond, Species::Springturf, Species::Vaulttree]
            .into_iter()
            .find(|&sp| plant_arm(FG, sp, 20, 19, 0.0, 0.0).is_some())
            .expect("fixture: a stand a frondgrazer's mouth reaches");
        for (founder, species, sx, bx) in [(FG, fg_species, 20, 19), (LS, Species::Vaulttree, 20, 16)] {
            let mut shares = Vec::new();
            for level in LEVELS {
                let arms: Vec<Arm> = WEIGHTS
                    .iter()
                    .map(|&w| plant_arm(founder, species, sx, bx, level, w).expect("fixture: the mouth reaches the stand"))
                    .collect();
                let share = law(&format!("{} at {species:?} level {level}", founder.name()), &arms);
                shares.push((arms[0].defence, share));
            }
            assert!(shares.last().unwrap().0 > 0.85, "fixture: the top level is high: {shares:?}");
            for p in shares.windows(2) {
                assert!(p[1].1 < p[0].1, "{}: higher defence must read poorer: {shares:?}", founder.name());
            }
        }
    }

    /// **A defended stand is given up after the least stay, never before; at weight 0 it is
    /// kept.** A frondgrazer at a stand defended to ~0.9 with a give-up line halfway down its
    /// stock-only offer (so the defended offer is far under it and the stock-only offer far
    /// over it, whatever the body's temperament), the window 0 so each interval's offer is
    /// the rate. One bite per interval, the clock set by hand.
    /// Catches: the least stay bypassed for a stand whose offer the defence sank; the weight-0
    /// arm still pushed off by the defence.
    #[test]
    fn a_defended_stand_is_left_only_after_the_least_stay_and_kept_at_weight_zero() {
        let species = [Species::Bloomcrown, Species::Umbrellafrond, Species::Springturf, Species::Vaulttree]
            .into_iter()
            .find(|&sp| plant_arm(FG, sp, 20, 19, 0.0, 0.0).is_some())
            .expect("fixture: a stand a frondgrazer's mouth reaches");
        let full = plant_arm(FG, species, 20, 19, 0.9, 0.0).expect("probe").offer;
        for weight in [1.0, 0.0] {
            let mut cfg = config(weight);
            cfg.founders[FG.index()].give_up_fraction = None;
            cfg.founders[FG.index()].give_up_vs_memory = 0.0;
            let t = &mut cfg.teachers;
            t.give_up_fraction = 0.5 * full;
            t.give_up_min_s = 1.0;
            t.give_up_window_s = 0.0;
            let tc = cfg.teachers;
            let world = world();
            let mut flora = flora();
            seed(&mut flora, &world, species, 20, 8);
            let mut fauna = Fauna::new(cfg);
            let id = body(&mut fauna, &world, FG, 19, 8);
            let (crate::body::Meal::Stand { root, place, .. }, _) = meal(&fauna, &world, &flora, id).expect("the stand") else {
                panic!("fixture: a stand meal");
            };
            assert!(defend(&mut flora, root, place, 0.9) > 0.85);
            let i = index(&fauna, id);
            let a = animal(&fauna, id);
            let stop = Actions { forward: tc.forage_stay_forward, turn: 0.0, feed: 1.0 };
            let ring = world.config().wrap_m();
            let manifest = fauna.config.manifest(FG);
            let phys = *fauna.config.founder(FG);
            let geometry = crate::body_of(fauna.config(), &a).expect("a body");
            let start = 1_000;
            fauna.tick = start;
            fauna.body_mut(id).founder_state.held = stop;
            assert!(crate::step::forage::leave(&mut fauna, i, stop, ring).is_none(), "opening the stay");
            let least = cubarium_voxel::ticks_at_least_one(tc.give_up_min_s);
            let mut outcome = Vec::new();
            for dt in [1, least - 1, least + 1] {
                fauna.tick = start + dt;
                fauna.body_mut(id).founder_state.held = stop;
                assert!(fauna.lane(|cx| founder_feed(cx, i, &world.view(), &mut flora, &manifest, &geometry, &phys, 1.0)));
                outcome.push(crate::step::forage::leave(&mut fauna, i, stop, ring).is_some());
            }
            let tally = fauna.forage_tally()[FG.index()];
            if weight > 0.0 {
                assert!(tally.offer_low >= 1, "the defended offer is under the line from the first interval: {tally:?}");
                assert_eq!(outcome, [false, false, true], "weight {weight}: kept inside the least stay, then given up");
                assert_eq!(tally.give_ups, 1);
            } else {
                assert_eq!(outcome, [false, false, false], "weight 0: the stock-only offer keeps the stand");
                assert_eq!(tally.give_ups, 0);
            }
        }
    }

    /// **The knob is a config field with a serde default that agrees with `Default`, and a
    /// registry row that takes a fraction and refuses what is not one.**
    /// Catches: a serde default that differs from the `Default` impl (an old save would read
    /// another weight), a missing or misnamed row, an unbounded range.
    #[test]
    fn the_defence_weight_knob_has_a_serde_default_and_a_fraction_row() {
        let c = FaunaConfig::default();
        let mut v = serde_json::to_value(&c).expect("serializes");
        assert!(v["teachers"].as_object_mut().unwrap().remove("give_up_defence_weight").is_some(), "the field is serialized");
        let back: FaunaConfig = serde_json::from_value(v).expect("deserializes without the key");
        assert_eq!(back.teachers.give_up_defence_weight, c.teachers.give_up_defence_weight);
        let path = "fauna.teachers.give_up_defence_weight";
        let reg = crate::registry();
        assert_eq!(reg.get(&c, path).expect("a row").as_float(), Some(c.teachers.give_up_defence_weight));
        let mut m = c.clone();
        reg.set(&mut m, path, cubarium_voxel::registry::toml::Value::Float(0.25)).expect("a fraction is accepted");
        assert_eq!(m.teachers.give_up_defence_weight, 0.25);
        for bad in [-0.1, 1.5] {
            let mut m = c.clone();
            assert!(reg.set(&mut m, path, cubarium_voxel::registry::toml::Value::Float(bad)).is_err(), "{bad} is not a fraction");
        }
    }
}

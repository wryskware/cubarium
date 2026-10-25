//! **BLOOMCROWN-FRUIT** (Wrysk 2026-10-22, "yeah 1 is most like what i imagined"): the
//! bloomcrown's crop — rest, flower, set by the visits, swell, ripe, fall — read through
//! [`Stand::crop_look`], the nectar trickle between flowerings
//! ([`SpeciesConfig::nectar_between_share`]) and a fallen crop sowing its seed
//! ([`SpeciesConfig::fruit_fall_seed_share`]).
//!
//! Every fixture sets its own crop numbers (short, explicit) on the bloomcrown, so retuning
//! the shipped ones never breaks a test. The plain is held at noon and never stepped: the
//! light is constant and the stand drinks nothing.

use cubarium_voxel::weather::DayClock;
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::{Command, CropPhase, CropStage, DT, Flora, FloraConfig, Site, Species, Stand};

const CAP: f64 = 0.05;
const FLOWER_S: f64 = 30.0;
const DROP_S: f64 = 300.0;
const REST_S: f64 = 100.0;
const FLOOR: f64 = 0.2;
const VISITS_FULL: f64 = 3.0;
const NECTAR_CAP: f64 = 0.01;

fn ticks(seconds: f64) -> usize {
    (seconds / DT).round() as usize
}

/// A 0.25 m soil plain at field capacity, held at noon.
fn plain() -> World {
    let (width, depth) = (12, 8);
    let mut w = World::empty(VoxelConfig {
        width,
        height: 10,
        depth,
        voxel_m: 0.25,
        seed: 23,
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

/// The bloomcrown's crop on explicit, short numbers; `tune` sets the rest.
fn config(tune: impl Fn(&mut FloraConfig)) -> FloraConfig {
    let mut c = FloraConfig::default();
    let b = &mut c.bloomcrown;
    b.transpiration_m3_per_s = 0.0;
    b.propagule_rate = 0.0;
    b.fruit_per_s = 1e-3;
    b.fruit_cap = CAP;
    b.fruit_drop_s = DROP_S;
    b.fruit_rest_s = REST_S;
    b.flower_s = FLOWER_S;
    b.fruit_cost = 2.0;
    b.pollination_floor = FLOOR;
    b.pollination_visits = VISITS_FULL;
    b.fruit_mineral_fraction = 0.01;
    b.nectar_per_s = 1e-3;
    b.nectar_cap = NECTAR_CAP;
    b.nectar_between_share = 0.0;
    b.fruit_fall_seed_share = 0.0;
    tune(&mut c);
    c
}

/// One full-grown bloomcrown at (5, 3): its site.
fn grown(flora: &mut Flora, w: &World) -> Site {
    let wood = flora.config().bloomcrown.wood_max;
    assert!(flora.apply(w, Command::Seed { x: 5, z: 3, species: Species::Bloomcrown, wood }));
    Site { x: 5, y: 2, z: 3 }
}

fn stand(flora: &Flora, site: Site) -> Stand {
    flora.view().stand_at(site).expect("the bloomcrown lives").clone()
}

fn look(flora: &Flora, site: Site) -> cubarium_voxel_flora::CropLook {
    stand(flora, site).crop_look(&flora.config().bloomcrown)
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

/// **The stage machine.** Unvisited, a grown bloomcrown goes Bare → Flower → Swelling →
/// Ripe → Spent → (a tick of Bare) → Flower: the flowers stand open `flower_s`, nectar only while they do (no
/// trickle), the crop sets at the floor's share of the cap, it falls `fruit_drop_s` after the
/// set, and the stand rests before it flowers again.
#[test]
fn a_bloomcrown_crop_flowers_sets_swells_ripens_falls_and_rests() {
    let mut w = plain();
    let mut flora = Flora::new(config(|_| {}));
    let site = grown(&mut flora, &w);
    let mut seen = vec![look(&flora, site).stage];
    let mut entered = vec![0usize];
    let mut ripe_fill = None;
    for t in 1..=ticks(DROP_S + FLOWER_S + 40.0 * REST_S) {
        flora.step(&mut w);
        let st = stand(&flora, site);
        let l = st.crop_look(&flora.config().bloomcrown);
        if st.crop.phase != CropPhase::Flower {
            assert_eq!(st.nectar, 0.0, "tick {t} ({:?}): no nectar out of flower with no trickle", l.stage);
        }
        if l.stage == CropStage::Ripe && ripe_fill.is_none() {
            ripe_fill = Some((l.fill, l.set));
        }
        if *seen.last().unwrap() != l.stage {
            seen.push(l.stage);
            entered.push(t);
            if seen.len() == 7 {
                break;
            }
        }
    }
    use CropStage::*;
    // The tick a rest runs out the stand is idle and rested (Bare) and opens on the next.
    assert_eq!(seen, vec![Bare, Flower, Swelling, Ripe, Spent, Bare, Flower], "the stages, in order");
    assert!(entered[6] - entered[5] <= 2, "Bare between a rest and the flowers lasts a plant tick: {} ticks", entered[6] - entered[5]);
    let secs = |a: usize, b: usize| (entered[b] - entered[a]) as f64 * DT;
    assert!((secs(1, 2) - FLOWER_S).abs() <= 2.0 * DT, "in flower {} s, flower_s {FLOWER_S}", secs(1, 2));
    assert!((secs(2, 4) - DROP_S).abs() <= 2.0 * DT, "set to fall {} s, fruit_drop_s {DROP_S}", secs(2, 4));
    let (fill, set) = ripe_fill.expect("it ripened");
    assert!((set - FLOOR).abs() <= 1e-9, "an unvisited flowering sets the floor's share of the cap: {set}");
    assert!((fill - set).abs() <= 1e-9, "ripe: the whole set hangs: {fill} of {set}");
    closes(&flora, "after a crop");
}

/// **The visits set the crop**: a flowering visited `v` times sets `cap · (floor + (1 −
/// floor) · min(1, v / 3))` — with floor 0.2: 0.2, 7/15, 11/15, 1 and 1 for 0, 1, 2, 3 and 5
/// visits — and books the set to the bloomcrown's own lines; a visit out of flower counts
/// nothing.
#[test]
fn the_visits_to_a_flowering_set_the_crop_from_the_floor_to_full() {
    for (v, share) in [(0u32, 0.2), (1, 7.0 / 15.0), (2, 11.0 / 15.0), (3, 1.0), (5, 1.0)] {
        let mut w = plain();
        let mut flora = Flora::new(config(|_| {}));
        let site = grown(&mut flora, &w);
        flora.step(&mut w);
        assert_eq!(stand(&flora, site).crop.phase, CropPhase::Flower, "fixture: in flower");
        for _ in 0..v {
            assert!(flora.visit_stand(site), "a visit to an open flower counts");
        }
        let mut k = 0;
        while stand(&flora, site).crop.phase == CropPhase::Flower {
            flora.step(&mut w);
            k += 1;
            assert!(k <= ticks(FLOWER_S) + 2, "the flowers close");
        }
        let l = look(&flora, site);
        assert!((l.set - share).abs() <= 1e-9, "{v} visits: the set is {} of the cap, want {share}", l.set);
        let i = Species::Bloomcrown.index();
        let led = &flora.view().ledger;
        let visited = usize::from(v > 0);
        assert_eq!(led.crops_set_by[i][visited], 1, "{v} visits: one crop booked {}", if v > 0 { "visited" } else { "unvisited" });
        assert_eq!(led.crops_set_by[i][1 - visited], 0);
        assert!((led.fruit_set_by[i][visited] - share * CAP).abs() <= 1e-12, "{v} visits: the set booked");
        let before = stand(&flora, site).crop.visits;
        assert!(!flora.visit_stand(site), "a visit to a crop that has set counts nothing");
        assert_eq!(stand(&flora, site).crop.visits, before);
    }
}

/// **The nectar trickle between flowerings**: with `nectar_between_share` s, a crop that has
/// set fills to s of the nectar cap and never past it; with 0 it holds none.
#[test]
fn between_flowerings_the_trickle_holds_its_share_of_the_cap() {
    for s in [0.0, 0.25] {
        let mut w = plain();
        let mut flora = Flora::new(config(|c| c.bloomcrown.nectar_between_share = s));
        let site = grown(&mut flora, &w);
        let mut k = 0;
        while stand(&flora, site).crop.phase != CropPhase::Fruit {
            flora.step(&mut w);
            k += 1;
            assert!(k <= ticks(FLOWER_S) + 2, "the crop sets");
        }
        let mut most: f64 = 0.0;
        for _ in 0..ticks(0.5 * DROP_S) {
            flora.step(&mut w);
            let st = stand(&flora, site);
            assert_eq!(st.crop.phase, CropPhase::Fruit, "fixture: still in fruit");
            most = most.max(st.nectar);
        }
        let want = s * NECTAR_CAP;
        assert!(most <= want + 1e-15, "share {s}: never past {want}: {most}");
        assert!((most - want).abs() <= 1e-12, "share {s}: it fills to {want}: {most}");
        assert!(!flora.visit_stand(site), "share {s}: a sip between flowerings is no visit");
        closes(&flora, "the trickle");
    }
}

/// **A fallen crop sows its seed**: on the tick an uneaten crop falls, the bank of the
/// stand's own site gains `fruit_fall_seed_share` of the fallen fruit as bloomcrown seed, the
/// ledger books it sown, and the books close; with share 0 no seed comes of it.
#[test]
fn a_fallen_crop_sows_its_seed_share_where_it_falls() {
    for share in [0.0, 0.1] {
        let mut w = plain();
        let mut flora = Flora::new(config(|c| c.bloomcrown.fruit_fall_seed_share = share));
        let site = grown(&mut flora, &w);
        let seed = |f: &Flora| f.view().ground_at(site).map_or(0.0, |g| g.seed_organic(Species::Bloomcrown));
        let i = Species::Bloomcrown.index();
        let mut k = 0;
        loop {
            let (bank, fell) = (seed(&flora), flora.view().ledger.fruit_fell[i]);
            let hanging = stand(&flora, site).fruit;
            flora.step(&mut w);
            k += 1;
            assert!(k <= ticks(FLOWER_S + DROP_S) + 4, "the crop falls");
            let fell_now = flora.view().ledger.fruit_fell[i] - fell;
            if fell_now > 0.0 {
                assert!((fell_now - hanging).abs() <= 1e-12, "the whole hanging crop fell: {fell_now} of {hanging}");
                let sown = seed(&flora) - bank;
                assert!((sown - share * fell_now).abs() <= 1e-12, "share {share}: {sown} sown of {fell_now} fallen");
                let led = &flora.view().ledger;
                assert!((led.fruit_sown[i] - share * led.fruit_fell[i]).abs() <= 1e-12, "share {share}: the ledger books it sown");
                break;
            }
        }
        closes(&flora, "after the fall");
    }
}

//! Independent examples from Wrysk's 2026-10-27 requirement, not the LJ-QUEST tests.
//! Phase tests isolate the gates and clocks; ordinary ticks exercise walking and pools.

use crate::step::{births, maintenance};
use crate::{Attachment, Clutch, Dormancy, Fauna, FaunaConfig, Founder, Pose};
use cubarium_voxel::{World, fixture};
use cubarium_voxel_flora::{Flora, FloraConfig, Site, Taken};

const START: u64 = 100;
const EGG: Site = Site { x: 8, y: 0, z: 8 };

fn knobs() -> FaunaConfig {
    let mut c = FaunaConfig {
        hatch_quest: true,
        hatch_chance_per_dusk: 1.0,
        parasite_switch: true,
        parasite_attach_radius_m: 0.125,
        parasite_switch_radius_m: 2.0,
        parasite_switch_give_up_s: 0.5,
        parasite_detach_body_fraction: 0.9,
        parasite_take_body_per_day: 1.0,
        parasite_host_bear_per_day: 1.0,
        parasite_max_per_host: 4,
        ..FaunaConfig::default()
    };
    c.predation.hatch_suppress = false;
    c.predation.hatch_suppress_max_adults = 0;
    c.predation.hatch_suppress_m = 1.25;
    c.predation.egg_upkeep_per_s = 0.0;
    // The short walking examples must not grow out of their quest or starve.
    for f in [Founder::Lanternjaw, Founder::Browser] {
        c.founders[f.index()].core.maintenance_per_s = 0.0;
        c.founders[f.index()].core.growth_max_per_s = 0.0;
    }
    c
}

fn scene(c: FaunaConfig) -> (World, Flora, Fauna) {
    let mut wc = fixture::torus(32, 8, 32);
    wc.voxel_m = 1.0;
    wc.day.mode = cubarium_voxel::weather::DayMode::Off;
    let world = fixture::flat(wc, 0);
    let mut fauna = Fauna::new(c);
    fauna.tick = START;
    (world, Flora::new(FloraConfig::default()), fauna)
}

fn egg(f: &mut Fauna, site: Site, serial: u64, heard: usize) {
    let mut d = Dormancy {
        threshold: 2,
        viable_until_tick: START + 10_000,
        heard: [(0, 0); crate::predation::FOOTFALL_SLOTS],
        serial,
    };
    // Explicit evidence of two different prey passing earlier, no host left in contact.
    for i in 0..heard {
        d.hear(1_000 + i as u64, f.tick);
    }
    let organic = f.config().founder(Founder::Lanternjaw).core.body_max;
    f.clutches.push(Clutch {
        site,
        count: 1,
        organic,
        mineral: organic * 0.125,
        energy: organic * 4.0,
        laid_tick: START - 1,
        lineage: Founder::Lanternjaw,
        dormancy: Some(d),
        wet_ticks: 0,
        dry_ticks: 0,
        face: None,
        temperament: None,
    });
}

fn hatch(f: &mut Fauna, w: &World, flora: &mut Flora, dusk: bool) -> Vec<u64> {
    f.lane(|cx| {
        let mut young = Vec::new();
        births::dormant_eggs(cx, &w.view(), flora, dusk, &mut young);
        let ids = young.iter().map(|a| a.id).collect();
        for a in young {
            cx.insert(a);
        }
        ids
    })
}

fn quest(f: &mut Fauna, w: &World, flora: &mut Flora, site: Site, serial: u64) -> u64 {
    egg(f, site, serial, 2);
    let ids = hatch(f, w, flora, true);
    assert_eq!(
        ids.len(),
        1,
        "a qualified hostless egg must hatch at this dusk"
    );
    let id = ids[0];
    assert!(f.side().hatch_quests.contains_key(&id));
    id
}

fn animal(f: &mut Fauna, lineage: Founder, body: f64, x: f64, z: f64) -> u64 {
    let site = Site {
        x: x.floor() as u32,
        y: 0,
        z: z.floor() as u32,
    };
    let pose = Pose {
        x,
        z,
        heading_rad: 0.0,
        ..Pose::at_site(site, 1.0)
    };
    f.lane(|cx| {
        let life = cx.config.founder(lineage).core.lifespan_median_s;
        let a = births::newborn(
            cx,
            (crate::Species::Frondgrazer, Some(lineage)),
            (site, pose),
            body,
            Taken {
                organic: 1.5 * body,
                mineral: body * 0.125,
                energy: body * 4.0,
            },
            life,
            None,
        );
        let id = a.id;
        cx.insert(a);
        id
    })
}

fn host(f: &mut Fauna, x: f64, z: f64) -> u64 {
    let body = f.config().founder(Founder::Browser).core.birth_body;
    animal(f, Founder::Browser, body, x, z)
}

fn seek(f: &mut Fauna, w: &World) {
    f.lane(|cx| maintenance::seek_hosts(cx, &w.view()));
}

fn steering(f: &mut Fauna, w: &World, id: u64) -> Option<crate::Actions> {
    f.lane(|cx| {
        let i = cx.animals.binary_search_by_key(&id, |a| a.id).unwrap();
        maintenance::host_seek(cx, i, &w.view())
    })
}

fn balanced(f: &Fauna) {
    let t = f.hatch_quests();
    assert_eq!(
        t.set_out,
        t.hosted + t.gave_up + t.grew + f.hatch_seekers() as u64,
        "started = hosted + gave up + grew out of it + still seeking; tally={t:?}, seeking={}",
        f.hatch_seekers()
    );
}

fn stocks(f: &Fauna) -> [f64; 3] {
    let mut s = [0.0; 3];
    for a in f.animals() {
        for (sum, v) in
            s.iter_mut()
                .zip([a.stored_organic(), a.stored_mineral(), a.stored_energy()])
        {
            *sum += v;
        }
    }
    for c in &f.clutches {
        for (sum, v) in s.iter_mut().zip([c.organic, c.mineral, c.energy]) {
            *sum += v;
        }
    }
    s
}

fn same_stocks(before: [f64; 3], after: [f64; 3]) {
    for (a, b) in before.into_iter().zip(after) {
        assert!(
            (a - b).abs() <= 1e-12 * a.abs().max(1.0),
            "matter/energy changed: {before:?} -> {after:?}"
        );
    }
}

#[test]
fn gates_still_require_dusk_footfall_and_a_passing_draw() {
    for (dusk, heard, chance, should_hatch) in [
        (false, 2, 1.0, false),
        (true, 1, 1.0, false),
        (true, 2, 0.0, false),
        (true, 2, 1.0, true),
    ] {
        let mut c = knobs();
        c.hatch_chance_per_dusk = chance;
        let (w, mut flora, mut f) = scene(c);
        egg(&mut f, EGG, 19, heard);
        let before = stocks(&f);
        let ids = hatch(&mut f, &w, &mut flora, dusk);
        assert_eq!(
            !ids.is_empty(),
            should_hatch,
            "dusk={dusk}, heard={heard}, chance={chance}"
        );
        assert_eq!(f.clutches.len(), usize::from(!should_hatch));
        same_stocks(before, stocks(&f));
        balanced(&f);
    }
}

#[test]
fn hostless_dusk_hatches_a_free_juvenile_without_losing_the_egg_parcel() {
    let (w, mut flora, mut f) = scene(knobs());
    egg(&mut f, EGG, 23, 2);
    let before = stocks(&f);
    let id = hatch(&mut f, &w, &mut flora, true)[0];
    assert!(f.clutches.is_empty());
    assert_eq!(f.animals().len(), 1);
    let a = f.animal_by_id(id).unwrap();
    assert_eq!(a.site, EGG);
    assert_eq!((a.pose.x, a.pose.z), (8.5, 8.5));
    assert_eq!(a.attached, None);
    assert!(a.body > 0.0 && a.body < f.config().founder(Founder::Lanternjaw).core.birth_body);
    assert_eq!(
        (f.ledger.hatched, f.ledger.deaths, f.ledger.eggs_died),
        (1, 0, 0)
    );
    assert_eq!(f.hatch_quests().set_out, 1);
    same_stocks(before, stocks(&f));
    balanced(&f);
}

#[test]
fn quest_off_keeps_the_egg_dormant_until_a_contact_host_is_present_at_dusk() {
    let mut c = knobs();
    c.hatch_quest = false;
    let (w, mut flora, mut f) = scene(c);
    egg(&mut f, EGG, 31, 2);
    assert!(hatch(&mut f, &w, &mut flora, true).is_empty());
    assert_eq!(f.clutches.len(), 1);
    assert_eq!(f.hatch_seekers(), 0);
    let h = host(&mut f, 8.5, 8.5);
    let before = stocks(&f);
    assert!(hatch(&mut f, &w, &mut flora, false).is_empty());
    let id = hatch(&mut f, &w, &mut flora, true)[0];
    assert_eq!(
        f.animal_by_id(id).unwrap().attached,
        Some(Attachment { host: h })
    );
    assert_eq!(f.ledger.riders_attached, 1);
    assert_eq!(f.hatch_quests(), crate::HatchQuestTally::default());
    assert_eq!(f.host_switches(), crate::HostSwitchTally::default());
    same_stocks(before, stocks(&f));
}

#[test]
fn contact_hatches_immediately_with_both_quest_settings_and_never_books_a_switch() {
    for enabled in [true, false] {
        let mut c = knobs();
        c.hatch_quest = enabled;
        let (w, mut flora, mut f) = scene(c);
        let h = host(&mut f, 8.5, 8.5);
        egg(&mut f, EGG, 37, 2);
        let before = stocks(&f);
        let ids = hatch(&mut f, &w, &mut flora, true);
        assert_eq!(ids.len(), 1);
        assert!(f.clutches.is_empty());
        assert_eq!(
            f.animal_by_id(ids[0]).unwrap().attached,
            Some(Attachment { host: h })
        );
        assert_eq!(f.ledger.riders_attached, 1);
        assert_eq!((f.hatch_seekers(), f.host_seekers()), (0, 0));
        assert_eq!(f.hatch_quests(), crate::HatchQuestTally::default());
        assert_eq!(f.host_switches(), crate::HostSwitchTally::default());
        same_stocks(before, stocks(&f));
    }
}

#[test]
fn the_nearest_bearing_host_wins_over_a_farther_host_and_a_nearer_lanternjaw() {
    let (w, mut flora, mut f) = scene(knobs());
    let id = quest(&mut f, &w, &mut flora, EGG, 41);
    host(&mut f, 9.75, 8.5); // Farther, east: a positive turn from heading 0.
    let near = host(&mut f, 8.5, 9.25); // Nearest bearing host, straight ahead.
    let lj_body = f.config().founder(Founder::Lanternjaw).core.birth_body;
    animal(&mut f, Founder::Lanternjaw, lj_body, 8.75, 8.5);
    animal(&mut f, Founder::Browser, f64::MIN_POSITIVE, 8.25, 8.5);
    let go = steering(&mut f, &w, id).expect("a bearing host is inside the search radius");
    assert!(go.forward > 0.0);
    assert!(
        go.turn.abs() < 1e-12,
        "nearest eligible host is straight ahead: {go:?}"
    );
    assert_eq!(
        f.animal_by_id(id).unwrap().attached,
        None,
        "search range is not contact"
    );
    let before = stocks(&f);
    {
        let mut h = f.body_mut(near);
        h.pose.x = 8.5;
        h.pose.z = 8.6;
    }
    seek(&mut f, &w);
    assert_eq!(
        f.animal_by_id(id).unwrap().attached,
        Some(Attachment { host: near })
    );
    assert_eq!((f.ledger.riders_attached, f.hatch_quests().hosted), (1, 1));
    assert_eq!(f.hatch_quests().by_host[Founder::Browser.index()], 1);
    assert_eq!(f.host_switches(), crate::HostSwitchTally::default());
    same_stocks(before, stocks(&f));
    balanced(&f);
}

#[test]
fn search_rejects_outside_radius_same_lineage_and_unbearable_hosts() {
    for (lineage, distance, bears, sought) in [
        (Founder::Browser, 2.001, true, false),
        (Founder::Browser, 1.999, true, true),
        (Founder::Lanternjaw, 0.25, true, false),
        (Founder::Browser, 0.25, false, false),
    ] {
        let (w, mut flora, mut f) = scene(knobs());
        let id = quest(&mut f, &w, &mut flora, EGG, 43);
        let body = if bears {
            f.config().founder(lineage).core.birth_body
        } else {
            f64::MIN_POSITIVE
        };
        animal(&mut f, lineage, body, 8.5, 8.5 + distance);
        assert_eq!(
            steering(&mut f, &w, id).is_some(),
            sought,
            "lineage={lineage:?}, d={distance}, bears={bears}"
        );
        seek(&mut f, &w);
        assert_eq!(f.animal_by_id(id).unwrap().attached, None);
        assert_eq!(f.hatch_seekers(), 1);
        balanced(&f);
    }
}

#[test]
fn timeout_is_not_early_and_leaves_a_living_free_juvenile_permanently() {
    // 0.125 s is 2.5 ticks: no timeout at tick 2, timeout at tick 3.
    for (seconds, elapsed_ticks) in [(0.5, 10), (0.125, 3)] {
        let mut c = knobs();
        c.parasite_switch_give_up_s = seconds;
        let (w, mut flora, mut f) = scene(c);
        let id = quest(&mut f, &w, &mut flora, EGG, 47);
        let before = stocks(&f);
        for elapsed in 0..elapsed_ticks {
            f.tick = START + elapsed;
            seek(&mut f, &w);
            assert_eq!(
                f.hatch_seekers(),
                1,
                "gave up early at {elapsed} ticks of {seconds}s"
            );
            assert_eq!(f.hatch_quests().gave_up, 0);
            balanced(&f);
        }
        f.tick = START + elapsed_ticks;
        seek(&mut f, &w);
        assert_eq!(
            (
                f.hatch_seekers(),
                f.host_seekers(),
                f.hatch_quests().gave_up
            ),
            (0, 0, 1)
        );
        let a = *f
            .animal_by_id(id)
            .expect("give-up must not delete the hatchling");
        assert_eq!(a.attached, None);
        assert!(a.body < f.config().founder(Founder::Lanternjaw).core.birth_body);
        assert_eq!((f.ledger.deaths, f.ledger.eggs_died), (0, 0));
        same_stocks(before, stocks(&f));
        host(&mut f, 8.5, 8.5);
        f.tick += 1;
        seek(&mut f, &w);
        assert_eq!(
            f.animal_by_id(id).unwrap().attached,
            None,
            "a completed quest must stay completed"
        );
        assert!(steering(&mut f, &w, id).is_none());
        balanced(&f);
    }
}

#[test]
fn a_contact_host_arriving_after_the_deadline_cannot_revive_an_expired_quest() {
    let (w, mut flora, mut f) = scene(knobs());
    let id = quest(&mut f, &w, &mut flora, EGG, 49);
    // No contact occurred within the configured 0.5 s. Process the next maintenance
    // sample with a newly arrived host; elapsed time, not sampling order, ends the quest.
    f.tick = START + 11;
    host(&mut f, 8.5, 8.5);
    seek(&mut f, &w);
    assert_eq!(
        f.animal_by_id(id).unwrap().attached,
        None,
        "first contact was after give-up time"
    );
    assert_eq!((f.hatch_quests().hosted, f.hatch_quests().gave_up), (0, 1));
    balanced(&f);
}

#[test]
fn adult_block_uses_more_than_n_and_only_near_adults_of_the_egg_lineage() {
    // N, same-lineage near adults, other-lineage near adults, distant adults, juvenile, hatch.
    for (n, near, alien, far, juvenile, allowed) in [
        (0, 0, 0, 0, false, true),
        (0, 1, 0, 0, false, false),
        (1, 1, 0, 0, false, true),
        (1, 2, 0, 0, false, false),
        (2, 2, 0, 0, false, true),
        (2, 3, 0, 0, false, false),
        (0, 0, 2, 0, false, true),
        (0, 0, 0, 2, false, true),
        (0, 0, 0, 0, true, true),
        (1, 1, 2, 2, true, true),
    ] {
        let mut c = knobs();
        c.predation.hatch_suppress = true;
        c.predation.hatch_suppress_max_adults = n;
        let (w, mut flora, mut f) = scene(c);
        let core = f.config().founder(Founder::Lanternjaw).core;
        for _ in 0..near {
            animal(&mut f, Founder::Lanternjaw, core.birth_body, 9.0, 8.5);
        }
        for _ in 0..alien {
            host(&mut f, 9.0, 8.5);
        }
        for _ in 0..far {
            animal(&mut f, Founder::Lanternjaw, core.birth_body, 9.751, 8.5);
        }
        if juvenile {
            animal(&mut f, Founder::Lanternjaw, core.body_min, 9.0, 8.5);
        }
        egg(&mut f, EGG, 53, 2);
        assert_eq!(
            !hatch(&mut f, &w, &mut flora, true).is_empty(),
            allowed,
            "N={n}, near={near}, alien={alien}, far={far}, juvenile={juvenile}"
        );
    }
}

#[test]
fn block_radius_is_inclusive_and_the_default_switch_allows_adjacent_adults() {
    let mut pc = knobs().predation;
    pc.hatch_suppress = true;
    pc.hatch_suppress_max_adults = 1;
    assert!(!crate::hatch_blocked(&pc, [0.0, 1.251]));
    assert!(crate::hatch_blocked(&pc, [0.0, 1.25]));
    assert!(crate::egg_hatches(&pc, 2, 2, true, [0.0, 1.251]));
    assert!(!crate::egg_hatches(&pc, 2, 2, true, [0.0, 1.25]));
    let mut c = knobs();
    c.predation.hatch_suppress = crate::PredationConfig::default().hatch_suppress;
    let (w, mut flora, mut f) = scene(c);
    let adult = f.config().founder(Founder::Lanternjaw).core.birth_body;
    animal(&mut f, Founder::Lanternjaw, adult, 8.5, 8.5);
    egg(&mut f, EGG, 59, 2);
    assert_eq!(
        hatch(&mut f, &w, &mut flora, true).len(),
        1,
        "the default block must allow hatching beside an adult"
    );
}

#[test]
fn tally_accounts_for_hosted_given_up_and_still_seeking_together() {
    let mut c = knobs();
    c.parasite_switch_give_up_s = 0.2; // Four ticks per quest.
    let (w, mut flora, mut f) = scene(c);
    let a = quest(&mut f, &w, &mut flora, EGG, 61);
    balanced(&f);
    f.tick += 1;
    let b = quest(&mut f, &w, &mut flora, Site { x: 14, ..EGG }, 62);
    balanced(&f);
    f.tick += 1;
    let c = quest(&mut f, &w, &mut flora, Site { x: 20, ..EGG }, 63);
    let h = host(&mut f, 8.5, 8.5);
    let before = stocks(&f);
    seek(&mut f, &w);
    balanced(&f);
    f.tick = START + 5;
    seek(&mut f, &w);
    let t = f.hatch_quests();
    assert_eq!(
        (t.set_out, t.hosted, t.gave_up, f.hatch_seekers()),
        (3, 1, 1, 1)
    );
    assert_eq!(
        f.animal_by_id(a).unwrap().attached,
        Some(Attachment { host: h })
    );
    assert_eq!(f.animal_by_id(b).unwrap().attached, None);
    assert_eq!(f.animal_by_id(c).unwrap().attached, None);
    assert_eq!(f.ledger.riders_attached, 1);
    assert_eq!(f.host_switches(), crate::HostSwitchTally::default());
    assert_eq!(f.ledger.deaths, 0);
    same_stocks(before, stocks(&f));
    balanced(&f);
}

#[test]
fn tally_still_balances_when_a_seeking_juvenile_grows() {
    let mut c = knobs();
    c.parasite_detach_body_fraction = 0.5;
    let (w, mut flora, mut f) = scene(c);
    let id = quest(&mut f, &w, &mut flora, EGG, 67);
    let before = stocks(&f);
    let grown = f.config().founder(Founder::Lanternjaw).core.body_max * 0.5;
    {
        let mut a = f.body_mut(id);
        let added = grown - a.body;
        assert!(added > 0.0 && a.reserve >= added);
        a.reserve -= added;
        a.body = grown;
    }
    seek(&mut f, &w);
    assert!(f.animal_by_id(id).is_some());
    // A hatchling that outgrows the rider stage mid-quest stops looking: its own outcome.
    assert_eq!((f.hatch_quests().grew, f.hatch_seekers()), (1, 0));
    same_stocks(before, stocks(&f));
    balanced(&f);
}

#[test]
fn saving_mid_quest_loads_the_same_parcel_still_on_its_quest() {
    let (w, mut flora, mut f) = scene(knobs());
    let id = quest(&mut f, &w, &mut flora, EGG, 71);
    f.tick += 2;
    seek(&mut f, &w);
    assert_eq!(f.hatch_seekers(), 1);
    let before = stocks(&f);
    let body = *f.animal_by_id(id).unwrap();
    let mut loaded = crate::snapshot::decode(&crate::snapshot::encode(&f)).unwrap();
    let a = loaded.animal_by_id(id).unwrap();
    assert_eq!(
        (a.body, a.reserve, a.site, a.pose),
        (body.body, body.reserve, body.site, body.pose)
    );
    assert_eq!(a.attached, None);
    assert!(a.body < loaded.config().founder(Founder::Lanternjaw).core.birth_body);
    // LOAD-EQUAL: the quest is saved (until then it loaded a free juvenile).
    assert_eq!((loaded.hatch_seekers(), loaded.host_seekers()), (f.hatch_seekers(), f.host_seekers()));
    // The readout counts from the load, and the one quest in flight at the load set out within it.
    assert_eq!(loaded.hatch_quests(), crate::HatchQuestTally { set_out: 1, ..crate::HatchQuestTally::default() });
    same_stocks(before, stocks(&loaded));
    let expected_host = host(&mut loaded, 8.5, 8.5);
    seek(&mut loaded, &w);
    host(&mut f, 8.5, 8.5);
    seek(&mut f, &w);
    assert_eq!(loaded.animal_by_id(id).unwrap().attached, Some(Attachment { host: expected_host }));
    assert_eq!(loaded.animal_by_id(id).unwrap().attached, f.animal_by_id(id).unwrap().attached, "a host taken as the layer never saved takes it");
    balanced(&loaded);
}

/// Colony defaults share the fauna replacement path. An over-cap fuel store makes its
/// application (and the untouched path when the knob was set) observable on a live body.
#[test]
fn moved_colony_upkeep_applies_the_live_config_and_keeps_the_hatch_quest() {
    use cubarium_voxel::registry::{Range, Registry, Row};
    let row = Row::new("fauna.colony.worker_death_per_s", "1/s", Range::any(), "").retired(&[0.25]);
    let table = Registry::new("fauna", vec![row], vec![], vec![]);
    for (saved, expected) in [(0.25, 0.5), (0.125, 0.125)] {
        let mut config = knobs();
        config.colony.worker_death_per_s = saved;
        let (world, mut plants, mut fauna) = scene(config);
        let id = quest(&mut fauna, &world, &mut plants, EGG, 71);
        let cap = fauna.config().founder(Founder::Lanternjaw).core.fuel_cap * fauna.animal_by_id(id).unwrap().body;
        fauna.body_mut(id).fuel = cap + 1.0;
        let mut defaults = fauna.config().clone();
        defaults.colony.worker_death_per_s = 0.5;
        let loaded = crate::snapshot::decode_over(&fauna.save(), &defaults, &table).unwrap();
        assert_eq!(loaded.config().colony.worker_death_per_s, expected);
        let fuel = loaded.animal_by_id(id).unwrap().fuel;
        if saved == expected {
            assert_eq!(fuel, cap + 1.0);
        } else {
            assert!((fuel - cap).abs() < 1e-12);
        }
        assert!(loaded.side().hatch_quests.contains_key(&id));
        assert_eq!((loaded.hatch_seekers(), loaded.hatch_quests().set_out), (1, 1));
    }
}

fn field<'a>(v: &'a mut ciborium::Value, name: &str) -> &'a mut ciborium::Value {
    v.as_map_mut()
        .unwrap()
        .iter_mut()
        .find(|(k, _)| k.as_text() == Some(name))
        .map(|(_, v)| v)
        .unwrap()
}

#[test]
fn an_old_named_save_without_the_three_knobs_loads_eggs_and_defaults() {
    let mut c = knobs();
    c.hatch_quest = false;
    c.predation.hatch_suppress = true;
    c.predation.hatch_suppress_max_adults = 7;
    let (_, _, mut f) = scene(c);
    egg(&mut f, EGG, 73, 2);
    // Edit the on-disk representation, not a serde default roundtrip of FaunaConfig.
    let mut envelope: ciborium::Value =
        cubarium_voxel::statecodec::decode(&crate::snapshot::encode(&f)).unwrap();
    let config = field(&mut envelope, "config");
    let mut doc: ciborium::Value =
        ciborium::from_reader(config.as_bytes().unwrap().as_slice()).unwrap();
    let remove = |v: &mut ciborium::Value, name: &str| {
        let map = v.as_map_mut().unwrap();
        let old = map.len();
        map.retain(|(k, _)| k.as_text() != Some(name));
        assert_eq!(map.len() + 1, old, "fixture must really remove {name}");
    };
    remove(&mut doc, "hatch_quest");
    remove(field(&mut doc, "predation"), "hatch_suppress");
    remove(field(&mut doc, "predation"), "hatch_suppress_max_adults");
    let mut bytes = Vec::new();
    ciborium::into_writer(&doc, &mut bytes).unwrap();
    *config = ciborium::Value::Bytes(bytes);
    let loaded = crate::snapshot::decode(&cubarium_voxel::statecodec::encode(&envelope)).unwrap();
    let defaults = FaunaConfig::default();
    assert_eq!(loaded.config().hatch_quest, defaults.hatch_quest);
    assert_eq!(
        loaded.config().predation.hatch_suppress,
        defaults.predation.hatch_suppress
    );
    assert_eq!(
        loaded.config().predation.hatch_suppress_max_adults,
        defaults.predation.hatch_suppress_max_adults
    );
    assert_eq!(
        loaded.config().parasite_switch_radius_m,
        2.0,
        "an existing saved knob must stay saved"
    );
    assert_eq!(loaded.clutches, f.clutches);
    same_stocks(stocks(&f), stocks(&loaded));
}

fn walking_scene() -> (World, Flora, Fauna, u64, u64) {
    let mut c = knobs();
    c.parasite_switch_give_up_s = 4.0;
    c.founders[Founder::Lanternjaw.index()].cruise_body_lengths_per_s = 12.0;
    let (w, mut flora, mut f) = scene(c);
    let id = quest(&mut f, &w, &mut flora, EGG, 79);
    let h = host(&mut f, 8.5, 8.7);
    f.set_controller(
        id,
        crate::controller::heuristic(Founder::Lanternjaw, crate::TeacherConfig::default()),
    );
    f.set_controller(
        h,
        Box::new(crate::Scripted::new(vec![crate::Actions::REST])),
    );
    (w, flora, f, id, h)
}

#[test]
fn ordinary_ticks_walk_the_hatchling_to_contact_and_book_a_first_rider() {
    let (w, mut flora, mut f, id, h) = walking_scene();
    let start = f.animal_by_id(id).unwrap().pose;
    assert!(f.animal_by_id(id).unwrap().attached.is_none());
    for _ in 0..60 {
        f.step_with(&w, &mut flora, 1);
        balanced(&f);
        if f.animal_by_id(id).unwrap().attached.is_some() {
            break;
        }
    }
    let a = f.animal_by_id(id).unwrap();
    assert_eq!(
        a.attached,
        Some(Attachment { host: h }),
        "host is reachable within four seconds"
    );
    assert!(a.pose.z > start.z);
    assert_eq!((f.ledger.riders_attached, f.hatch_quests().hosted), (1, 1));
    assert_eq!(f.host_switches(), crate::HostSwitchTally::default());
    assert_eq!(f.ledger.deaths, 0);
}

#[test]
fn one_and_four_threads_match_through_hosting_and_timeout() {
    let (w, mut flora1, mut one, id, h) = walking_scene();
    quest(&mut one, &w, &mut flora1, Site { x: 20, ..EGG }, 83);
    let mut four = one.clone();
    // Controllers are session state: install equivalent fresh ones on both sides.
    for f in [&mut one, &mut four] {
        f.set_controller(
            id,
            crate::controller::heuristic(Founder::Lanternjaw, crate::TeacherConfig::default()),
        );
        f.set_controller(
            h,
            Box::new(crate::Scripted::new(vec![crate::Actions::REST])),
        );
    }
    let mut flora4 = flora1.clone();
    for _ in 0..82 {
        one.step_with(&w, &mut flora1, 1);
        four.step_with(&w, &mut flora4, 4);
        assert_eq!(one.animals(), four.animals());
        assert_eq!(one.ledger, four.ledger);
        assert_eq!(one.hatch_quests(), four.hatch_quests());
        assert_eq!(one.host_switches(), four.host_switches());
        assert_eq!(
            (one.hatch_seekers(), one.host_seekers()),
            (four.hatch_seekers(), four.host_seekers())
        );
        assert_eq!(
            crate::snapshot::encode(&one),
            crate::snapshot::encode(&four)
        );
        balanced(&one);
        balanced(&four);
    }
    assert_eq!(
        (one.hatch_quests().hosted, one.hatch_quests().gave_up),
        (1, 1),
        "both outcomes must actually execute"
    );
    assert_eq!(one.ledger.deaths, 0);
}

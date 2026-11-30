//! REVIEW-SIM-FIX-TESTS (fix 2) through the real reach knobs, mounted in `step` so the egg
//! bank (`births::dormant_eggs`) is in reach. `fauna.predation.footfall_radius_m` and
//! `hatch_suppress_m` dragged near zero must not panic or allocate without bound, and the bank
//! must do what it does at a small ordinary radius (1 cm) for every body out of reach of both
//! (here: every body at least a metre from an egg), and still count a body standing exactly on
//! an egg's column centre (distance 0 is within any reach).
//!
//! The fixtures restate `sim_small_indep_tests`' (a flat 32 m world of 1 m cells, a dormant
//! lanternjaw egg with threshold 2), since its helpers are private to it.
use super::births;
use crate::{Clutch, Dormancy, Fauna, FaunaConfig, Founder, Pose};
use cubarium_voxel::{World, fixture as world_fixture};
use cubarium_voxel_flora::{Flora, FloraConfig, Site, Taken};

const START: u64 = 100;

fn knobs(radius_m: f64) -> FaunaConfig {
    let mut c = FaunaConfig { hatch_quest: true, hatch_chance_per_dusk: 1.0, parasite_attach_radius_m: 0.125, ..FaunaConfig::default() };
    c.predation.footfall_radius_m = radius_m;
    c.predation.footfall_tremor_min = 0.0;
    c.predation.hatch_suppress = true;
    c.predation.hatch_suppress_max_adults = 0;
    c.predation.hatch_suppress_m = radius_m;
    c.predation.egg_upkeep_per_s = 0.0;
    c
}

fn scene(c: FaunaConfig, torus: bool) -> (World, Flora, Fauna) {
    let mut wc = if torus { world_fixture::torus(32, 8, 32) } else { world_fixture::ring(32, 8, 32) };
    wc.voxel_m = 1.0;
    wc.day.mode = cubarium_voxel::weather::DayMode::Off;
    let world = world_fixture::flat(wc, 0);
    let mut fauna = Fauna::new(c);
    fauna.tick = START;
    (world, Flora::new(FloraConfig::default()), fauna)
}

/// A dormant lanternjaw egg at `site` that has heard one prey already (threshold 2).
fn egg(f: &mut Fauna, site: Site, serial: u64) {
    let mut d = Dormancy { threshold: 2, viable_until_tick: START + 10_000, heard: [(0, 0); crate::predation::FOOTFALL_SLOTS], serial };
    d.hear(1_000_000 + serial, f.tick);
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

fn body(f: &mut Fauna, lineage: Founder, x: f64, z: f64) -> u64 {
    let size = f.config().founder(lineage).core.birth_body;
    f.lane(|cx| {
        let site = Site { x: x.floor() as u32, y: 0, z: z.floor() as u32 };
        let pose = Pose { x, z, heading_rad: 0.0, ..Pose::at_site(site, 1.0) };
        let life = cx.config.founder(lineage).core.lifespan_median_s;
        let a = births::newborn(
            cx,
            (crate::Species::Frondgrazer, Some(lineage)),
            (site, pose),
            size,
            Taken { organic: 1.5 * size, mineral: size * 0.125, energy: size * 4.0 },
            life,
            None,
        );
        let id = a.id;
        cx.insert(a);
        id
    })
}

fn prey_lineage(c: &FaunaConfig) -> Founder {
    let h = c.founder(Founder::Lanternjaw).active_hunter().expect("the lanternjaw hunts");
    *Founder::ALL
        .iter()
        .find(|&&f| {
            let p = c.founder(f);
            f != Founder::Lanternjaw && f != Founder::Colony && h.hunts(f) && p.flight.is_none() && p.glider.is_none()
        })
        .expect("a ground prey")
}

fn heard(c: &Clutch) -> Vec<u64> {
    let mut v: Vec<u64> = c.dormancy.expect("dormant").heard.iter().filter(|h| h.0 != 0).map(|h| h.0 - 1).collect();
    v.sort_unstable();
    v
}

/// What one bank tick at dusk did: the young hatched and each remaining clutch's site and
/// heard prey.
fn bank_at_dusk(radius_m: f64, torus: bool) -> (usize, Vec<(Site, Vec<u64>)>, (u64, u64)) {
    let (w, mut flora, mut f) = scene(knobs(radius_m), torus);
    let prey = prey_lineage(f.config());
    // Egg A at column (0, 0), centre (0.5, 0.5): a prey on the centre (heard at any reach),
    // prey 1 m away and 0.9 m across the x seam, an adult 2 m away (holds nothing).
    let on_a = body(&mut f, prey, 0.5, 0.5);
    body(&mut f, prey, 1.5, 0.5);
    body(&mut f, prey, 31.6, 0.5);
    body(&mut f, Founder::Lanternjaw, 2.5, 0.5);
    // Egg B at column (10, 10): a prey and an adult lanternjaw both on its centre (heard, and
    // held: an adult within any reach), prey 1.2 m away.
    let on_b = body(&mut f, prey, 10.5, 10.5);
    body(&mut f, Founder::Lanternjaw, 10.5, 10.5);
    body(&mut f, prey, 11.7, 10.5);
    egg(&mut f, Site { x: 0, y: 0, z: 0 }, 1);
    egg(&mut f, Site { x: 10, y: 0, z: 10 }, 2);
    let young = f.lane(|cx| {
        let mut young = Vec::new();
        births::dormant_eggs(cx, &w.view(), &mut flora, true, &mut young);
        let n = young.len();
        for a in young {
            cx.insert(a);
        }
        n
    });
    let left = f.clutches.iter().map(|c| (c.site, heard(c))).collect();
    (young, left, (on_a, on_b))
}

/// **Near-zero reach knobs run, and act as a small ordinary reach does on bodies out of
/// reach**: at 1e-9, 1e-6 and 0.5 mm (bins asked: 2^32 on this 32 m world before the fix)
/// and at 1 cm, on a torus and a ring, one dusk tick of the bank: egg A hears the prey on its
/// centre, qualifies and hatches; egg B is held by the adult on its centre and has heard the
/// prey there and nothing farther. Every arm equals the 1 cm arm.
#[test]
fn near_zero_reach_knobs_run_the_egg_bank_as_a_small_ordinary_reach_does() {
    for torus in [false, true] {
        let ordinary = bank_at_dusk(0.01, torus);
        let (young, left, (_, on_b)) = &ordinary;
        assert_eq!(*young, 1, "torus {torus}: egg A hatches at 1 cm");
        assert_eq!(left.len(), 1, "torus {torus}: egg B is held at 1 cm: {left:?}");
        assert_eq!(left[0].0, Site { x: 10, y: 0, z: 10 });
        assert_eq!(left[0].1, vec![*on_b, 1_000_002].into_iter().collect::<std::collections::BTreeSet<_>>().into_iter().collect::<Vec<_>>(), "torus {torus}: egg B heard its centre prey and its earlier one only");
        for radius_m in [1e-9, 1e-6, 5e-4] {
            let got = bank_at_dusk(radius_m, torus);
            assert_eq!((got.0, &got.1), (ordinary.0, &ordinary.1), "torus {torus}: reach {radius_m} m differs from 1 cm");
        }
    }
}

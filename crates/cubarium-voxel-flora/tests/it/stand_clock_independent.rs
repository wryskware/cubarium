//! PLANT-CLOCK independent tests. The law: every stand and rooted vine is charged exactly the
//! ticks since its own last visit, or since its birth before its first, through any sequence of
//! live changes to the plant period, the slice count, the slice tiles and the play speed, and
//! across a save and load. No tick is charged twice or lost, and no body waits unboundedly.
//!
//! Each body's `last_step_tick` says when it was last visited. Ledgers that, on these
//! fixtures, add one visit's `dt` and nothing else must agree with it:
//! - a dry bloomcrown's curing clock `dry_s` (the growth phase; it never cures);
//! - its induced defence, bitten to 0.5 at birth and halved every `HALF` charged ticks
//!   (the defence phase);
//! - the species' `propagule_requested` ledger, `rate · dt / (1 + build)` a visit
//!   (the propagation phase; the rate is too small ever to fill a package);
//! - a dry vine's `dry_s` (the vine phase);
//! - a ground-cover field stock's defence, in the column of a stand born on the same tick.
//!
//! The visit bound: a schedule `(E, slices)` steps every slice once in any `E` consecutive
//! ticks, and the clock keeps a newly adopted schedule for at least one traversal (`E` ticks).
//! A body last visited under a schedule of period `E1` is therefore visited again by the end
//! of the first traversal of the next one (`E2`), at most `E1 + E2 - 1` ticks later; with
//! `E_max` the largest period requested so far, the gap is at most `2 · E_max - 1`.

use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as Terrain, Config, DT, Material, World};
use cubarium_voxel_flora::{Command, Face, FaceDir, Flora, FloraConfig, Site, Species, VineSeed};

/// The defence half-life, in ticks.
pub(crate) const HALF: f64 = 64.0;
/// The bloomcrown's propagule rate: small enough that no package is ever filled.
const RATE: f64 = 1e-6;
pub(crate) const WIDTH: u32 = 12;
/// Vines root on (x, 2, 1) under a rock at (x + 1, 3, 1).
pub(crate) const VINE_ROOTS: [u32; 2] = [2, 8];
/// Founder stands on (x, 2, 0) at tick 0, and the sites left for births between ticks.
pub(crate) const FOUNDERS: [u32; 5] = [0, 3, 5, 6, 11];
pub(crate) const NURSERY: [u32; 7] = [1, 2, 4, 7, 8, 9, 10];
/// Field cells on (x, 2, 1), each in the column of a founder.
pub(crate) const FIELD: [u32; 2] = [0, 5];
pub(crate) const TURF: Species = Species::Springturf;
const SPEEDS: [f64; 9] = [0.25, 1.0, 1.5, 1.999, 2.0, 2.5, 2.999, 3.0, 4.0];

fn plot() -> World {
    let mut world = World::empty(Config {
        width: WIDTH,
        depth: 2,
        height: 6,
        seed: 3,
        rain_m_per_s: 0.0,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        soil_hold_deg: 0.0, ..Config::default()
    });
    for x in 0..WIDTH {
        for z in 0..2 {
            world.apply(Terrain::SetMaterial { x: x.into(), y: 2, z, material: Material::Soil });
        }
    }
    for x in VINE_ROOTS {
        world.apply(Terrain::SetMaterial { x: (x + 1).into(), y: 3, z: 1, material: Material::Rock });
    }
    world
}

pub(crate) fn layer(every: u32, slices: u32, tile: u32, field: bool) -> FloraConfig {
    let mut c = FloraConfig {
        step_every: every,
        step_every_2x: every,
        step_every_3x: every,
        plant_slices: slices,
        plant_slice_tile: tile,
        ..FloraConfig::default()
    };
    let b = c.species_mut(Species::Bloomcrown);
    b.cure_after_s = 1e9;
    b.cure_water = 0.5;
    b.cure_resume_water = 0.9;
    b.cure_max_s = 0.0;
    b.defence_per_bite = 0.5;
    b.defence_half_life_s = HALF * DT;
    b.graze_refuge = 0.0;
    b.propagule_rate = RATE;
    b.propagule_cap_share = 0.0;
    b.donor_min = 0.0;
    c.latticevine.dry_water = 0.5;
    c.latticevine.wet_water = 0.75;
    c.latticevine.dry_spell_s = 1e9;
    if field {
        c.groundcover_field = true;
        c.groundcover_cover_min = 1.0 / 32.0;
        c.groundcover_founder_cover = 1.0;
        let t = c.species_mut(TURF);
        t.ground_cover = true;
        t.alive_min = 0.25;
        t.wood_max = 1.25;
        t.maintenance = 0.0;
        t.assimilation = 0.0;
        t.wood_rate = 0.0;
        t.foliage_rate = 0.0;
        t.senescence = 0.0;
        t.dieback = 0.0;
        t.cure_after_s = 0.0;
        t.cure_max_s = 0.0;
        t.transpiration_m_per_s = 0.0;
        t.propagule_rate = 0.0;
        t.seed_attrition_per_s = 0.0;
        t.defence_half_life_s = HALF * DT;
        t.defence_per_bite = 0.5;
        t.graze_refuge = 0.0;
    }
    c
}

fn stand_site(x: u32) -> Site {
    Site { x, y: 2, z: 0 }
}

pub(crate) fn decayed(ticks: u64) -> f64 {
    0.5 * 0.5_f64.powf(ticks as f64 / HALF)
}

pub(crate) fn near(got: f64, want: f64, rel: f64) -> bool {
    (got - want).abs() <= rel * want.abs().max(1e-300) + 1e-12 * DT
}

/// A small deterministic generator (SplitMix64): the schedules of changes are replayable from
/// the seed in the failure message.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    fn chance(&mut self, p: f64) -> bool {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64 <= p
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Tracked {
    pub(crate) x: u32,
    pub(crate) born: u64,
    pub(crate) stamp: u64,
}

/// One layer and its world, with what this test has made in it.
pub(crate) struct Sim {
    pub(crate) world: World,
    pub(crate) flora: Flora,
    pub(crate) stands: Vec<Tracked>,
    /// (vine id, birth tick, last stamp seen).
    pub(crate) vines: Vec<(u64, u64, u64)>,
}

impl Sim {
    pub(crate) fn new(config: FloraConfig) -> Sim {
        let world = plot();
        let mut sim = Sim { world, flora: Flora::new(config), stands: Vec::new(), vines: Vec::new() };
        for x in FOUNDERS {
            sim.born(x);
        }
        sim.root_vine(VINE_ROOTS[0]);
        if sim.flora.config().groundcover_field {
            for x in FIELD {
                let site = Site { x, y: 2, z: 1 };
                assert!(sim.flora.apply(&sim.world, Command::SeedOnFace { site, species: TURF, wood: 1.0 }), "fixture: turf at {site:?}");
                let all = -1_000_000i64..=1_000_000;
                assert!(sim.flora.take_field_foliage(site, TURF, 1e-6, &all).is_some(), "fixture: a bite of the turf at {site:?}");
                let d = sim.flora.view().field.cell_at(site).unwrap().stock(TURF).unwrap().defence;
                assert!(near(d, 0.5, 1e-12), "fixture: the turf bitten to 0.5, got {d}");
            }
        }
        sim
    }

    /// A bloomcrown born between ticks, bitten to a defence of 0.5.
    pub(crate) fn born(&mut self, x: u32) {
        let site = stand_site(x);
        let wood = self.flora.config().bloomcrown.wood_max;
        assert!(self.flora.apply(&self.world, Command::SeedOnFace { site, species: Species::Bloomcrown, wood }), "fixture: seed at {site:?}");
        assert!(self.flora.take_foliage(site, 1e-5).is_some(), "fixture: a bite at {site:?}");
        let s = self.flora.view().stand_at(site).unwrap();
        let born = self.flora.tick();
        assert_eq!(s.last_step_tick, born, "a stand made on tick {born} is stamped with its birth");
        assert!(near(s.defence, 0.5, 1e-12) && s.dry_s == 0.0, "fixture: fresh stand at {site:?}");
        self.stands.push(Tracked { x, born, stamp: born });
    }

    pub(crate) fn root_vine(&mut self, x: u32) {
        let seed = VineSeed {
            root: Site { x, y: 2, z: 1 },
            first: Face::new(x + 1, 3, 1, FaceDir::NegX),
            reserve: 10.0,
            lineage: None,
        };
        let id = self.flora.seed_vine(&self.world, seed).expect("fixture: a vine roots");
        let born = self.flora.tick();
        self.vines.push((id, born, born));
    }

    pub(crate) fn change(&mut self, edit: impl Fn(&mut FloraConfig)) {
        let mut c = self.flora.config().clone();
        edit(&mut c);
        self.flora.replace_config(c).expect("a valid live change");
    }

    pub(crate) fn reload(&mut self) {
        let bytes = cubarium_voxel_flora::snapshot::encode(&self.flora);
        self.flora = cubarium_voxel_flora::snapshot::decode_in_world(&bytes, &self.world).expect("the layer loads");
    }

    fn requested(&self) -> f64 {
        self.flora.view().ledger.propagule_requested[Species::Bloomcrown.index()]
    }

    /// One tick, then every ledger against every stamp. Returns the stamps, for the twin.
    pub(crate) fn tick(&mut self, bound: u64, what: &str) -> Vec<u64> {
        let before = self.requested();
        self.world.advance_tick();
        self.flora.step_clocked(&mut self.world, 1);
        let t = self.flora.tick();
        assert_eq!(t, self.world.tick(), "fixture: the layer and the world share one clock");
        assert!(self.flora.deliveries().is_empty(), "{what}: fixture: no package is ever filled");
        let mut stamps = Vec::new();
        let mut charged_now = 0u64;
        for b in &mut self.stands {
            let site = stand_site(b.x);
            let s = *self.flora.view().stand_at(site).unwrap_or_else(|| panic!("{what}: the stand at {site:?} died by t={t}"));
            let at = s.last_step_tick;
            assert!(at == b.stamp || at == t, "{what}: stand at x={} moved its stamp from {} to {at} on t={t}", b.x, b.stamp);
            if at != b.stamp {
                charged_now += at - b.stamp;
            }
            b.stamp = at;
            let lived = at - b.born;
            assert!(
                near(s.dry_s, lived as f64 * DT, 1e-9),
                "{what}: stand at x={} (born {}) visited last on {at}: growth charged {} ticks, not {lived}",
                b.x, b.born, s.dry_s / DT
            );
            assert!(
                near(s.defence, decayed(lived), 1e-9),
                "{what}: stand at x={} (born {}) visited last on {at}: defence charged {} ticks, not {lived}",
                b.x, b.born, HALF * (0.5 / s.defence).log2()
            );
            assert!(t - at <= bound, "{what}: stand at x={} unvisited since {at} on t={t}, over the bound {bound}", b.x);
            stamps.push(at);
        }
        let sc = self.flora.config().bloomcrown.clone();
        let funded = (self.requested() - before) * (1.0 + sc.build) / sc.propagule_rate;
        assert!(
            (funded - charged_now as f64 * DT).abs() <= 1e-9,
            "{what}: t={t}: propagation charged {} ticks, the visits {charged_now}",
            funded / DT
        );
        let view = self.flora.view();
        let cover = view.cover;
        for (id, born, last) in &mut self.vines {
            let v = cover.vine(*id).unwrap_or_else(|| panic!("{what}: vine {id} died by t={t}"));
            let at = v.last_step_tick;
            assert!(at == *last || at == t, "{what}: vine {id} moved its stamp from {last} to {at} on t={t}");
            assert_eq!(v.born_tick, *born, "{what}: vine {id}'s birth");
            *last = at;
            assert!(
                near(v.dry_s, (at - *born) as f64 * DT, 1e-9),
                "{what}: vine {id} (born {born}) visited last on {at}: charged {} ticks, not {}",
                v.dry_s / DT, at - *born
            );
            assert!(t - at <= bound, "{what}: vine {id} unvisited since {at} on t={t}, over the bound {bound}");
            stamps.push(at);
        }
        // Every vine, sisters included, obeys the same law.
        for v in cover.vines() {
            assert!(
                near(v.dry_s, (v.last_step_tick - v.born_tick) as f64 * DT, 1e-9),
                "{what}: vine {} (born {}) visited last on {}: charged {} ticks",
                v.id, v.born_tick, v.last_step_tick, v.dry_s / DT
            );
        }
        if self.flora.config().groundcover_field {
            for x in FIELD {
                let founder = self.stands.iter().find(|b| b.x == x && b.born == 0).unwrap();
                let site = Site { x, y: 2, z: 1 };
                let d = self.flora.view().field.cell_at(site).and_then(|c| c.stock(TURF).map(|s| s.defence))
                    .unwrap_or_else(|| panic!("{what}: the turf at {site:?} died by t={t}"));
                assert!(
                    near(d, decayed(founder.stamp), 1e-9),
                    "{what}: t={t}: the field at x={x} charged {} ticks, the stand in its column {}",
                    HALF * (0.5 / d).log2(), founder.stamp
                );
            }
        }
        stamps
    }
}

/// Random live changes on random ticks, consecutive ticks included: the 1x period with the
/// slice count and tiles, the 2x and 3x periods, the slice count alone, and the play speed;
/// births of stands and a second vine between ticks; one save and load of one of two twins in
/// the middle, right after a change. Then the clock settles on a period of one, and every body
/// has been charged exactly the ticks it has lived.
fn churn(seed: u64, ticks: u64, field: bool) {
    let mut rng = Rng(seed);
    let what = format!("seed {seed}{}", if field { " with the field" } else { "" });
    let initial = 1 + rng.below(9) as u32;
    let config = layer(initial, 1 + rng.below(5) as u32, 0, field);
    let (mut a, mut b) = (Sim::new(config.clone()), Sim::new(config));
    let mut e_max = initial;
    let reload_at = ticks / 4 + rng.below(ticks / 2);
    let vine_at = 1 + rng.below(ticks - 1);
    let mut nursery: Vec<u32> = NURSERY.to_vec();
    for t in 1..=ticks {
        // Between ticks t - 1 and t.
        if rng.chance(0.45) || t == reload_at {
            let (every, slices, tile, e2, e3) = (
                1 + rng.below(9) as u32,
                1 + rng.below(5) as u32,
                [0, 0, 2, 3][rng.below(4) as usize],
                1 + rng.below(9) as u32,
                1 + rng.below(9) as u32,
            );
            let speed = SPEEDS[rng.below(SPEEDS.len() as u64) as usize];
            let kind = if t == reload_at { 0 } else { rng.below(4) };
            for sim in [&mut a, &mut b] {
                match kind {
                    0 => sim.change(|c| {
                        c.step_every = every;
                        c.plant_slices = slices;
                        c.plant_slice_tile = tile;
                    }),
                    1 => sim.change(|c| {
                        c.step_every_2x = e2;
                        c.step_every_3x = e3;
                    }),
                    2 => sim.flora.apply_play_speed(speed),
                    _ => sim.change(|c| c.plant_slices = slices),
                }
            }
            let c = a.flora.config();
            e_max = e_max.max(c.step_every).max(c.step_every_2x).max(c.step_every_3x);
        }
        if t == reload_at {
            a.reload();
        }
        if !nursery.is_empty() && rng.chance(0.04) {
            let x = nursery.swap_remove(rng.below(nursery.len() as u64) as usize);
            a.born(x);
            b.born(x);
        }
        if t == vine_at {
            a.root_vine(VINE_ROOTS[1]);
            b.root_vine(VINE_ROOTS[1]);
        }
        let bound = 2 * u64::from(e_max) - 1;
        let sa = a.tick(bound, &format!("{what}, loaded on {reload_at}"));
        let sb = b.tick(bound, &what);
        assert_eq!(sa, sb, "{what}: t={t}: a save and load on {reload_at} changed when bodies are visited");
    }
    // Settle on a period of one: after at most one traversal of the last schedule every
    // body is visited every tick, and has been charged every tick it has lived.
    for sim in [&mut a, &mut b] {
        sim.change(|c| {
            c.step_every = 1;
            c.step_every_2x = 1;
            c.step_every_3x = 1;
            c.plant_slices = 1;
        });
    }
    let end = ticks + 2 * u64::from(e_max);
    for _ in ticks + 1..=end {
        let bound = 2 * u64::from(e_max) - 1;
        a.tick(bound, &what);
        b.tick(bound, &what);
    }
    for sim in [&a, &b] {
        for s in &sim.stands {
            assert_eq!(s.stamp, end, "{what}: stand at x={} not visited on the last tick of a one-tick clock", s.x);
        }
        for &(id, _, last) in &sim.vines {
            assert_eq!(last, end, "{what}: vine {id} not visited on the last tick of a one-tick clock");
        }
    }
}

#[test]
fn random_live_changes_charge_every_stand_and_vine_exactly_its_lived_ticks() {
    for seed in 1..=8 {
        churn(seed, 160, false);
    }
}

#[test]
fn the_field_and_the_stands_in_one_column_are_charged_alike_through_changes() {
    for seed in 101..=103 {
        churn(seed, 120, true);
    }
}

/// Changes on every tick: none may postpone the clock forever or starve a slice. Two-slice
/// schedules whose periods do not divide each other alternate on consecutive ticks; a clock
/// that rephased on every request would keep missing one band.
#[test]
fn a_change_on_every_tick_starves_no_band() {
    let mut sim = Sim::new(layer(7, 2, 0, false));
    for t in 1..=150u64 {
        let (every, slices) = [(5, 2), (7, 2), (4, 3), (6, 2)][(t % 4) as usize];
        sim.change(|c| {
            c.step_every = every;
            c.plant_slices = slices;
        });
        sim.tick(2 * 7 - 1, "a change every tick");
    }
}

/// A body visited, a change requested on the very next tick, a load right after it while the
/// change waits: the band due late in the old clock is not skipped, and nothing is charged
/// twice at the tick of the change.
#[test]
fn a_change_requested_on_the_tick_after_a_visit_and_saved_while_pending() {
    for (from, to) in [((8, 4), (3, 1)), ((3, 1), (8, 4)), ((6, 2), (6, 3)), ((6, 3), (6, 2)), ((9, 3), (2, 2))] {
        for at in 1..=10u64 {
            let what = format!("{from:?} -> {to:?} before tick {at}");
            let mut sim = Sim::new(layer(from.0, from.1, 0, false));
            for t in 1..=40u64 {
                if t == at {
                    sim.change(|c| {
                        c.step_every = to.0;
                        c.plant_slices = to.1;
                    });
                    sim.reload();
                }
                sim.tick(2 * u64::from(from.0.max(to.0)) - 1, &what);
            }
        }
    }
}

/// The play speed picks the period of the tier at or below it, clamped to the ends:
/// below 2x the 1x period, from 2x up to 3x the 2x period, at 3x and above the 3x period.
#[test]
fn play_speed_selects_the_tier_at_or_below_it_and_clamps_to_the_ends() {
    let mut c = layer(2, 1, 0, false);
    c.step_every_2x = 3;
    c.step_every_3x = 5;
    let mut sim = Sim::new(c);
    // Ordered so that every step changes the tier.
    for (speed, period) in [
        (2.0, 3u64), (1.999, 2), (3.0, 5), (2.999, 3), (10.0, 5), (1.5, 2), (2.5, 3), (3.5, 5), (0.25, 2), (2.0, 3), (1.0, 2),
    ] {
        sim.flora.apply_play_speed(speed);
        let mut visits = Vec::new();
        // One traversal of the old period (5 at most) for the change to land, then three visits.
        for _ in 0..5 + 3 * period {
            let before = sim.stands[0].stamp;
            sim.tick(2 * 5 - 1, &format!("speed {speed}"));
            if sim.stands[0].stamp != before {
                visits.push(sim.stands[0].stamp);
            }
        }
        let tail = &visits[visits.len() - 3..];
        for w in tail.windows(2) {
            assert_eq!(w[1] - w[0], period, "speed {speed}: visits on {tail:?}, expected the {period}-tick tier");
        }
        assert!(tail.iter().all(|t| t % period == 0), "speed {speed}: whole steps fall on multiples of the period: {tail:?}");
    }
}

/// With the three period knobs set to one value (the default period and slices) and nothing
/// else changed, every stand is visited once a period, on the same phase each time, and a
/// play-speed change moves nothing.
#[test]
fn equal_period_knobs_visit_every_body_once_a_period_at_any_speed() {
    let d = FloraConfig::default();
    let mut c = layer(d.step_every, d.plant_slices, d.plant_slice_tile, false);
    c.step_every_2x = d.step_every;
    c.step_every_3x = d.step_every;
    let e = u64::from(d.step_every);
    let mut sim = Sim::new(c);
    let mut visits: Vec<Vec<u64>> = vec![Vec::new(); sim.stands.len()];
    for t in 1..=4 * e {
        if t == e + 3 {
            sim.flora.apply_play_speed(2.0);
        }
        if t == 2 * e + 5 {
            sim.flora.apply_play_speed(3.0);
        }
        let before: Vec<u64> = sim.stands.iter().map(|s| s.stamp).collect();
        sim.tick(e, "defaults");
        for (i, s) in sim.stands.iter().enumerate() {
            if s.stamp != before[i] {
                visits[i].push(t);
            }
        }
    }
    for (i, v) in visits.iter().enumerate() {
        assert_eq!(v.len(), 4, "stand at x={}: visited on {v:?} in four periods of {e}", sim.stands[i].x);
        assert!(v[0] <= e, "stand at x={}: first visit {} after the first period", sim.stands[i].x, v[0]);
        assert!(v.windows(2).all(|w| w[1] - w[0] == e), "stand at x={}: visits {v:?} not one period apart", sim.stands[i].x);
    }
}

/// CLOCK-3X: the slices follow the period. A stand on every column; 1x period 4 over 4
/// slices (one slice a tick, three columns a slice), 3x period 12, so the 3x clock cuts the
/// 12 columns into 12 slices and still steps one slice, one stand, on every tick. Through
/// 1x -> 3x -> 1x every stand is charged exactly the ticks since its own last visit
/// (`Sim::tick` checks every ledger against every stamp), each is visited once a period once
/// a schedule has settled, and at the end, on a one-tick clock, each has been charged every
/// tick it has lived.
#[test]
fn slices_follow_the_period_through_one_three_one_x() {
    let mut c = layer(4, 4, 0, false);
    c.step_every_2x = 4;
    c.step_every_3x = 12;
    let mut sim = Sim::new(c);
    for x in NURSERY {
        sim.born(x);
    }
    assert_eq!(sim.stands.len(), WIDTH as usize, "fixture: a stand on every column");
    let bound = 2 * 12 - 1;
    // (speed, from tick, to tick): each phase long enough to settle and then take three periods.
    let phases = [(1.0, 1u64, 24u64), (3.0, 25, 84), (1.0, 85, 120)];
    let mut visits: Vec<Vec<u64>> = vec![Vec::new(); sim.stands.len()];
    for (speed, from, to) in phases {
        sim.flora.apply_play_speed(speed);
        let period = if speed >= 3.0 { 12 } else { 4 };
        let mut idle = Vec::new();
        for t in from..=to {
            let before: Vec<u64> = sim.stands.iter().map(|s| s.stamp).collect();
            sim.tick(bound, &format!("{speed}x"));
            let moved: Vec<usize> = (0..before.len()).filter(|&i| sim.stands[i].stamp != before[i]).collect();
            for &i in &moved {
                visits[i].push(t);
            }
            // The old schedule finishes its traversal (at most 12 ticks) before the new one lands.
            if t >= from + 12 && moved.is_empty() {
                idle.push(t);
            }
        }
        assert!(idle.is_empty(), "{speed}x: no plant visited on ticks {idle:?}");
        // Settled: the last 3 periods of the phase visit each stand once a period.
        for (i, v) in visits.iter().enumerate() {
            let tail: Vec<u64> = v.iter().copied().filter(|&t| t > to - 3 * period).collect();
            assert_eq!(tail.len(), 3, "{speed}x: stand at x={} visited on {tail:?} in the last three periods of {period}", sim.stands[i].x);
            assert!(tail.windows(2).all(|w| w[1] - w[0] == period), "{speed}x: stand at x={} visits {tail:?} not {period} apart", sim.stands[i].x);
        }
    }
    // At 3x one slice is one column: exactly one stand a tick once settled.
    let at3: Vec<u64> = visits.iter().flatten().copied().filter(|&t| (61..=84).contains(&t)).collect();
    let mut sorted = at3.clone();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!((sorted.len(), at3.len()), (24, 24), "3x: one stand on each tick of 61..=84, got {sorted:?}");
    sim.change(|c| {
        c.step_every = 1;
        c.step_every_2x = 1;
        c.step_every_3x = 1;
        c.plant_slices = 1;
    });
    let end = 120 + 2 * 4;
    for _ in 121..=end {
        sim.tick(bound, "settle");
    }
    for s in &sim.stands {
        assert_eq!(s.stamp, end, "stand at x={} not visited on the last tick of a one-tick clock", s.x);
    }
}

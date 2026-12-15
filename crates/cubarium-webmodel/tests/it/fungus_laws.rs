//! **The glowcap's mycelium at zone scale** (MYC-WEBMODEL): the zone pool against the game's
//! rules 1 to 4 and 6 (`cubarium-voxel-flora`, `mycelium.rs`), read through the shared config
//! (`FloraConfig::mycelium`). Every expectation is worked from the knobs; none is a tuned
//! number.

use cubarium_voxel_flora::{FloraConfig, MyceliumConfig, Species, Taken};
use cubarium_webmodel::flora::census::Face;
use cubarium_webmodel::flora::climate::DayModel;
use cubarium_webmodel::flora::config;
use cubarium_webmodel::flora::fungus::{self, Fungus, Read};
use cubarium_webmodel::flora::kernel::{Kernel, RunnerBox};
use cubarium_webmodel::flora::model::{Model, NS, Params, Weather};
use cubarium_webmodel::flora::zones::{self, Reading};

fn resolved() -> (cubarium_voxel_sim::params::Params, FloraConfig) {
    let root = cubarium_webmodel::manifest_dir().join("../../config/scenarios/terrarium.toml");
    let p = config::resolve(&root, &[]).expect("the terrarium resolves");
    let f = config::flora_of(&p);
    (p, f)
}

/// The glowcap's tissue mineral and energy per unit.
fn tissue(fc: &FloraConfig) -> (f64, f64) {
    let g = fc.species(Species::Glowcap);
    (g.n_tissue, g.energy_density)
}

fn triple(fc: &FloraConfig, o: f64) -> Taken {
    let (n, e) = tissue(fc);
    Taken { organic: o, mineral: n * o, energy: e * o }
}

/// One network's pool of `m` kg, nothing stored, no troop.
fn pool(fc: &FloraConfig, m: f64) -> Fungus {
    Fungus { myc: triple(fc, m), nets: 1.0, ..Fungus::default() }
}

/// A read of a zone of 100 faces of `face_m2` each, plenty of site mineral, step `dt`.
fn read(wet: f64, dark: f64, sun: f64, litter: f64, dt: f64) -> Read {
    let face_m2 = 0.125 * 0.125;
    Read { wet, dark, sun, litter, dead_wood: 0.0, area_m2: 100.0 * face_m2, face_m2, mineral: 1e3, dt }
}

fn step(fc: &FloraConfig, f: &mut Fungus, r: Read) -> fungus::Flows {
    let (n, e) = tissue(fc);
    fungus::step(&fc.mycelium, n, e, f, r)
}

/// **A dry open zone loses its mycelium at the rate the knobs give** (rules 2 and 4): bone
/// dry (`w = 0`) under sun `s`, with litter enough that it is under its capacity, nothing
/// pays the upkeep and nothing grows: each step it loses `(upkeep + dry_death + sun_death · s)
/// · m · dt`, the upkeep respired and the drying to the litter. A shaded zone (`s = 0`) keeps
/// more, by the ratio of the rates.
#[test]
fn a_dry_open_zone_loses_its_mycelium_at_the_knobs_rate() {
    let (_, fc) = resolved();
    let c = &fc.mycelium;
    assert!(c.upkeep_per_s > 0.0 && c.dry_death_per_s > 0.0 && c.sun_death_per_s > 0.0, "fixture: the knobs lose");
    let dt = 10.0;
    let steps = (c.troop_life_s / 2.0 / dt).round() as usize;
    let m0 = 0.05;
    let litter = 10.0 * m0 / c.k_litter;
    for sun in [0.52, 0.0] {
        let mut f = pool(&fc, m0);
        let (mut resp, mut died) = (0.0, 0.0);
        for _ in 0..steps {
            let fl = step(&fc, &mut f, read(0.0, 0.0, sun, litter, dt));
            assert_eq!(fl.grown + fl.fruited + fl.take_litter + fl.seep, 0.0, "nothing feeds in the dry");
            resp += fl.myc_respired;
            died += fl.myc_to_litter;
        }
        let rate = c.upkeep_per_s + c.dry_death_per_s + c.sun_death_per_s * sun;
        let expect = m0 * (1.0 - rate * dt).powi(steps as i32);
        let m = f.myc.organic;
        assert!((m - expect).abs() <= 1e-12 * m0, "sun {sun}: {m} left, the knobs give {expect}");
        // What left: the upkeep's share respired, the drying's to the litter.
        let lost = m0 - m;
        assert!((resp - lost * c.upkeep_per_s / rate).abs() <= 1e-12 * m0, "respired {resp}");
        assert!((died - lost * (rate - c.upkeep_per_s) / rate).abs() <= 1e-12 * m0, "to litter {died}");
        // The pool keeps its tissue's mineral per unit.
        assert!((f.myc.mineral / m - tissue(&fc).0).abs() < 1e-12);
    }
}

/// **A dark zone holds its mycelium on the seep** (rule 3): on bare dark ground (no litter,
/// no wood, darkness 1) at wetness 0.6 and half its capacity, the drip water pays the upkeep
/// and then growth, and nothing dies; the same pool on bare lit ground has no capacity and no
/// food, and loses it.
#[test]
fn a_dark_bare_zone_holds_its_mycelium_on_the_seep_and_a_lit_one_loses_it() {
    let (_, fc) = resolved();
    let c = &fc.mycelium;
    let dt = 10.0;
    let r = read(0.6, 1.0, 0.0, 0.0, dt);
    let k = c.capacity(0.0, 0.0, 1.0, r.area_m2);
    assert!(k > 0.0, "fixture: dark ground has capacity");
    let m0 = 0.5 * k;
    let mut f = pool(&fc, m0);
    let fl = step(&fc, &mut f, r);
    // Worked by hand: the seep, then the upkeep, then the growth it can pay.
    let w = 0.6;
    let seep_max = c.seep_per_s * w * m0 * dt;
    let upkeep = c.upkeep_per_s * m0 * dt;
    let grow = c.growth_per_s * w * m0 * (1.0 - m0 / k) * dt;
    assert!(seep_max > upkeep, "fixture: the seep pays the upkeep");
    let g = grow.min(seep_max - upkeep);
    let fruit = (c.fruit_per_s * w * m0 * dt).min(seep_max - upkeep - g);
    assert!((fl.grown - g).abs() <= 1e-15 && (fl.fruited - fruit).abs() <= 1e-15, "grown {} fruited {}", fl.grown, fl.fruited);
    assert!((fl.seep - (upkeep + g + fruit)).abs() <= 1e-15, "the seep paid all of it: {}", fl.seep);
    assert_eq!(fl.myc_respired + fl.myc_to_litter + fl.take_litter + fl.take_wood, 0.0, "nothing starved or died");
    assert!(f.myc.organic > m0, "held and grew");
    // Over a day it holds.
    for _ in 0..(c.troop_life_s / dt) as usize {
        step(&fc, &mut f, r);
    }
    assert!(f.myc.organic >= m0, "a dark bare zone holds its mycelium: {} of {m0}", f.myc.organic);
    // Lit bare ground: no capacity, no seep, no food.
    let mut lit = pool(&fc, m0);
    let fl = step(&fc, &mut lit, read(0.6, 0.0, 0.5, 0.0, dt));
    assert_eq!(fl.seep + fl.grown, 0.0);
    assert!(lit.myc.organic < m0, "a lit bare zone loses it");
}

/// The store full for one network of `m` kg (the cap at `troop_max_kg` for a big pool).
fn full(fc: &FloraConfig, m: f64) -> Fungus {
    let mut f = pool(fc, m);
    let cap = f.store_cap(&fc.mycelium);
    f.store = triple(fc, cap);
    f
}

/// **No flush when dry** (rule 6): a full store on ground under `dry_below` never puts up a
/// troop, however long; and on ground between `dry_below` and `flush_wet` the wet spell
/// neither grows nor breaks.
#[test]
fn no_flush_when_dry_however_full_the_store() {
    let (_, fc) = resolved();
    let c = &fc.mycelium;
    let dt = 10.0;
    let mut f = full(&fc, 1.0);
    for _ in 0..(10.0 * c.flush_wet_s / dt) as usize {
        step(&fc, &mut f, read(0.5 * c.dry_below, 0.0, 0.0, 100.0, dt));
    }
    assert!(f.troop.is_none() && f.flushes == 0 && f.wet_s == 0.0, "dry ground: no flush");
    // Between: the spell holds where it was.
    let mut f = full(&fc, 1.0);
    f.wet_s = 0.5 * c.flush_wet_s;
    let mid = 0.5 * (c.dry_below + c.flush_wet);
    for _ in 0..(10.0 * c.flush_wet_s / dt) as usize {
        step(&fc, &mut f, read(mid, 0.0, 0.0, 100.0, dt));
    }
    assert!(f.troop.is_none() && f.wet_s == 0.5 * c.flush_wet_s, "damp ground holds the spell: {}", f.wet_s);
}

/// **A flush after `flush_wet_s` of wet** (rule 6): with a full store, the troops come up at
/// the first step whose wet spell reaches `flush_wet_s` and not before; they take the store
/// over `troop_rise_s`, stand `troop_life_s`, fade over `troop_fade_s` to the litter, and are
/// gone; the next flush waits for the store to refill.
#[test]
fn a_flush_after_flush_wet_s_of_wet_then_the_troop_lives_and_fades() {
    let (_, fc) = resolved();
    let c: &MyceliumConfig = &fc.mycelium;
    let dt = 10.0;
    // A network whose store cap is `store_cap_share` of its mass (between the smallest and
    // the biggest troop), so the store refills slower than a troop lives.
    let m = 0.05;
    let mut f = full(&fc, m);
    let cap = f.store_cap(c);
    assert!((cap - c.store_cap_share * m).abs() <= 1e-15, "fixture: an unclamped store cap, {cap}");
    // Litter enough that the pool sits at its capacity and the cap does not move.
    let litter = m / c.k_litter;
    let wet = read(1.0, 0.0, 0.0, litter, dt);
    let first = (c.flush_wet_s / dt).ceil() as usize;
    for i in 1..first {
        step(&fc, &mut f, wet);
        assert!(f.troop.is_none(), "step {i}: wet {} s, under flush_wet_s {}", f.wet_s, c.flush_wet_s);
    }
    let fl = step(&fc, &mut f, wet);
    let t = f.troop.expect("the troops come up once the spell reaches flush_wet_s");
    assert_eq!(f.flushes, 1);
    assert!((t.peak - cap).abs() <= 1e-12 * cap, "the troops take the full store: {}", t.peak);
    assert!((fl.caps_built - cap * dt / c.troop_rise_s).abs() <= 1e-12 * cap, "rising at peak / troop_rise_s");
    // Risen: the store is in the caps.
    let mut built = fl.caps_built;
    let mut faded = 0.0;
    let mut age = dt;
    while age < c.troop_rise_s - 1e-9 {
        built += step(&fc, &mut f, wet).caps_built;
        age += dt;
    }
    assert!((built - t.peak).abs() <= 1e-12 * cap, "caps built {built} of {}", t.peak);
    assert!((f.caps.organic - t.peak).abs() <= 1e-12 * cap);
    // Standing until troop_life_s, then fading to the litter by troop_life_s + troop_fade_s.
    while age < c.troop_life_s - 1e-9 {
        let fl = step(&fc, &mut f, wet);
        assert_eq!(fl.caps_to_litter, 0.0, "age {age}: standing");
        age += dt;
    }
    while f.troop.is_some() {
        faded += step(&fc, &mut f, wet).caps_to_litter;
        age += dt;
        assert!(age <= c.troop_life_s + c.troop_fade_s + dt + 1e-9, "gone by the end of the fade");
    }
    assert!((faded - t.peak).abs() <= 1e-12 * cap, "every cap to the litter: {faded}");
    assert_eq!(f.caps.organic, 0.0);
    // No second flush until the store refills (it was spent on the first).
    assert!(f.store.organic < cap);
    let fl = step(&fc, &mut f, wet);
    assert!(f.troop.is_none() && fl.fruited > 0.0, "refilling, not flushing");
}

/// **Caps wither on drying ground** `cap_dry_factor` times as fast as the mycelium's drying
/// (rule 6): one dry step takes that share of the standing caps to the litter.
#[test]
fn caps_on_drying_ground_wither_at_cap_dry_factor() {
    let (_, fc) = resolved();
    let c = &fc.mycelium;
    let dt = 10.0;
    let mut f = pool(&fc, 0.05);
    f.caps = triple(&fc, 0.02);
    f.troop = Some(fungus::Troop { peak: 0.02, age_s: c.troop_rise_s });
    let (w, sun) = (0.5 * c.dry_below, 0.3);
    let fl = step(&fc, &mut f, read(w, 0.0, sun, 1.0, dt));
    let share = (c.dry_death_per_s + c.sun_death_per_s * sun) * (1.0 - w / c.dry_below) * c.cap_dry_factor * dt;
    assert!((fl.caps_to_litter - 0.02 * share).abs() <= 1e-15, "{} vs {}", fl.caps_to_litter, 0.02 * share);
}

/// **The fungus's own books close** through growth, the seep, fruiting, a flush, a fade,
/// drying and bites: what it holds moves by food and seep in, less respiration, the litter and
/// the bites; its mineral by the pools' draw and the seep's, less the pools' returns and the
/// bites'.
#[test]
fn the_fungus_books_close_step_by_step() {
    let (_, fc) = resolved();
    let c = &fc.mycelium;
    let dt = 10.0;
    let mut f = pool(&fc, 0.02);
    f.nets = 3.0;
    f.store = triple(&fc, f.store_cap(c));
    let (mut o_in, mut o_out, mut n_net) = (0.0, 0.0, 0.0);
    let (o0, n0) = (f.organic(), f.mineral());
    let mut flushed = false;
    let mut dried = false;
    for i in 0..(3.0 * c.troop_life_s / dt) as usize {
        // Wet for a day and a half, dry for a quarter day, wet again; half dark.
        let t = i as f64 * dt;
        let w = if t > 1.5 * c.troop_life_s && t < 1.75 * c.troop_life_s { 0.05 } else { 0.9 };
        let fl = step(&fc, &mut f, read(w, 0.5, 0.4, 0.5, dt));
        o_in += fl.take_litter + fl.take_wood + fl.seep;
        o_out += fl.respired + fl.to_litter;
        // The seep's mineral comes in from outside and goes to the pools with the rest.
        n_net += fl.mineral_from_pools - fl.mineral_to_pools + tissue(&fc).0 * fl.seep;
        assert!((fl.to_litter - fl.myc_to_litter - fl.caps_to_litter - fl.store_to_litter).abs() <= 1e-15);
        flushed |= fl.caps_built > 0.0;
        dried |= fl.myc_to_litter > 0.0;
        if i % 37 == 0 {
            let want = 0.3 * f.takeable(c);
            let (caps, myc) = f.take(c, want);
            assert!((caps.organic + myc.organic - want).abs() <= 1e-15);
            o_out += caps.organic + myc.organic;
            n_net -= caps.mineral + myc.mineral;
        }
    }
    assert!(flushed && dried, "fixture: a flush and a drying");
    let (o1, n1) = (f.organic(), f.mineral());
    assert!((o1 - (o0 + o_in - o_out)).abs() <= 1e-12, "organic {o1} vs {}", o0 + o_in - o_out);
    assert!((n1 - (n0 + n_net)).abs() <= 1e-12, "mineral {n1} vs {}", n0 + n_net);
}

// ---------------------------------------------------------------------------------- the model

/// A dark zone of `n` faces with mycelium and litter on every face, its glowcap reading
/// switching between wet (`mu_held` 0.9) and dry (0.05) weather states.
fn dark_model(fc: &FloraConfig, p: &cubarium_voxel_sim::params::Params) -> Model {
    let n = 200u32;
    let mut faces: Vec<Face> = (0..n).map(|x| Face::bare(x, 1, 0, 0.05, 1.0)).collect();
    let gsc = fc.species(Species::Glowcap);
    for f in faces.iter_mut() {
        f.darkness = gsc.darkness(f.sky);
        f.litter = 0.02;
        f.myc = 0.002;
        f.net = 1 + f.x / 20;
    }
    faces[0].troops = 1;
    faces[0].caps = 0.01;
    let mut z = zones::build(fc, &[faces.clone()]);
    assert_eq!(z.zones.len(), 1, "fixture: one zone");
    let at = |mu: f64| Reading { mu, available: mu, saturated: 0.0, stress_target: 0.0, gate: 1.0, mu_held: mu, stress_held: 0.0, available_held: mu };
    z.zones[0].weather = vec![[at(0.9); NS], [at(0.05); NS]];
    let k = (0..NS).map(|_| Kernel { land: vec![vec![1.0]], lost: vec![0.0] }).collect();
    let rb = (0..NS).map(|_| RunnerBox { faces: 8.0, same_zone: 1.0 }).collect();
    let mp = Params { weather: Weather::Replay { period_s: fc.mycelium.troop_life_s / 4.0, seed: 3 }, ..Params::default() };
    Model::new(fc.clone(), DayModel::of(&p.world, fc.upkeep_q10), z, k, rb, &faces, 480.0, mp)
}

/// **The model's start and books with the fungus** (closed loop): the census's mycelium,
/// networks, store and caps become the zone's pools; over two days of wet and dry weather in
/// the dark, with the animals biting the caps and the mycelium each step, the half's organic
/// ledger closes on `fixed + seep + returned − respired − decomposed − taken`, and its mineral
/// on the seep's mineral and the bites'.
#[test]
fn the_model_starts_from_the_census_and_its_books_close_with_the_fungus() {
    let (p, fc) = resolved();
    let mut m = dark_model(&fc, &p);
    let f = &m.z[0].fungus;
    assert!((f.myc.organic - 0.4).abs() < 1e-12 && f.nets == 10.0, "200 faces of 2 g in 10 networks: {} in {}", f.myc.organic, f.nets);
    assert!((f.caps.organic - 0.01).abs() < 1e-15 && f.troop.is_some(), "the census's troop stands");
    let census = m.fungus_census();
    assert_eq!(census[0], [f.myc.organic, 10.0, 10.0, 0.01]);
    let o0 = m.organic();
    let (a, b, c) = m.mineral();
    let n0 = a + b + c;
    let k = Species::Glowcap.index();
    for _ in 0..(2.0 * fc.mycelium.troop_life_s / m.p.dt) as usize {
        m.step();
        let mut take = cubarium_webmodel::exchange::Take::default();
        take.foliage[k] = 0.02 * m.offer().foliage[k];
        let (got, _) = m.take_from(&take);
        assert!(got.foliage[k] <= take.foliage[k] + 1e-15);
    }
    let c = &m.c;
    assert!(c.seep > 0.0 && c.myc_grown > 0.0 && c.myc_to_litter > 0.0 && c.mycelium_taken > 0.0, "fixture: the seep, growth, drying and grazing");
    let taken = c.taken.litter + c.taken.foliage.iter().sum::<f64>() + c.taken.carrion + c.taken.film + c.taken.nectar + c.taken.fruit;
    let expect = o0 + c.fixed + c.seep + c.returned - c.respired - c.decomposed - taken;
    assert!((m.organic() - expect).abs() <= 1e-9 * o0, "organic {} vs {expect}", m.organic());
    let (a, b, cc) = m.mineral();
    let n1 = a + b + cc + c.taken_mineral - c.seep_mineral - c.held_in;
    assert!((n1 - n0).abs() <= 1e-9 * n0, "mineral {n1} vs {n0}");
}
